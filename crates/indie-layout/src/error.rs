use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum LayoutError {
    #[error(
        "KLayout not found (looked in: {tried}). Install KLayout or set INDIE_KLAYOUT to its executable."
    )]
    NotFound { tried: String },
    #[error("INDIE_KLAYOUT is set to {0}, which is not a KLayout executable or folder")]
    BadOverride(PathBuf),
    #[error("failed to start {program}: {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("KLayout did not announce its bridge within {secs} s{log}")]
    StartupTimeout { secs: u64, log: String },
    #[error("KLayout exited ({status}) before the bridge was ready{log}")]
    ExitedEarly { status: String, log: String },
    #[error("KLayout exited ({0})")]
    Exited(String),
    #[error("cancelled")]
    Cancelled,
    #[error("`{command}` timed out after {secs} s")]
    Timeout { command: String, secs: u64 },
    #[error("the connection to KLayout was closed")]
    Disconnected,
    #[error("bridge protocol error: {0}")]
    Protocol(String),
    #[error("KLayout rejected `{command}`: {message}")]
    Remote { command: String, message: String },
    #[error("cannot give {0} to a KLayout running in WSL (not on a drive or a WSL path)")]
    PathTranslation(PathBuf),
    #[error("thumbnail failed: {0}")]
    Thumbnail(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
}

impl LayoutError {
    pub(crate) fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }
}
