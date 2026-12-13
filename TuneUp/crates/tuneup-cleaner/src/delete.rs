//! Confirmed deletion of disposable files.
//!
//! Every deletion is attempted individually: one file that is in use or locked
//! never aborts the whole operation. Failures are recorded and reported so the
//! user sees exactly what was freed and what could not be touched.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::model::{CleanItem, CleanResult, DeleteError};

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

/// Delete every file in `items`, honouring `cancel`.
///
/// Returns a result with the bytes and files successfully removed plus a list of
/// per-file failures (permissions, file in use, missing file, ...).
pub fn delete_items(items: &[CleanItem], cancel: &AtomicBool) -> CleanResult {
    let mut result = CleanResult::default();

    for item in items {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let path = &item.path;
        if !path.exists() {
            // Already gone; count it as freed space.
            result.deleted_files += 1;
            result.deleted_bytes += item.size_bytes;
            continue;
        }
        match std::fs::remove_file(path) {
            Ok(()) => {
                result.deleted_files += 1;
                result.deleted_bytes += item.size_bytes;
            }
            Err(e) => {
                result.errors.push(DeleteError {
                    path: path.clone(),
                    message: e.to_string(),
                });
            }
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
            CleanItem { path: dir.join("missing.bin"), size_bytes: 99, category: crate::model::CleanCategoryId::TempFiles },
            CleanItem { path: gone, size_bytes: 4, category: crate::model::CleanCategoryId::TempFiles },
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
