//! Confirmed deletion of disposable files.
//!
//! OpenCleaner builds and executes a reviewed plan for each bounded batch.
//! Every failure is retained so the user sees what was removed and what could
//! not be touched.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::model::{CleanCategoryId, CleanItem, CleanResult, DeleteError};

/// Overwrite one file's contents, flush them to disk, then delete it.
fn shred_one(path: &Path, zeroes: bool) -> std::io::Result<()> {
    use std::io::Write;

    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    let len = file.metadata()?.len();
    let mut buf = vec![0u8; 64 * 1024];
    // Small xorshift PRNG so a random overwrite needs no extra dependency.
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15
        ^ len
        ^ path.to_string_lossy().bytes().fold(0u64, |acc, b| {
            acc.wrapping_mul(31).wrapping_add(u64::from(b))
        });
    let mut remaining = len;
    while remaining > 0 {
        let chunk = remaining.min(buf.len() as u64) as usize;
        if !zeroes {
            for byte in &mut buf[..chunk] {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                *byte = state as u8;
            }
        }
        file.write_all(&buf[..chunk])?;
        remaining -= chunk as u64;
    }
    file.sync_all()?;
    drop(file);
    std::fs::remove_file(path)
}

/// Overwrite each file's contents, then delete it (Data Shredder).
///
/// `zeroes` picks a zero fill instead of a pseudo-random one. Failures are
/// recorded per file, exactly like [`delete_paths`].
pub fn shred_paths(paths: &[PathBuf], zeroes: bool) -> CleanResult {
    let mut result = CleanResult::default();
    for path in paths {
        if !path.exists() {
            result.deleted_files += 1;
            continue;
        }
        let size = std::fs::metadata(path).map_or(0, |m| m.len());
        match shred_one(path, zeroes) {
            Ok(()) => {
                result.deleted_files += 1;
                result.deleted_bytes += size;
            }
            Err(e) => result.errors.push(DeleteError {
                path: path.clone(),
                message: e.to_string(),
            }),
        }
    }
    result
}

/// Delete the given files, one attempt each.
///
/// Files that no longer exist are counted as already removed. Failures are
/// recorded per file.
pub fn delete_paths(paths: &[PathBuf]) -> CleanResult {
    let mut result = CleanResult::default();
    for path in paths {
        if !path.exists() {
            // Already gone; count it as freed space.
            result.deleted_files += 1;
            continue;
        }
        let size = std::fs::metadata(path).map_or(0, |m| m.len());
        match std::fs::remove_file(path) {
            Ok(()) => {
                result.deleted_files += 1;
                result.deleted_bytes += size;
            }
            Err(e) => result.errors.push(DeleteError {
                path: path.clone(),
                message: e.to_string(),
            }),
        }
    }
    result
}

