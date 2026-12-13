//! Broken-shortcut data model. Pure data: no UI and no OS calls.

use std::path::PathBuf;

/// One shortcut whose target no longer exists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrokenShortcut {
    /// Display name (shortcut file stem).
    pub name: String,
    /// Shortcut file path (.lnk on Windows, .desktop on Linux).
    pub shortcut_path: PathBuf,
    /// Target path/program as reported by the shortcut.
    pub target: String,
}
