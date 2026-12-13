//! Disk analysis data model. Pure data: no UI, no OS calls.

use std::path::PathBuf;

/// One category of file types for disk breakdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileCategory {
    Documents,
    Audio,
    Video,
    Images,
    Archives,
    Executables,
    Code,
    System,
    Other,
}

impl FileCategory {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Documents => "documents",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Images => "images",
            Self::Archives => "archives",
            Self::Executables => "executables",
            Self::Code => "code",
            Self::System => "system",
            Self::Other => "other",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Documents => "Documents",
            Self::Audio => "Audio",
            Self::Video => "Video",
            Self::Images => "Images",
            Self::Archives => "Archives",
            Self::Executables => "Executables",
            Self::Code => "Code",
            Self::System => "System",
            Self::Other => "Other",
        }
    }

    /// Classify a file by its extension.
    pub fn from_extension(ext: &str) -> Self {
        let ext = ext.to_lowercase();
        match ext.as_str() {
            "txt" | "doc" | "docx" | "pdf" | "rtf" | "odt" | "xls" | "xlsx" | "ppt"
            | "pptx" | "csv" | "md" => Self::Documents,
            "mp3" | "wav" | "flac" | "aac" | "ogg" | "wma" | "m4a" => Self::Audio,
            "mp4" | "avi" | "mkv" | "mov" | "wmv" | "flv" | "webm" | "m4v" => Self::Video,
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tiff" | "webp" | "ico" | "svg"
            | "raw" => Self::Images,
            "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "cab" => {
                Self::Archives
            }
            "exe" | "msi" | "dmg" | "pkg" | "deb" | "rpm" | "appimage" | "bat" | "sh" => {
                Self::Executables
            }
            "rs" | "py" | "js" | "ts" | "jsx" | "tsx" | "c" | "cpp" | "h" | "hpp" | "java"
            | "kt" | "swift" | "go" | "rb" | "php" | "cs" | "vb" | "scala" | "r" => {
                Self::Code
            }
            "dll" | "so" | "dylib" | "ini" | "log" | "dat" | "tmp" => {
                Self::System
            }
            _ => Self::Other,
        }
    }
}

/// Storage breakdown by category.
#[derive(Debug, Clone, Default)]
pub struct CategoryBreakdown {
    pub category: FileCategory,
    pub bytes: u64,
    pub file_count: u64,
}

/// One large file discovered during analysis.
#[derive(Debug, Clone)]
pub struct LargeFile {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub category: FileCategory,
    /// Last modified time as Unix timestamp.
    pub modified_unix: u64,
}

/// One old file (hasn't been modified in a long time).
#[derive(Debug, Clone)]
pub struct OldFile {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub category: FileCategory,
    pub modified_unix: u64,
    pub days_since_modified: u64,
}

/// One folder with its total size.
#[derive(Debug, Clone)]
pub struct FolderUsage {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub file_count: u64,
}

/// Result of analyzing a directory tree.
#[derive(Debug, Clone, Default)]
pub struct DiskAnalysis {
    pub root: PathBuf,
    pub analyzed_at_unix: i64,
    pub total_bytes: u64,
    pub total_files: u64,
    pub total_folders: u64,
    pub category_breakdown: Vec<CategoryBreakdown>,
    pub large_files: Vec<LargeFile>,
    pub old_files: Vec<OldFile>,
    pub largest_folders: Vec<FolderUsage>,
    /// True when analysis hit safety limits and results are incomplete.
    pub incomplete: bool,
}

impl DiskAnalysis {
    pub fn category_bytes(&self, cat: FileCategory) -> u64 {
        self.category_breakdown
            .iter()
            .find(|c| c.category == cat)
            .map_or(0, |c| c.bytes)
    }
}

impl Default for FileCategory {
    fn default() -> Self {
        Self::Other
    }
}
