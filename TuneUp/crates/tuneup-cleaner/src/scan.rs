//! Scanning for disposable files.
//!
//! OpenCleaner performs bounded, symlink-free directory scans and identifies
//! junk. SparkPC constrains those scans to known-safe roots and maps detections
//! into the UI's reviewable cleanup categories. Nothing is modified here.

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

fn build_engine(category: crate::model::CleanCategoryId) -> Result<opencleaner::Engine, String> {
    use opencleaner::config::{CleaningConfig, OpenCleanerConfig, ScanConfig};
    use opencleaner::Engine;

    const MAX_ENTRIES: u64 = 200_000;
    const MAX_DEPTH: usize = 64;

    let mut cleaning = CleaningConfig {
        dry_run: false,
        require_approval: true,
        ..CleaningConfig::default()
    };
    if category == crate::model::CleanCategoryId::RecycleBin {
        // The recycle-bin paths are already explicitly scoped by roots.rs.
        // Add a rule local to this category's engine so all entries in those
        // OS trash roots can be reviewed and cleared by the same engine.
        #[cfg(target_os = "windows")]
        cleaning
            .custom_rules
            .push("directory $Recycle.Bin category=temporary confidence=high".into());
        #[cfg(target_os = "linux")]
        cleaning
            .custom_rules
            .push("directory Trash category=temporary confidence=high".into());
        #[cfg(target_os = "macos")]
        cleaning
            .custom_rules
            .push("directory .Trash category=temporary confidence=high".into());
    }

    Engine::new(OpenCleanerConfig {
        cleaning,
        scanning: ScanConfig {
            max_entries: MAX_ENTRIES,
            max_depth: MAX_DEPTH,
            include_hidden: true,
            follow_symlinks: false,
            ..ScanConfig::default()
        },
        ..OpenCleanerConfig::default()
    })
    .map_err(|error| error.to_string())
}

/// Scan one explicitly-approved root through OpenCleaner. The result carries
/// only regular-file detections; directories never become recursive delete
/// requests in SparkPC's category list.
fn scan_engine_root(
    engine: &opencleaner::Engine,
    root: &Path,
    category: crate::model::CleanCategoryId,
    cancel: &AtomicBool,
) -> Result<(Vec<CleanItem>, Option<String>), String> {
    use opencleaner::scanner::CancellationToken;
    use opencleaner::DetectionConfidence;

    const MAX_ENTRIES: u64 = 200_000;
    let token = CancellationToken::new();
    let watcher_done = AtomicBool::new(false);
    let token_for_watcher = token.clone();
    let scan = std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            while !watcher_done.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    token_for_watcher.cancel();
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let scan = engine.scan_dir_with_cancellation(root, token);
        watcher_done.store(true, Ordering::Relaxed);
        let _ = watcher.join();
        scan
    })
    .map_err(|error| error.to_string())?;

    let mut error = None;
    if scan.is_cancelled() {
        error = Some("Scan cancelled; displayed results are partial.".into());
    }
    if scan.error_count() > 0 {
        error = Some(format!(
            "OpenCleaner skipped {} unreadable or inaccessible item(s).",
            scan.error_count()
        ));
    }
    if scan.scanned_entries() >= MAX_ENTRIES {
        error = Some(
            "OpenCleaner reached its scan safety limit; displayed results may be partial.".into(),
        );
    }

    let items = scan
        .items()
        .iter()
        .filter_map(|detected| {
            let metadata = detected.metadata().ok()?;
            if metadata.is_dir
                || metadata.is_symlink
                || detected.confidence() < DetectionConfidence::Medium
            {
                return None;
            }
            Some(CleanItem {
                path: detected.path().to_path_buf(),
                size_bytes: detected.size(),
                category,
            })
        })
        .collect();
    Ok((items, error))
}

/// Scan every safe cleanup root through the OpenCleaner detection engine and
/// map its detections back to SparkPC's user-facing category model.
pub fn scan_all(cancel: &AtomicBool) -> crate::model::CleanPlan {
    use crate::model::{CleanCategoryId, CleanCategoryResult, CleanPlan};
    use std::collections::HashSet;

    let mut plan = CleanPlan::default();
    for category in CleanCategoryId::ALL {
        let mut result = CleanCategoryResult {
            category,
            items: Vec::new(),
            total_bytes: 0,
            total_files: 0,
            error: None,
        };
        let roots = crate::roots::category_roots(category);
        if roots.is_empty() {
            plan.results.push(result);
            continue;
        }
        let engine = match build_engine(category) {
            Ok(engine) => engine,
            Err(error) => {
                result.error = Some(format!("OpenCleaner could not initialize: {error}"));
                plan.results.push(result);
                continue;
            }
        };
        let mut seen = HashSet::new();

        for root in roots {
            if cancel.load(Ordering::Relaxed) {
                result.error = Some("Scan cancelled; displayed results are partial.".into());
                break;
            }
            match scan_engine_root(&engine, &root, category, cancel) {
                Ok((items, error)) => {
                    if error.is_some() {
                        result.error = error;
                    }
                    for item in items {
                        if !seen.insert(item.path.clone()) {
                            continue;
                        }
                        result.total_bytes = result.total_bytes.saturating_add(item.size_bytes);
                        result.total_files = result.total_files.saturating_add(1);
                        result.items.push(item);
                    }
                }
                Err(error) => {
                    result.error = Some(format!("Could not scan {}: {error}", root.display()));
                }
            }
            if cancel.load(Ordering::Relaxed) {
                result.error = Some("Scan cancelled; displayed results are partial.".into());
                break;
            }
        }

        plan.total_bytes = plan.total_bytes.saturating_add(result.total_bytes);
        plan.total_files = plan.total_files.saturating_add(result.total_files);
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
    fn junk_scan_uses_opencleaner_detection_without_removing_files() {
        let root = std::env::temp_dir().join(format!(
            "tuneup-cleaner-opencleaner-scan-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let junk = root.join("session.tmp");
        let normal = root.join("notes.txt");
        std::fs::write(&junk, b"junk").unwrap();
        std::fs::write(&normal, b"keep").unwrap();

        let engine = build_engine(crate::model::CleanCategoryId::TempFiles).unwrap();
        let cancel = AtomicBool::new(false);
        let (items, error) = scan_engine_root(
            &engine,
            &root,
            crate::model::CleanCategoryId::TempFiles,
            &cancel,
        )
        .unwrap();

        assert!(error.is_none(), "unexpected scan error: {error:?}");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].path, junk);
        assert!(normal.exists(), "scanning must not remove unselected files");
        assert!(items[0].path.exists(), "scanning must not remove findings");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn collects_nested_files_with_sizes() {
        let root = scratch();
        let c = AtomicBool::new(false);
        let col = collect_files(
            &root,
            crate::model::CleanCategoryId::TempFiles,
            FileLimits::default(),
            &c,
        );
        let mut sizes: Vec<u64> = col.files.iter().map(|f| f.size_bytes).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, vec![50, 100]);
        assert_eq!(col.bytes, 150);
        assert!(!col.incomplete);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
