//! Data model for the junk cleaner. Pure data: no I/O, no UI.
//!
//! Every item reported by the cleaner is located in a well-known, safe-to-remove
//! location (temporary files, application caches, thumbnail caches, the recycle bin
//! or trash, and browser caches). Personal documents are never included.

use std::path::PathBuf;

/// One category of safe, removable files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CleanCategoryId {
    TempFiles,
    AppCaches,
    ThumbnailCaches,
    RecycleBin,
    BrowserCaches,
}

impl CleanCategoryId {
    pub const ALL: [CleanCategoryId; 5] = [
        Self::TempFiles,
        Self::AppCaches,
        Self::ThumbnailCaches,
        Self::RecycleBin,
        Self::BrowserCaches,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::TempFiles => "temp-files",
            Self::AppCaches => "app-caches",
            Self::ThumbnailCaches => "thumbnail-caches",
            Self::RecycleBin => "recycle-bin",
            Self::BrowserCaches => "browser-caches",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::TempFiles => "Temporary files",
            Self::AppCaches => "Application caches",
            Self::ThumbnailCaches => "Thumbnail caches",
            Self::RecycleBin => "Recycle Bin / Trash",
            Self::BrowserCaches => "Browser caches",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::TempFiles => "System and application temporary files that are safe to remove.",
            Self::AppCaches => "Application cache data that apps recreate as needed.",
            Self::ThumbnailCaches => "Thumbnail and icon cache files regenerated on demand.",
            Self::RecycleBin => "Files already moved to the Recycle Bin or Trash.",
            Self::BrowserCaches => "Browser cache files that browsers re-download as needed.",
        }
    }

    /// A short, platform-agnostic note about why this category is safe.
    pub const fn safety_note(self) -> &'static str {
        match self {
            Self::TempFiles => "Temporary files are created by apps and the system and are safe to delete when not in use.",
            Self::AppCaches => "Caches hold data apps can recreate; deleting them may slow the next launch of some apps.",
            Self::ThumbnailCaches => "Thumbnails are regenerated when folders are opened again.",
            Self::RecycleBin => "These files have already been deleted by you and are awaiting permanent removal.",
            Self::BrowserCaches => "Browsers re-download cached web content when it is needed again.",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }
}

/// One disposable file discovered during a scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanItem {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub category: CleanCategoryId,
}

/// Result of scanning one category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanCategoryResult {
    pub category: CleanCategoryId,
    /// All disposable files found in this category (bounded by scan limits).
    pub items: Vec<CleanItem>,
    pub total_bytes: u64,
    pub total_files: u64,
    /// Set when part of the category could not be read (permissions, in-use files).
    pub error: Option<String>,
}

/// Result of scanning every enabled category.
#[derive(Debug, Clone, Default)]
pub struct CleanPlan {
    pub results: Vec<CleanCategoryResult>,
    pub total_bytes: u64,
    pub total_files: u64,
}

impl CleanPlan {
    pub fn category(&self, id: CleanCategoryId) -> Option<&CleanCategoryResult> {
        self.results.iter().find(|r| r.category == id)
    }

    pub fn selected_bytes(&self, selected: &[CleanCategoryId]) -> u64 {
        selected
            .iter()
            .filter_map(|id| self.category(*id))
            .map(|r| r.total_bytes)
            .sum()
    }

    pub fn selected_files(&self, selected: &[CleanCategoryId]) -> u64 {
        selected
            .iter()
            .filter_map(|id| self.category(*id))
            .map(|r| r.total_files)
            .sum()
    }
}

/// Errors that can occur while deleting a single file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteError {
    pub path: PathBuf,
    pub message: String,
}

/// Result of a confirmed cleanup operation.
#[derive(Debug, Clone, Default)]
pub struct CleanResult {
    pub deleted_bytes: u64,
    pub deleted_files: u64,
    /// Files that could not be deleted, with why.
    pub errors: Vec<DeleteError>,
}

impl CleanResult {
    pub fn error_count(&self) -> u32 {
        self.errors.len() as u32
    }

    /// True when every selected file was deleted successfully.
    pub fn all_deleted(&self) -> bool {
        self.errors.is_empty()
    }
}
