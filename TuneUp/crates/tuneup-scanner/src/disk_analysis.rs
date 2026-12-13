//! Disk analysis: walks a directory tree, categorizes files by type, finds large
//! and old files, and reports folder usage. Read-only.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tuneup_core::{
    CategoryBreakdown, DiskAnalysis, FileCategory, FolderUsage, LargeFile, OldFile,
};

/// Safety limits for disk analysis.
const MAX_ENTRIES: u64 = 500_000;
const MAX_LARGE_FILES: usize = 100;
const MAX_OLD_FILES: usize = 100;
const MAX_LARGEST_FOLDERS: usize = 15;
/// Files larger than this are considered "large" (50 MB).
const LARGE_FILE_THRESHOLD: u64 = 50 * 1024 * 1024;
/// Files older than this are considered "old" (90 days).
const OLD_FILE_DAYS: u64 = 90;
const OLD_FILE_SECS: u64 = OLD_FILE_DAYS * 86_400;

/// Analyze a directory tree and produce a [`DiskAnalysis`].
pub fn analyze_directory(root: &Path, cancel: &AtomicBool) -> DiskAnalysis {
    let started_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);

    let mut analysis = DiskAnalysis {
        root: root.to_path_buf(),
        analyzed_at_unix: started_at_unix,
        ..Default::default()
    };

    let mut category_bytes: std::collections::HashMap<FileCategory, u64> =
        std::collections::HashMap::new();
    let mut category_count: std::collections::HashMap<FileCategory, u64> =
        std::collections::HashMap::new();
    let mut large_files: Vec<LargeFile> = Vec::new();
    let mut old_files: Vec<OldFile> = Vec::new();
    let mut total_files = 0u64;
    let mut total_bytes = 0u64;
    let mut total_folders = 0u64;
    let mut incomplete = false;
    // Recursive (bytes, file count) per folder: every file contributes to
    // each ancestor folder up to and including the analyzed root.
    let mut folder_totals: std::collections::HashMap<std::path::PathBuf, (u64, u64)> =
        std::collections::HashMap::new();
    folder_totals.insert(root.to_path_buf(), (0, 0));

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());

    let mut stack = vec![root.to_path_buf()];
    let mut entries = 0u64;

    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read {
            entries += 1;
            if entries % 512 == 0
                && (cancel.load(Ordering::Relaxed) || entries > MAX_ENTRIES)
            {
                incomplete = true;
                break;
            }
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.is_dir() => {
                    total_folders += 1;
                    folder_totals.entry(path.clone()).or_insert((0, 0));
                    stack.push(path);
                }
                Ok(m) if m.is_file() => {
                    let size = m.len();
                    total_bytes += size;
                    total_files += 1;

                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("");
                    let cat = FileCategory::from_extension(ext);
                    *category_bytes.entry(cat).or_insert(0) += size;
                    *category_count.entry(cat).or_insert(0) += 1;

                    // Add this file to every ancestor folder up to the root.
                    let mut dir = path.parent();
                    while let Some(d) = dir {
                        let entry = folder_totals.entry(d.to_path_buf()).or_insert((0, 0));
                        entry.0 += size;
                        entry.1 += 1;
                        if d == root {
                            break;
                        }
                        dir = d.parent();
                    }

                    // Large files (all qualifying files are collected, then
                    // sorted and truncated below so the result really is the
                    // largest ones, not the first ones walked past).
                    if size >= LARGE_FILE_THRESHOLD {
                        let modified = m
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map_or(0, |d| d.as_secs());
                        large_files.push(LargeFile {
                            path: path.clone(),
                            size_bytes: size,
                            category: cat,
                            modified_unix: modified,
                        });
                    }

                    // Old files
                    if let Ok(modified) = m.modified() {
                        if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
                            let age_secs = now.saturating_sub(dur.as_secs());
                            if age_secs >= OLD_FILE_SECS {
                                old_files.push(OldFile {
                                    path,
                                    size_bytes: size,
                                    category: cat,
                                    modified_unix: dur.as_secs(),
                                    days_since_modified: age_secs / 86_400,
                                });
                            }
                        }
                    }
                }
                Ok(_) => {} // symlinks and special files are skipped
                Err(_) => {}
            }
        }
        if incomplete {
            break;
        }
    }

    analysis.total_bytes = total_bytes;
    analysis.total_files = total_files;
    analysis.total_folders = total_folders;
    analysis.incomplete = incomplete;

    for (cat, bytes) in category_bytes {
        analysis.category_breakdown.push(CategoryBreakdown {
            category: cat,
            bytes,
            file_count: category_count.get(&cat).copied().unwrap_or(0),
        });
    }
    analysis
        .category_breakdown
        .sort_by(|a, b| b.bytes.cmp(&a.bytes));

    large_files.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    large_files.truncate(MAX_LARGE_FILES);
    analysis.large_files = large_files;

    old_files.sort_by(|a, b| b.days_since_modified.cmp(&a.days_since_modified));
    old_files.truncate(MAX_OLD_FILES);
    analysis.old_files = old_files;

    // Largest subfolders (the analyzed root itself is excluded: it would
    // always be first with the overall total).
    let mut folders: Vec<FolderUsage> = folder_totals
        .into_iter()
        .filter(|(path, _)| path != root)
        .map(|(path, (size_bytes, file_count))| FolderUsage {
            path,
            size_bytes,
            file_count,
        })
        .collect();
    folders.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });
    folders.truncate(MAX_LARGEST_FOLDERS);
    analysis.largest_folders = folders;

    analysis
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_category_from_extension() {
        assert_eq!(FileCategory::from_extension("pdf"), FileCategory::Documents);
        assert_eq!(FileCategory::from_extension("mp4"), FileCategory::Video);
        assert_eq!(FileCategory::from_extension("jpg"), FileCategory::Images);
        assert_eq!(FileCategory::from_extension("zip"), FileCategory::Archives);
        assert_eq!(FileCategory::from_extension("exe"), FileCategory::Executables);
        assert_eq!(FileCategory::from_extension("rs"), FileCategory::Code);
        assert_eq!(FileCategory::from_extension("unknown"), FileCategory::Other);
    }

    #[test]
    fn folder_totals_and_largest_folders_are_computed() {
        let root = std::env::temp_dir().join(format!(
            "tuneup-disk-analysis-test-{}",
            std::process::id()
        ));
        let sub = root.join("sub");
        let nested = sub.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(sub.join("a.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(nested.join("b.bin"), vec![0u8; 50]).unwrap();
        std::fs::write(root.join("c.bin"), vec![0u8; 10]).unwrap();

        let cancel = std::sync::atomic::AtomicBool::new(false);
        let analysis = analyze_directory(&root, &cancel);

        assert_eq!(analysis.total_files, 3);
        assert_eq!(analysis.total_bytes, 160);
        assert_eq!(analysis.total_folders, 2);

        // Largest is `sub` (100 + nested's 50), then `nested` (50). The root
        // itself (160) is excluded from the list.
        assert_eq!(analysis.largest_folders.len(), 2);
        assert_eq!(analysis.largest_folders[0].path, sub);
        assert_eq!(analysis.largest_folders[0].size_bytes, 150);
        assert_eq!(analysis.largest_folders[0].file_count, 2);
        assert_eq!(analysis.largest_folders[1].path, nested);
        assert_eq!(analysis.largest_folders[1].size_bytes, 50);
        assert_eq!(analysis.largest_folders[1].file_count, 1);

        std::fs::remove_dir_all(&root).unwrap();
    }
}