/// Delete approved junk files through OpenCleaner's reviewed-plan executor,
/// honouring `cancel` between bounded batches.
///
/// Every item must still reside under a known root for its selected cleanup
/// category. The engine revalidates the path, symlink state, system protection
/// and root boundary immediately before removal.
pub fn delete_items(items: &[CleanItem], cancel: &AtomicBool) -> CleanResult {
    use opencleaner::cleaning::{Approvals, CleaningPlan};
    use opencleaner::config::{CleaningConfig, OpenCleanerConfig};
    use opencleaner::{DetectionConfidence, Engine, JunkCategory, JunkItem};

    const BATCH_SIZE: usize = 128;
    let mut result = CleanResult::default();
    if items.is_empty() {
        return result;
    }

    let engine = match Engine::new(OpenCleanerConfig {
        cleaning: CleaningConfig {
            dry_run: false,
            require_approval: true,
            ..CleaningConfig::default()
        },
        ..OpenCleanerConfig::default()
    }) {
        Ok(engine) => engine,
        Err(error) => {
            result.errors.extend(items.iter().map(|item| DeleteError {
                path: item.path.clone(),
                message: format!("OpenCleaner could not initialize: {error}"),
            }));
            return result;
        }
    };

    let roots_by_category: HashMap<CleanCategoryId, Vec<PathBuf>> = CleanCategoryId::ALL
        .into_iter()
        .map(|category| (category, crate::roots::category_roots(category)))
        .collect();
    let mut by_root: HashMap<PathBuf, Vec<&CleanItem>> = HashMap::new();
    for item in items {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let root = roots_by_category
            .get(&item.category)
            .into_iter()
            .flatten()
            .filter(|root| item.path.starts_with(root))
            .max_by_key(|root| root.components().count());
        let Some(root) = root.cloned() else {
            result.errors.push(DeleteError {
                path: item.path.clone(),
                message: "The selected path is outside the known safe roots for its category."
                    .into(),
            });
            continue;
        };
        if !item.path.exists() {
            // It disappeared after the scan; treat it as already gone, but
            // only after confirming its recorded category still has a safe root.
            result.deleted_files += 1;
            result.deleted_bytes = result.deleted_bytes.saturating_add(item.size_bytes);
            continue;
        }
        by_root.entry(root).or_default().push(item);
    }

    for (root, candidates) in by_root {
        for batch in candidates.chunks(BATCH_SIZE) {
            if cancel.load(Ordering::Relaxed) {
                return result;
            }
            let mut approvals = Approvals::new();
            let mut junk = Vec::with_capacity(batch.len());
            for item in batch {
                match std::fs::symlink_metadata(&item.path) {
                    Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {}
                    Ok(_) => {
                        result.errors.push(DeleteError {
                            path: item.path.clone(),
                            message: "OpenCleaner Junk Cleaner only removes regular files.".into(),
                        });
                        continue;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        result.deleted_files += 1;
                        result.deleted_bytes = result.deleted_bytes.saturating_add(item.size_bytes);
                        continue;
                    }
                    Err(error) => {
                        result.errors.push(DeleteError {
                            path: item.path.clone(),
                            message: error.to_string(),
                        });
                        continue;
                    }
                }
                approvals.approve(&item.path);
                junk.push(
                    JunkItem::new(
                        &item.path,
                        match item.category {
                            CleanCategoryId::TempFiles | CleanCategoryId::RecycleBin => {
                                JunkCategory::Temporary
                            }
                            CleanCategoryId::AppCaches
                            | CleanCategoryId::ThumbnailCaches
                            | CleanCategoryId::BrowserCaches => JunkCategory::Cache,
                        },
                        DetectionConfidence::High,
                        "explicitly selected in SparkPC Junk Cleaner",
                    )
                    .with_size(item.size_bytes),
                );
            }
            if junk.is_empty() {
                continue;
            }

            let plan = match CleaningPlan::plan_within(&junk, &approvals, Some(&root)) {
                Ok(plan) => plan,
                Err(error) => {
                    result.errors.extend(junk.iter().map(|item| DeleteError {
                        path: item.path().to_path_buf(),
                        message: format!("OpenCleaner could not create a safe plan: {error}"),
                    }));
                    continue;
                }
            };
            for skipped in plan.skipped() {
                result.errors.push(DeleteError {
                    path: skipped.path.clone(),
                    message: skipped.reason.clone(),
                });
            }
            let report = engine.clean_plan_within(&plan, &root);
            for removed in report.removed() {
                result.deleted_files += 1;
                result.deleted_bytes = result.deleted_bytes.saturating_add(removed.size);
            }
            result
                .errors
                .extend(report.failures().iter().map(|failure| DeleteError {
                    path: failure.path.clone(),
                    message: failure.reason.clone(),
                }));
        }
    }
    result
}

/// Human-readable explanation of a deletion outcome.
pub fn summarize(result: &CleanResult) -> String {
    let mut s = format!(
        "Deleted {} files, freeing {}.",
        result.deleted_files,
        format_bytes(result.deleted_bytes)
    );
    if result.error_count() > 0 {
        s.push_str(&format!(
            " {} file(s) could not be deleted (for example, a file was in use or access was denied).",
            result.error_count()
        ));
    }
    s
}

/// Format bytes using binary units.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletes_existing_files_and_reports_missing() {
        let dir = std::env::temp_dir().join(format!("tuneup-delete-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let keep = dir.join("keep.txt");
        std::fs::write(&keep, b"keep").unwrap();
        let gone = dir.join("gone.txt");
        std::fs::write(&gone, b"gone").unwrap();

        let items = vec![
            CleanItem {
                path: dir.join("missing.bin"),
                size_bytes: 99,
                category: crate::model::CleanCategoryId::TempFiles,
            },
            CleanItem {
                path: gone,
                size_bytes: 4,
                category: crate::model::CleanCategoryId::TempFiles,
            },
        ];
        let cancel = AtomicBool::new(false);
        let result = delete_items(&items, &cancel);
        assert_eq!(result.deleted_files, 2);
        assert_eq!(result.deleted_bytes, 103);
        assert!(result.all_deleted());
        assert!(keep.exists(), "the keep file must not be touched");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn open_cleaner_backend_rejects_paths_outside_the_selected_category_root() {
        let root = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("tuneup-cleaner-outside-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let outside = root.join("session.tmp");
        std::fs::write(&outside, b"must stay").unwrap();
        let items = [CleanItem {
            path: outside.clone(),
            size_bytes: 9,
            category: CleanCategoryId::TempFiles,
        }];

        let result = delete_items(&items, &AtomicBool::new(false));

        assert!(outside.exists(), "untrusted paths must not be deleted");
        assert_eq!(result.deleted_files, 0);
        assert_eq!(result.errors.len(), 1);
        assert!(result.errors[0].message.contains("outside the known safe roots"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn delete_paths_removes_listed_files() {
        let dir = std::env::temp_dir().join(format!("tuneup-delete-paths-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        std::fs::write(&a, b"aaaa").unwrap();
        std::fs::write(&b, b"bb").unwrap();
        let missing = dir.join("missing.txt");

        let result = delete_paths(&[a.clone(), b.clone(), missing.clone()]);
        assert_eq!(result.deleted_files, 3);
        assert_eq!(result.deleted_bytes, 6);
        assert!(result.all_deleted());
        assert!(!a.exists());
        assert!(!b.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
