//! Duplicate-file data model. Pure data: no UI and no OS calls.

use std::path::PathBuf;

/// A set of files with identical size and identical SHA-256 content hash.
///
/// `files` is sorted with the keeper first (shortest path, then
/// lexicographic). The keeper is the copy to keep; every later entry is
/// a removable duplicate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub size_bytes: u64,
    /// Lowercase hex SHA-256 of the file contents.
    pub hash: String,
    pub files: Vec<PathBuf>,
}

impl DuplicateGroup {
    /// Number of removable copies (all files except the keeper).
    pub fn copies(&self) -> usize {
        self.files.len().saturating_sub(1)
    }

    /// Bytes freed by deleting every removable copy.
    pub fn reclaimable_bytes(&self) -> u64 {
        self.size_bytes * self.copies() as u64
    }
}

/// Result of a duplicate scan over one directory tree.
#[derive(Debug, Clone, Default)]
pub struct DuplicateScan {
    pub root: PathBuf,
    pub groups: Vec<DuplicateGroup>,
    pub files_scanned: u64,
    /// True when safety limits hit or the scan was cancelled.
    pub incomplete: bool,
}

impl DuplicateScan {
    pub fn total_copies(&self) -> usize {
        self.groups.iter().map(|g| g.copies()).sum()
    }

    pub fn reclaimable_bytes(&self) -> u64 {
        self.groups.iter().map(|g| g.reclaimable_bytes()).sum()
    }
}
