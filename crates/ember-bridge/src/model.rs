//! The bundled model file: its lock entry and the check made before loading.
//!
//! `resources/models/models.lock` pins the one model the installer ships: its
//! file name, SHA-256, size, licence and source URL. The backend never maps a
//! file that has not passed [`verify`] against that entry (`AC-AI-7`). A
//! [`VerifiedModel`] can only come from [`verify`], so the type system keeps the
//! check in front of every load.

use std::fmt;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The lock file name, next to the model in the resources directory.
pub const LOCK_FILE: &str = "models.lock";

/// Shown when the model file fails its check (`AC-AI-7`).
pub const DAMAGED_MESSAGE: &str =
    "Ember's model file is damaged. Reinstall Hearth Suite to repair it.";

/// Shown when a build has no model bundled (developer builds).
pub const NOT_INSTALLED_MESSAGE: &str =
    "Ember's model is not installed in this build. Install Hearth Suite from a release to use Ember.";

/// One model entry in `models.lock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelLock {
    /// A display name, for example `Phi-3-mini-4k-instruct Q4`.
    pub name: String,
    /// The file name inside the models directory.
    pub file: String,
    /// The expected SHA-256, lower-case hex.
    pub sha256: String,
    /// The expected size in bytes.
    pub size: u64,
    /// The SPDX licence identifier.
    pub licence: String,
    /// Where CI fetches the file from. Never read at run time.
    pub source: String,
}

/// Why a model could not be used.
#[derive(Debug)]
#[non_exhaustive]
pub enum ModelError {
    /// The lock file or the model file is absent.
    NotInstalled(String),
    /// The lock file does not parse.
    BadLock(String),
    /// The file's size or SHA-256 differs from the lock.
    Damaged(String),
}

impl ModelError {
    /// The message to show the user.
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::NotInstalled(_) => NOT_INSTALLED_MESSAGE,
            Self::BadLock(_) | Self::Damaged(_) => DAMAGED_MESSAGE,
        }
    }
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled(d) => write!(f, "model not installed: {d}"),
            Self::BadLock(d) => write!(f, "models.lock unreadable: {d}"),
            Self::Damaged(d) => write!(f, "model file damaged: {d}"),
        }
    }
}

impl std::error::Error for ModelError {}

impl ModelLock {
    /// Parse the first `[[model]]` entry of a `models.lock` document.
    ///
    /// The format is a TOML subset: `key = "value"` lines (and `size = N`),
    /// `#` comments, under a `[[model]]` header.
    ///
    /// # Errors
    /// [`ModelError::BadLock`] if a required key is missing or malformed.
    pub fn parse(text: &str) -> Result<Self, ModelError> {
        let mut in_model = false;
        let (mut name, mut file, mut sha256, mut size, mut licence, mut source) =
            (None, None, None, None, None, None);
        for raw in text.lines() {
            let line = raw.split_once('#').map_or(raw, |(a, _)| a).trim();
            if line.is_empty() {
                continue;
            }
            if line == "[[model]]" {
                if in_model {
                    break; // only the first entry is used
                }
                in_model = true;
                continue;
            }
            if !in_model {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| ModelError::BadLock(format!("not key = value: {line}")))?;
            let value = value.trim();
            let text = value.trim_matches('"').to_owned();
            match key.trim() {
                "name" => name = Some(text),
                "file" => file = Some(text),
                "sha256" => sha256 = Some(text.to_ascii_lowercase()),
                "size" => {
                    size = Some(
                        value
                            .replace('_', "")
                            .parse::<u64>()
                            .map_err(|_| ModelError::BadLock("size is not a number".into()))?,
                    );
                }
                "licence" => licence = Some(text),
                "source" => source = Some(text),
                _ => {}
            }
        }
        let need = |v: Option<String>, k: &str| {
            v.filter(|s| !s.is_empty())
                .ok_or_else(|| ModelError::BadLock(format!("missing {k}")))
        };
        let lock = Self {
            name: need(name, "name")?,
            file: need(file, "file")?,
            sha256: need(sha256, "sha256")?,
            size: size.ok_or_else(|| ModelError::BadLock("missing size".into()))?,
            licence: need(licence, "licence")?,
            source: need(source, "source")?,
        };
        if lock.sha256.len() != 64 || !lock.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ModelError::BadLock("sha256 is not 64 hex digits".into()));
        }
        if lock.file.contains(['/', '\\']) || lock.file.starts_with('.') {
            return Err(ModelError::BadLock("file must be a bare file name".into()));
        }
        Ok(lock)
    }

    /// Read and parse `<dir>/models.lock`.
    ///
    /// # Errors
    /// [`ModelError::NotInstalled`] if absent, [`ModelError::BadLock`] if malformed.
    pub fn load(dir: &Path) -> Result<Self, ModelError> {
        let path = dir.join(LOCK_FILE);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| ModelError::NotInstalled(format!("{}: {e}", path.display())))?;
        Self::parse(&text)
    }
}

/// A model file whose size and SHA-256 matched its lock entry.
#[derive(Debug, Clone)]
pub struct VerifiedModel {
    path: PathBuf,
    lock: ModelLock,
}

impl VerifiedModel {
    /// The verified file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The lock entry it matched.
    pub fn lock(&self) -> &ModelLock {
        &self.lock
    }
}

/// Verify the model in `dir` against `dir/models.lock`: size first (cheap),
/// then a streamed SHA-256 of the whole file.
///
/// # Errors
/// [`ModelError::NotInstalled`] if the lock or file is absent,
/// [`ModelError::BadLock`] if the lock is malformed, and
/// [`ModelError::Damaged`] if the size or hash differs.
pub fn verify(dir: &Path) -> Result<VerifiedModel, ModelError> {
    let lock = ModelLock::load(dir)?;
    let path = dir.join(&lock.file);
    let file = File::open(&path)
        .map_err(|e| ModelError::NotInstalled(format!("{}: {e}", path.display())))?;
    let len = file
        .metadata()
        .map_err(|e| ModelError::Damaged(e.to_string()))?
        .len();
    if len != lock.size {
        return Err(ModelError::Damaged(format!(
            "size {len}, expected {}",
            lock.size
        )));
    }
    let digest = sha256_of(file).map_err(|e| ModelError::Damaged(e.to_string()))?;
    if digest != lock.sha256 {
        return Err(ModelError::Damaged(
            "SHA-256 differs from models.lock".into(),
        ));
    }
    Ok(VerifiedModel { path, lock })
}

fn sha256_of(file: File) -> std::io::Result<String> {
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}
