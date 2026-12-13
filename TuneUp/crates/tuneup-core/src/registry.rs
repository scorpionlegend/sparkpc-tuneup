//! Registry-cleaner data model. Pure data: no UI and no OS calls.

/// One registry change to apply during a clean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryOp {
    /// Delete a whole key (and its subkeys) by registry path,
    /// e.g. `HKEY_LOCAL_MACHINE\Software\...\Uninstall\{guid}`.
    DeleteKey(String),
    /// Delete one value under a key.
    DeleteValue { key: String, name: String },
}

/// One objectively broken registry reference found by a scan, with
/// the operations that would remove it. Nothing is included based on
/// guesswork: every issue has a concrete missing target as evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryIssue {
    pub id: String,
    /// Category label, e.g. "Broken uninstall entries".
    pub category: String,
    /// Short title (entry/value name or app display name).
    pub title: String,
    /// Evidence/detail line (full key path + missing target).
    pub detail: String,
    pub ops: Vec<RegistryOp>,
}

/// Outcome of a registry clean, including backup files written first.
#[derive(Debug, Clone, Default)]
pub struct RegistryCleanResult {
    pub cleaned: u64,
    pub failed: u64,
    pub backup_files: Vec<std::path::PathBuf>,
    pub errors: Vec<String>,
    /// Ids of issues that could not be fully removed (still present).
    pub failed_ids: Vec<String>,
}
