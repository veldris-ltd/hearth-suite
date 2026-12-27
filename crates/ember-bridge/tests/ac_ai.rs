//! P13.2 acceptance tests for the bundled model (`AC-AI-7`, `AC-AI-10`,
//! `AC-AI-12`). `AC-AI-9` is the cargo-deny check in `ci/jobs/audit.sh`;
//! `AC-AI-8` and `AC-AI-11` run against the real model (see `evals/`).

use std::fs;
use std::path::Path;
use std::sync::Arc;

use futures::executor::block_on;
use hearth_ember_bridge::model::{DAMAGED_MESSAGE, LOCK_FILE, NOT_INSTALLED_MESSAGE};
use hearth_ember_bridge::testing::MockBackend;
use hearth_ember_bridge::{
    memory_shortfall, select_tier, verify, Chunk, Context, Effort, Ember, HardwareProfile,
    ModelError, ModelLock, ModelTier, Module, Task,
};
use sha2::{Digest, Sha256};

fn write_model(dir: &Path, bytes: &[u8]) {
    let sha = hex(&Sha256::digest(bytes));
    fs::write(dir.join("fixture.gguf"), bytes).unwrap();
    fs::write(
        dir.join(LOCK_FILE),
        format!(
            "# test lock\n[[model]]\nname = \"Fixture\"\nfile = \"fixture.gguf\"\n\
             sha256 = \"{sha}\"\nsize = {}\nlicence = \"MIT\"\n\
             source = \"https://example.invalid/fixture.gguf\"\n",
            bytes.len()
        ),
    )
    .unwrap();
}

/// AC-AI-7: an untouched model verifies; one flipped byte is refused with the
/// exact message, and so is a truncated file.
#[test]
fn ac_ai_7_tampered_model_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let bytes: Vec<u8> = (0..300_000_u32).map(|i| (i % 251) as u8).collect();
    write_model(dir.path(), &bytes);

    let ok = verify(dir.path()).expect("untouched model verifies");
    assert_eq!(ok.lock().name, "Fixture");
    assert_eq!(ok.path(), dir.path().join("fixture.gguf"));

    let mut tampered = bytes.clone();
    tampered[150_000] ^= 0x01;
    fs::write(dir.path().join("fixture.gguf"), &tampered).unwrap();
    let err = verify(dir.path()).unwrap_err();
    assert!(matches!(err, ModelError::Damaged(_)), "{err}");
    assert_eq!(err.user_message(), DAMAGED_MESSAGE);
    assert_eq!(
        DAMAGED_MESSAGE,
        "Ember's model file is damaged. Reinstall Hearth Suite to repair it."
    );

    fs::write(dir.path().join("fixture.gguf"), &bytes[..1000]).unwrap();
    let err = verify(dir.path()).unwrap_err();
    assert!(matches!(err, ModelError::Damaged(_)), "{err}");
}

/// AC-AI-7: a missing model or lock is "not installed", not "damaged".
#[test]
fn ac_ai_7_missing_model_is_not_installed() {
    let dir = tempfile::tempdir().unwrap();
    let err = verify(dir.path()).unwrap_err();
    assert_eq!(err.user_message(), NOT_INSTALLED_MESSAGE);
    write_model(dir.path(), b"abc");
    fs::remove_file(dir.path().join("fixture.gguf")).unwrap();
    assert_eq!(
        verify(dir.path()).unwrap_err().user_message(),
        NOT_INSTALLED_MESSAGE
    );
}

/// The committed lock parses and pins Phi-3 mini under MIT.
#[test]
fn committed_models_lock_pins_phi3_mini() {
    let text = include_str!("../../../apps/desktop/src-tauri/resources/models/models.lock");
    let lock = ModelLock::parse(text).unwrap();
    assert_eq!(lock.file, ModelTier::Phi3Mini.gguf_hint());
    assert_eq!(lock.licence, "MIT");
    assert!(lock.size > 2_000_000_000, "about 2.4 GB");
    assert!(lock.source.starts_with("https://huggingface.co/microsoft/"));
}

#[test]
fn lock_rejects_malformed_entries() {
    let good = "[[model]]\nname = \"A\"\nfile = \"a.gguf\"\nsha256 = \"".to_owned()
        + &"ab".repeat(32)
        + "\"\nsize = 1\nlicence = \"MIT\"\nsource = \"https://x\"\n";
    assert!(ModelLock::parse(&good).is_ok());
    for bad in [
        good.replace("ab", "zz"),
        good.replace("a.gguf", "../a.gguf"),
        good.replace("size = 1", "size = big"),
        good.replace("licence = \"MIT\"\n", ""),
        String::new(),
    ] {
        assert!(ModelLock::parse(&bad).is_err(), "{bad:?}");
    }
}

/// AC-AI-10: SELECTION and CONTEXT reach the assembled prompt under their
/// headers, after the runtime system prompt.
#[test]
fn ac_ai_10_selection_and_context_reach_the_prompt() {
    let backend = Arc::new(MockBackend::canned("ok"));
    let ember = Ember::with_tier(backend.clone(), ModelTier::Phi3Mini);
    let context = Context::new("tighten this")
        .with_document("DOC-BODY")
        .with_selection("SELECTED-TEXT")
        .with_retrieved(vec![Chunk {
            id: "n".into(),
            text: "RETRIEVED-PASSAGE".into(),
            score: 1.0,
        }])
        .with_module(Module::Writer);
    block_on(
        ember
            .run(Task::Rewrite, &context, Effort::Fast)
            .collect_text(),
    )
    .unwrap();

    let prompt = backend.last_prompt();
    for needle in [
        "DOCUMENT:\nDOC-BODY",
        "SELECTION:\nSELECTED-TEXT",
        "CONTEXT:\n- RETRIEVED-PASSAGE",
        "REQUEST: tighten this",
        "You are Ember, the assistant built into Hearth Suite.",
        "Write in en-GB",
        "APP: Writer",
        "TASK: Rewrite",
        "LENGTH: at most 128 tokens.",
    ] {
        assert!(prompt.contains(needle), "missing {needle:?} in\n{prompt}");
    }
    // Content comes after the rules, so rule 3 frames it as material.
    assert!(prompt.find("RULES").unwrap() < prompt.find("SELECTED-TEXT").unwrap());
    assert!(
        !prompt.contains('{'),
        "unfilled template variable in\n{prompt}"
    );
}

/// AC-AI-12: below 6 GB available the requirement message names it; a 32 GB
/// machine reports the Phi tier, the only bundled one.
#[test]
fn ac_ai_12_memory_gate_and_tier() {
    let low = HardwareProfile {
        ram_mb: 8_192,
        available_ram_mb: 3_500,
        vram_mb: 0,
        has_npu: false,
    };
    let msg = memory_shortfall(&low).expect("3.5 GB free is too little");
    assert!(msg.contains("at least 6 GB of free memory"), "{msg}");
    assert!(msg.contains("3.4 GB is free"), "{msg}");

    let big = HardwareProfile {
        ram_mb: 32_768,
        available_ram_mb: 24_000,
        vram_mb: 0,
        has_npu: false,
    };
    assert_eq!(memory_shortfall(&big), None);
    assert_eq!(select_tier(&big), ModelTier::Phi3Mini);
    assert_eq!(ModelTier::Phi3Mini.name(), "Phi-3-mini (Q4)");
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}
