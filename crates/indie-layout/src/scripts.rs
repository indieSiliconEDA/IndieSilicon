//! The macros are embedded so the `indie` binary is self-contained; each launch writes them
//! into a private temporary directory. The same files ship in the engine image (see the
//! 8A status note) for runs that happen inside the container.

use std::path::{Path, PathBuf};

use crate::error::LayoutError;

pub const BRIDGE_SCRIPT: &str = include_str!("../../../engine/klayout/indie_bridge.py");
pub const THUMBNAIL_SCRIPT: &str = include_str!("../../../engine/klayout/render_thumbnail.py");

pub(crate) fn write_script(dir: &Path, name: &str, body: &str) -> Result<PathBuf, LayoutError> {
    let path = dir.join(name);
    std::fs::write(&path, body)
        .map_err(|e| LayoutError::io(format!("writing {}", path.display()), e))?;
    Ok(path)
}
