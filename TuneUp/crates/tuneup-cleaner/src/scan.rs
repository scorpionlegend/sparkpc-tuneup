//! Scanning for disposable files.
//!
//! Walks each configured root, collects every regular file with its size, and
//! enforces hard limits so a scan can never run forever or consume unbounded
//! memory. Symlinks are never followed and nothing is ever modified.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::model::{CleanCategoryId, CleanItem};

/// Hard limits on a single directory walk.
#[derive(Debug, Clone, Copy)]
pub struct FileLimits {
    pub max_entries: u64,
    pub max_files: u64,
    pub max_duration: Duration,
}

impl Default for FileLimits {
    fn default() -> Self {
        Self {
            max_entries: 200_000,
            max_files: 50_000,
            max_duration: Duration::from_secs(8),
        }
    }
}

/// Result of collecting files under one root.
#[derive(Debug, Clone, Default)]
pub struct FileCollection {
    pub files: Vec<CleanItem>,
    pub bytes: u64,
    /// True when a limit was hit or the scan was cancelled; totals are a lower bound.
    pub incomplete: bool,
}

/// Walk one directory tree and collect every regular file with its size.
pub fn collect_files(
    root: &Path,
    category: CleanCategoryId,
    limits: FileLimits,
    cancel: &AtomicBool,
) -> FileCollection {
    let started = Instant::now();
    let mut out = FileCollection::default();
    let mut entries = 0u64;
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read {
            entries += 1;
            if entries % 256 == 0
                && (cancel.load(Ordering::Relaxed) || started.elapsed() > limits.max_duration)
            {
                out.incomplete = true;
                return out;
            }
            if entries > limits.max_entries || out.files.len() as u64 >= limits.max_files {
                out.incomplete = true;
                return out;
            }
            let Ok(entry) = entry else {
                continue;
            };
            match std::fs::symlink_metadata(entry.path()) {
                Ok(m) if m.is_dir() => stack.push(entry.path()),
                Ok(m) if m.is_file() => {
                    out.files.push(CleanItem {
                        path: entry.path(),
                        size_bytes: m.len(),
                        category,
                    });
                    out.bytes += m.len();
                }
                Ok(_) => {} // symlinks and other special files are skipped
                Err(_) => {}
            }
        }
    }
    out
}

/// Scan every cleanup category and build a [`CleanPlan`].
pub fn scan_all(cancel: &AtomicBool) -> crate::model::CleanPlan {
    use crate::model::CleanCategoryId;

    let limits = FileLimits::default();
    let mut plan = crate::model::CleanPlan::default();

    for cat in CleanCategoryId::ALL {
        let mut result = crate::model::CleanCategoryResult {
            category: cat,
            items: Vec::new(),
            total_bytes: 0,
            total_files: 0,
            error: None,
        };
        for root in crate::roots::category_roots(cat) {
            let collected = collect_files(&root, cat, limits, cancel);
            let nfiles = collected.files.len() as u64;
            result.items.extend(collected.files);
            result.total_bytes += collected.bytes;
            result.total_files += nfiles;
            if collected.incomplete {
                result.error = Some(
                    "Measurement hit a safety limit and stopped early; the real total may be larger."
                        .to_string(),
                );
            }
            if cancel.load(Ordering::Relaxed) {
                break;
            }
        }
        plan.total_bytes += result.total_bytes;
        plan.total_files += result.total_files;
        plan.results.push(result);
        if cancel.load(Ordering::Relaxed) {
            break;
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::AtomicBool;

    fn scratch() -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("tuneup-cleaner-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("sub")).unwrap();
        std::fs::write(p.join("a.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(p.join("sub").join("b.bin"), vec![0u8; 50]).unwrap();
        p
    }

    #[test]
    fn collects_nested_files_with_sizes() {
        let root = scratch();
        let c = AtomicBool::new(false);
        let col = collect_files(&root, crate::model::CleanCategoryId::TempFiles, FileLimits::default(), &c);
        let mut sizes: Vec<u64> = col.files.iter().map(|f| f.size_bytes).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, vec![50, 100]);
        assert_eq!(col.bytes, 150);
        assert!(!col.incomplete);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
