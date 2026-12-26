//! AC-WIN-7: tester diagnostics are local and redacted.
//!
//! Given a profile containing known fixture secrets (an identity seed, a store
//! holding Bundle content, and log lines that carry a recovery phrase, a key
//! and Bundle content), the diagnostics archive holds none of them, in any
//! encoding, and the crate has no network path. The archive is stored
//! uncompressed, so searching its raw bytes is a real check. The ZIP is read
//! back here with an independent parser.

use std::fs;
use std::path::Path;

use hearth_diagnostics::archive::build;
use hearth_diagnostics::log::{Event, LocalLog, Outcome, LOG_FILE, ROTATED_FILE};
use hearth_diagnostics::{
    BuildInfo, DiagnosticsInfo, EmberInfo, HardwareInfo, ModelStatus, PlatformInfo,
};

const SEED: [u8; 32] = [
    0xa5, 0x3c, 0x91, 0x0e, 0x7d, 0x42, 0xf8, 0x16, 0xc9, 0x5b, 0x23, 0xe4, 0x8a, 0x70, 0x1f, 0xd6,
    0x34, 0xbb, 0x09, 0x6e, 0xf1, 0x58, 0x2d, 0x97, 0x4c, 0xa0, 0x13, 0xe7, 0x85, 0x6a, 0x3f, 0xc2,
];
const PHRASE: &str = "zebra quantum lantern orchard velvet harbour meadow tundra \
    falcon granite saddle pepper cobalt walnut ripple oyster jungle magnet \
    nephew lobster kitten anchor diesel bamboo";
const BUNDLE_CONTENT: &str = "FIXTURE BUNDLE: the confidential quarterly letter to Ada";

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn info() -> DiagnosticsInfo {
    DiagnosticsInfo {
        build: BuildInfo {
            product: "Hearth Suite".into(),
            version: "0.1.42".into(),
            commit: Some("8514363".into()),
            channel: Some("beta".into()),
        },
        platform: PlatformInfo {
            os: Some("Windows 11 Pro 23H2".into()),
            os_build: Some("22631".into()),
            arch: "x86_64".into(),
            webview: Some("131.0.2903.70".into()),
        },
        hardware: HardwareInfo {
            ram_mb: 16_384,
            cpu_threads: 8,
            tier: "phi3_mini".into(),
        },
        ember: EmberInfo {
            tier: "phi3_mini".into(),
            tier_name: "Phi-3-mini (Q4)".into(),
            model: ModelStatus::NotInstalled,
        },
    }
}

