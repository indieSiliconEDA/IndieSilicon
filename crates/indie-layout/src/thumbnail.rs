//! Batch-mode thumbnails: `klayout -zz -nc -rx -r render_thumbnail.py -rd ...`, no window.

use std::path::{Path, PathBuf};
use std::time::Duration;

use indie_exec::process::run_command;

use crate::scripts::{THUMBNAIL_SCRIPT, write_script};
use crate::{CancelToken, KLayout, LayoutError};

#[derive(Debug, Clone)]
pub struct ThumbnailOptions {
    pub gds: PathBuf,
    pub out: PathBuf,
    pub width: u32,
    pub height: u32,
    pub lyp: Option<PathBuf>,
    pub timeout: Duration,
}

impl ThumbnailOptions {
    pub fn new(gds: impl Into<PathBuf>, out: impl Into<PathBuf>) -> Self {
        Self {
            gds: gds.into(),
            out: out.into(),
            width: 512,
            height: 512,
            lyp: None,
            timeout: Duration::from_secs(120),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ThumbnailResult {
    pub png: PathBuf,
    pub width: u32,
    pub height: u32,
    pub top_cell: Option<String>,
    pub duration_ms: u128,
}

impl KLayout {
    /// Renders `opts.gds` (GDS or OASIS) to a PNG. Cancellation and the timeout kill the
    /// KLayout process tree.
    pub fn thumbnail(
        &self,
        opts: &ThumbnailOptions,
        cancel: &CancelToken,
    ) -> Result<ThumbnailResult, LayoutError> {
        if !opts.gds.is_file() {
            return Err(LayoutError::Invalid(format!(
                "no such layout file: {}",
                opts.gds.display()
            )));
        }
        if !(16..=16384).contains(&opts.width) || !(16..=16384).contains(&opts.height) {
            return Err(LayoutError::Invalid(
                "thumbnail size must be between 16 and 16384 pixels".into(),
            ));
        }
        if let Some(parent) = opts.out.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| LayoutError::io(format!("creating {}", parent.display()), e))?;
        }
        let dir = tempfile::Builder::new()
            .prefix("indie-klayout-")
            .tempdir()
            .map_err(|e| LayoutError::io("creating a temporary folder", e))?;
        let script = write_script(dir.path(), "render_thumbnail.py", THUMBNAIL_SCRIPT)?;

        // Stale output must not pass for a fresh render.
        let _ = std::fs::remove_file(&opts.out);

        let mut args: Vec<String> = vec![
            "-zz".into(),
            "-nc".into(),
            "-rx".into(),
            "-r".into(),
            self.host_path(&script)?,
            "-rd".into(),
            format!("gds={}", self.host_path(&opts.gds)?),
            "-rd".into(),
            format!("out={}", self.host_path(&opts.out)?),
            "-rd".into(),
            format!("w={}", opts.width),
            "-rd".into(),
            format!("h={}", opts.height),
        ];
        if let Some(lyp) = &opts.lyp {
            args.push("-rd".into());
            args.push(format!("lyp={}", self.host_path(lyp)?));
        }
        let program = self.program.display().to_string();
        let out = run_command(
            self.command(&args, &[]),
            Some(opts.timeout),
            cancel,
            &|_, _| {},
            &|_| true,
        )
        .map_err(|e| match e {
            indie_exec::ExecError::Spawn { source, .. } => LayoutError::Spawn { program, source },
            other => LayoutError::Thumbnail(other.to_string()),
        })?;
        if out.cancelled {
            let _ = std::fs::remove_file(&opts.out);
            return Err(LayoutError::Cancelled);
        }
        if out.timed_out {
            let _ = std::fs::remove_file(&opts.out);
            return Err(LayoutError::Timeout {
                command: "thumbnail".into(),
                secs: opts.timeout.as_secs(),
            });
        }
        if !out.success() || !Path::new(&opts.out).is_file() {
            let detail = format!("{}{}", out.stderr, out.stdout);
            let detail = detail.trim();
            return Err(LayoutError::Thumbnail(format!(
                "KLayout exited with {:?}{}{}",
                out.exit_code,
                if detail.is_empty() { "" } else { ": " },
                detail
            )));
        }
        Ok(ThumbnailResult {
            png: opts.out.clone(),
            width: opts.width,
            height: opts.height,
            top_cell: parse_top_cell(&out.stdout),
            duration_ms: out.duration_ms,
        })
    }
}

fn parse_top_cell(stdout: &str) -> Option<String> {
    stdout
        .lines()
        .find_map(|l| l.strip_prefix("indie-thumbnail: ok "))
        .and_then(|rest| rest.split_whitespace().next())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_script_success_line() {
        assert_eq!(
            parse_top_cell("noise\nindie-thumbnail: ok TOP 3\n").as_deref(),
            Some("TOP")
        );
        assert_eq!(parse_top_cell("ERROR: boom"), None);
    }

    #[test]
    fn rejects_bad_input_before_starting_anything() {
        let k = KLayout {
            program: "does-not-exist".into(),
            origin: crate::Origin::Native,
            distro: None,
            warnings: vec![],
        };
        let e = k
            .thumbnail(
                &ThumbnailOptions::new("missing.gds", "out.png"),
                &CancelToken::new(),
            )
            .unwrap_err();
        assert!(matches!(e, LayoutError::Invalid(_)), "{e}");
    }
}
