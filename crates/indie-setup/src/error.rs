use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("unknown bundle `{0}` (known: {1})")]
    UnknownBundle(String, String),
    #[error("bundle `{bundle}` has no build for this platform ({platform})")]
    UnsupportedPlatform { bundle: String, platform: String },
    #[error("cannot find a tools directory (set INDIE_TOOLS_DIR or pass --tools-dir)")]
    NoToolsDir,
    #[error("refusing to download {0}: only https:// URLs are allowed")]
    InsecureUrl(String),
    #[error("download failed: {0}")]
    Download(String),
    #[error("sha256 mismatch for {what}: expected {expected}, got {actual}")]
    HashMismatch {
        what: String,
        expected: String,
        actual: String,
    },
    #[error("unsafe archive entry `{entry}`: {reason}")]
    UnsafeEntry { entry: String, reason: String },
    #[error("invalid archive: {0}")]
    BadArchive(String),
    #[error("cancelled")]
    Cancelled,
    #[error(
        "another `indie setup` seems to be running (lock file {0} exists; delete it if that is not so)"
    )]
    Locked(PathBuf),
    #[error("{0}")]
    State(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, SetupError>;

pub(crate) trait IoContext<T> {
    fn ctx(self, what: impl FnOnce() -> String) -> Result<T>;
}

impl<T> IoContext<T> for std::io::Result<T> {
    fn ctx(self, what: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|source| SetupError::Io {
            context: what(),
            source,
        })
    }
}