/// A profile with known secrets in every place a careless export could reach.
fn fixture_profile(data: &Path) -> LocalLog {
    fs::write(data.join("identity.seed"), SEED).unwrap();
    let mut store = b"SQLite format 3\0".to_vec();
    store.extend_from_slice(BUNDLE_CONTENT.as_bytes());
    store.extend_from_slice(&SEED);
    fs::write(data.join("hearth.store"), store).unwrap();
    fs::create_dir_all(data.join("bundles")).unwrap();
    fs::write(data.join("bundles").join("letter.hbundle"), BUNDLE_CONTENT).unwrap();

    let log = LocalLog::new(data.join("logs"));
    log.record_at(
        &Event::AppStarted {
            version: "0.1.42".into(),
        },
        1,
    )
    .unwrap();
    log.record_at(&Event::core_call_failed("unseal"), 2)
        .unwrap();
    log.record_at(
        &Event::IdentityRestore {
            outcome: Outcome::Ok,
        },
        3,
    )
    .unwrap();

    // Lines no current build writes, planted as if an older build or a bug
    // had logged secrets: under forbidden keys, nested, and as free text.
    let planted = [
        format!(r#"{{"event":"core_call_failed","method":"unseal","recovery_phrase":"{PHRASE}"}}"#),
        format!(
            r#"{{"event":"x","nested":{{"secret_key":"{}"}}}}"#,
            hex(&SEED)
        ),
        format!(
            r#"{{"event":"x","items":[{{"content_base64":"{}"}}]}}"#,
            base64(BUNDLE_CONTENT.as_bytes())
        ),
        format!(r#"{{"event":"x","plaintext":"{BUNDLE_CONTENT}"}}"#),
        format!("free text line: {PHRASE} {}", base64(&SEED)),
        r#"["not", "an", "object"]"#.to_owned(),
    ];
    let live = data.join("logs").join(LOG_FILE);
    let mut text = fs::read_to_string(&live).unwrap();
    for line in &planted[..3] {
        text.push_str(line);
        text.push('\n');
    }
    fs::write(&live, text).unwrap();
    let rotated = planted[3..].join("\n") + "\n";
    fs::write(data.join("logs").join(ROTATED_FILE), rotated).unwrap();
    log
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// (name, data) for each entry, read from the central directory.
fn entries(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    let le16 = |at: usize| usize::from(u16::from_le_bytes([zip[at], zip[at + 1]]));
    let le32 = |at: usize| {
        usize::try_from(u32::from_le_bytes([
            zip[at],
            zip[at + 1],
            zip[at + 2],
            zip[at + 3],
        ]))
        .unwrap()
    };
    let eocd = zip.len() - 22;
    assert_eq!(&zip[eocd..eocd + 4], b"PK\x05\x06");
    let mut at = le32(eocd + 16);
    (0..le16(eocd + 10))
        .map(|_| {
            assert_eq!(&zip[at..at + 4], b"PK\x01\x02");
            let size = le32(at + 24);
            let name_len = le16(at + 28);
            let local = le32(at + 42);
            let name = String::from_utf8(zip[at + 46..at + 46 + name_len].to_vec()).unwrap();
            let data_at = local + 30 + le16(local + 26) + le16(local + 28);
            at += 46 + name_len + le16(at + 30) + le16(at + 32);
            (name, zip[data_at..data_at + size].to_vec())
        })
        .collect()
}

#[test]
fn ac_win_7_diagnostics_hold_no_bundle_content_recovery_words_or_seed() {
    let tmp = tempfile::tempdir().unwrap();
    let log = fixture_profile(tmp.path());
    let zip = build(&info(), tmp.path(), log.dir(), 1_767_000_000_000).unwrap();

    let mut forbidden: Vec<(String, Vec<u8>)> = vec![
        ("seed bytes".into(), SEED.to_vec()),
        ("seed hex".into(), hex(&SEED).into_bytes()),
        (
            "seed hex upper".into(),
            hex(&SEED).to_uppercase().into_bytes(),
        ),
        ("seed base64".into(), base64(&SEED).into_bytes()),
        ("bundle content".into(), BUNDLE_CONTENT.as_bytes().to_vec()),
        (
            "bundle content base64".into(),
            base64(BUNDLE_CONTENT.as_bytes()).into_bytes(),
        ),
        ("recovery phrase".into(), PHRASE.as_bytes().to_vec()),
    ];
    // Every recovery word on its own (the fixture words are chosen so none is
    // a substring of the archive's fixed text).
    for word in PHRASE.split_whitespace() {
        forbidden.push((format!("recovery word {word:?}"), word.as_bytes().to_vec()));
    }
    for (what, needle) in &forbidden {
        assert!(!contains(&zip, needle), "the archive contains the {what}");
    }

    let entries = entries(&zip);
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "README.txt",
            "manifest.json",
            "files.json",
            "logs/hearth.log"
        ]
    );

    // The safe events survive; the planted lines are dropped or stripped.
    let log_text = String::from_utf8(entries[3].1.clone()).unwrap();
    let lines: Vec<serde_json::Value> = log_text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let events: Vec<&str> = lines.iter().map(|l| l["event"].as_str().unwrap()).collect();
    assert_eq!(
        events,
        [
            "x", // plaintext line, field stripped (rotated file, oldest first)
            "app_started",
            "core_call_failed",
            "identity_restore",
            "core_call_failed", // planted, recovery_phrase stripped
            "x",                // nested secret_key stripped
            "x",                // content_base64 stripped
        ]
    );

    // Two lines could not be parsed as objects and are only counted.
    let manifest: serde_json::Value = serde_json::from_slice(&entries[1].1).unwrap();
    assert_eq!(manifest["log_lines_dropped"], 2);
    assert_eq!(manifest["build"]["channel"], "beta");
    assert_eq!(manifest["platform"]["webview"], "131.0.2903.70");
    assert_eq!(manifest["hardware"]["tier"], "phi3_mini");
    assert_eq!(manifest["ember"]["model"]["status"], "not_installed");

    // Names and sizes only: the seed and store appear by name, never by content.
    let files: serde_json::Value = serde_json::from_slice(&entries[2].1).unwrap();
    let listed: Vec<&str> = files
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert!(listed.contains(&"identity.seed"));
    assert!(listed.contains(&"bundles/letter.hbundle"));
    let seed_entry = files
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "identity.seed")
        .unwrap();
    assert_eq!(seed_entry["bytes"], 32);
}

#[test]
fn ac_win_7_diagnostics_crate_has_no_network_path() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let deps = manifest
        .split("[dependencies]")
        .nth(1)
        .unwrap()
        .split("\n[")
        .next()
        .unwrap();
    let names: Vec<&str> = deps
        .lines()
        .filter_map(|l| l.split('=').next())
        .map(str::trim)
        .filter(|n| !n.is_empty() && !n.starts_with('#'))
        .collect();
    assert_eq!(
        names,
        [
            "crc32fast",
            "hearth-observability",
            "serde",
            "serde_json",
            "thiserror"
        ],
        "a new dependency needs a review for network access before it is added here"
    );
    for entry in fs::read_dir(root.join("src")).unwrap() {
        let path = entry.unwrap().path();
        let source = fs::read_to_string(&path).unwrap();
        for net in [
            "std::net",
            "TcpStream",
            "UdpSocket",
            "reqwest",
            "hyper",
            "http::",
        ] {
            assert!(!source.contains(net), "{} mentions {net}", path.display());
        }
    }
}
