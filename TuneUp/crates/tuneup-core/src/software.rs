//! Installed software data model. Pure data: no UI and no OS calls.
//!
//! Fields the OS does not report (publisher, version, size on some
//! platforms) are empty/`None` — callers must show "Not reported" rather
//! than inventing values.

/// One installed application as reported by the operating system.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SoftwareEntry {
    /// Stable-ish identifier: registry key path (Windows), .desktop file
    /// path (Linux), or .app bundle path (macOS).
    pub id: String,
    pub name: String,
    /// Empty when the OS does not report a publisher.
    pub publisher: String,
    /// Empty when the OS does not report a version.
    pub version: String,
    /// Where it is installed, when reported. Empty otherwise.
    pub install_location: String,
    /// Human-readable registration source, e.g. "Registry (all users)",
    /// "Applications (.desktop)", "Applications folder".
    pub source: String,
    /// Installed size in bytes when reported/calculated; `None` otherwise.
    pub size_bytes: Option<u64>,
    /// The app's own uninstall command as reported by the OS (Windows
    /// registry UninstallString/QuietUninstallString). Empty when the OS
    /// reports none or uninstalling isn't offered on this platform.
    pub uninstall_command: String,
    /// Install date as reported by the OS, "YYYY-MM-DD"; empty when not
    /// reported. This is not a last-used date.
    pub install_date: String,
}

/// One program upgrade offered by winget (Windows Package Manager).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgramUpgrade {
    /// Winget package id, e.g. "Git.Git".
    pub id: String,
    pub name: String,
    pub current_version: String,
    pub available_version: String,
    pub source: String,
}
