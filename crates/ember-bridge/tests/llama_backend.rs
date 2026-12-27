//! The llama.cpp backend over a real GGUF (`llama` feature).
//!
//! Opt-in, because CI has no model: set `HEARTH_EMBER_TEST_MODEL` to any GGUF.
//! `scripts/ember/make-test-model.py` builds a 9 MB random-weight Phi-3 file
//! with the real Phi-3 vocabulary, enough to load, tokenise and stream. The
//! output is gibberish; these tests check plumbing, not quality (that is the
//! evals' job, `evals/`).
#![cfg(feature = "llama")]

use std::fs;
use std::path::PathBuf;

use futures::executor::block_on;
use futures::StreamExt;
use hearth_ember_bridge::llama::TOO_LONG_MESSAGE;
use hearth_ember_bridge::model::LOCK_FILE;
use hearth_ember_bridge::{
    verify, Context, Effort, Ember, LlamaBackend, LlamaOptions, ModelError, ModelTier, Task,
};
use sha2::{Digest, Sha256};

fn test_model() -> Option<PathBuf> {
    let path = std::env::var_os("HEARTH_EMBER_TEST_MODEL").map(PathBuf::from);
    if path.is_none() {
        eprintln!("skipped: set HEARTH_EMBER_TEST_MODEL to a GGUF file");
    }
    path
}

/// Copy `model` into a fresh directory with a matching models.lock.
fn installed(model: &PathBuf) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let bytes = fs::read(model).unwrap();
    let sha = hex(&Sha256::digest(&bytes));
    fs::write(dir.path().join("model.gguf"), &bytes).unwrap();
    fs::write(
        dir.path().join(LOCK_FILE),
        format!(
            "[[model]]\nname = \"Test model\"\nfile = \"model.gguf\"\nsha256 = \"{sha}\"\n\
             size = {}\nlicence = \"MIT\"\nsource = \"https://example.invalid\"\n",
            bytes.len()
        ),
    )
    .unwrap();
    dir
}

#[test]
fn loads_a_verified_model_and_streams_tokens() {
    let Some(model) = test_model() else { return };
    let dir = installed(&model);
    let verified = verify(dir.path()).unwrap();
    let backend = LlamaBackend::load(&verified, LlamaOptions::default()).unwrap();
    assert_eq!(backend.name(), "Test model");

    let ember = Ember::with_tier(backend, ModelTier::Phi3Mini);
    let generation = ember.run(Task::Draft, &Context::new("Say hello."), Effort::Fast);
    assert!(generation.is_device_local());
    let pieces: Vec<String> = block_on(generation.into_stream().collect::<Vec<_>>())
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(!pieces.is_empty(), "no tokens streamed");
    // Fast is a 128-token budget; each token yields at most one piece.
    assert!(pieces.len() <= 128, "{} pieces", pieces.len());
}

#[test]
fn a_prompt_longer_than_the_context_is_refused_with_a_message() {
    let Some(model) = test_model() else { return };
    let dir = installed(&model);
    let backend =
        LlamaBackend::load(&verify(dir.path()).unwrap(), LlamaOptions::default()).unwrap();
    let ember = Ember::with_tier(backend, ModelTier::Phi3Mini);
    let huge = "word ".repeat(5_000);
    let context = Context::new("Summarise.").with_document(huge);
    let err = block_on(
        ember
            .run(Task::Summarize, &context, Effort::Fast)
            .collect_text(),
    )
    .unwrap_err();
    assert!(err.to_string().contains(TOO_LONG_MESSAGE), "{err}");
}

/// AC-AI-7 with a real GGUF: one flipped byte is refused before llama.cpp
/// ever sees the file.
#[test]
fn a_tampered_gguf_never_reaches_llama() {
    let Some(model) = test_model() else { return };
    let dir = installed(&model);
    let path = dir.path().join("model.gguf");
    let mut bytes = fs::read(&path).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x80;
    fs::write(&path, &bytes).unwrap();
    assert!(matches!(verify(dir.path()), Err(ModelError::Damaged(_))));
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}
