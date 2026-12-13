//! Disk Analyzer wiring: analyzes a directory tree and maps results to Slint
//! display data. Also wires the "Clean" action, which deletes the files the
//! last analysis flagged (large files and old files).

use std::sync::{Arc, Mutex};
use std::sync::atomic::AtomicBool;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_cleaner::{delete_paths, summarize};
use tuneup_platform::format_bytes;
use tuneup_scanner::analyze_directory;

use crate::{
    CategoryBreakdownRow, DiskAnalysisResult, FolderUsageRow, LargeFileRow, OldFileRow,
    MainWindow,
};

fn to_cat_row(c: &tuneup_core::CategoryBreakdown, total_bytes: u64) -> CategoryBreakdownRow {
    CategoryBreakdownRow {
        category: c.category.title().into(),
        // Byte counts exceed i32; format in Rust instead of casting.
        bytes: format_bytes(c.bytes).into(),
        file_count: c.file_count as i32,
        percent: if total_bytes > 0 {
            c.bytes as f32 * 100.0 / total_bytes as f32
        } else {
            0.0
        },
    }
}

fn to_large_file_row(f: &tuneup_core::LargeFile) -> LargeFileRow {
    LargeFileRow {
        path: f.path.to_string_lossy().to_string().into(),
        size_bytes: format_bytes(f.size_bytes).into(),
        category: f.category.title().into(),
    }
}

fn to_old_file_row(f: &tuneup_core::OldFile) -> OldFileRow {
    OldFileRow {
        path: f.path.to_string_lossy().to_string().into(),
        size_bytes: format_bytes(f.size_bytes).into(),
        days_old: f.days_since_modified as i32,
    }
}

fn to_folder_row(f: &tuneup_core::FolderUsage) -> FolderUsageRow {
    FolderUsageRow {
        path: f.path.to_string_lossy().to_string().into(),
        size_bytes: format_bytes(f.size_bytes).into(),
        file_count: f.file_count as i32,
    }
}

/// Wires the Disk Analyzer screen. Call once from `create_main_window`.
pub fn init_disk(window: &MainWindow) {
    // Paths of the files flagged by the last analysis (large files and old
    // files). The "Clean" button deletes exactly these files.
    let clean_targets: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));

    {
        let weak = window.as_weak();
        let targets = clean_targets.clone();
        window.on_analyze_disk(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_disk_analyzing() {
                return;
            }

            // Analyze the user's home directory by default.
            let root = std::env::var_os("HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
                .unwrap_or_else(|| PathBuf::from("."));

            let cancel = AtomicBool::new(false);
            w.set_disk_status("".into());
            w.set_disk_cleaning(false);
            w.set_disk_analyzing(true);

            let weak = weak.clone();
            let targets = targets.clone();
            std::thread::spawn(move || {
                let analysis = analyze_directory(&root, &cancel);

                // Remember which files a later "Clean" would remove.
                let mut paths: Vec<PathBuf> = analysis
                    .large_files
                    .iter()
                    .map(|f| f.path.clone())
                    .chain(analysis.old_files.iter().map(|f| f.path.clone()))
                    .collect();
                paths.sort();
                paths.dedup();
                *targets.lock().unwrap() = paths;

                // Collect raw data (Send-safe) to pass to the UI thread.
                let categories: Vec<CategoryBreakdownRow> = analysis
                    .category_breakdown
                    .iter()
                    .map(|c| to_cat_row(c, analysis.total_bytes))
                    .collect();
                let large_files: Vec<LargeFileRow> = analysis
                    .large_files
                    .iter()
                    .map(to_large_file_row)
                    .collect();
                let old_files: Vec<OldFileRow> = analysis
                    .old_files
                    .iter()
                    .map(to_old_file_row)
                    .collect();
                let folders: Vec<FolderUsageRow> = analysis
                    .largest_folders
                    .iter()
                    .map(to_folder_row)
                    .collect();
                let total_bytes: slint::SharedString = format_bytes(analysis.total_bytes).into();
                let total_files = analysis.total_files as i32;
                let total_folders = analysis.total_folders as i32;
                let incomplete = analysis.incomplete;
                let root_text: slint::SharedString =
                    analysis.root.to_string_lossy().to_string().into();
                let status_text = format!(
                    "Done — analyzed {total_files} files ({total_bytes}) in {}",
                    analysis.root.display()
                );

                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_disk_analyzing(false);
                    w.set_disk_status(status_text.into());
                    w.set_disk_analysis(DiskAnalysisResult {
                        root: root_text,
                        total_bytes,
                        total_files,
                        total_folders,
                        incomplete,
                        categories: ModelRc::new(VecModel::from(categories)),
                        large_files: ModelRc::new(VecModel::from(large_files)),
                        old_files: ModelRc::new(VecModel::from(old_files)),
                        folders: ModelRc::new(VecModel::from(folders)),
                    });
                });
            });
        });
    }

    // Clean handler: deletes the files flagged by the last analysis.
    {
        let weak = window.as_weak();
        let targets = clean_targets.clone();
        window.on_clean_disk(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_disk_analyzing() {
                return;
            }
            let paths = targets.lock().unwrap().clone();
            if paths.is_empty() {
                return;
            }
            w.set_disk_status("".into());
            w.set_disk_storage_note("".into());
            w.set_disk_analyzing(true);
            w.set_disk_cleaning(true);

            let started = Instant::now();
            let weak = weak.clone();
            let targets_to_clear = targets.clone();
            std::thread::spawn(move || {
                let result = delete_paths(&paths);
                let note = summarize(&result);
                crate::append_action_log(
                    "disk-clean",
                    "Disk Analyzer clean",
                    &note,
                    result.error_count() == 0,
                );
                // Keep "Cleaning…" visible briefly; deleting <=200 small
                // entries can finish before a frame paints.
                let elapsed = started.elapsed();
                let min_visible = Duration::from_millis(900);
                if elapsed < min_visible {
                    std::thread::sleep(min_visible - elapsed);
                }
                let _ = weak.upgrade_in_event_loop(move |w| {
                    // The listed files are gone (or failed and are reported
                    // in the status): forget the targets and clear the
                    // results so stale entries can't be "deleted" again.
                    // Re-analyze to see what remains.
                    *targets_to_clear.lock().unwrap() = Vec::new();
                    w.set_disk_analyzing(false);
                    w.set_disk_cleaning(false);
                    w.set_disk_status(note.into());
                    w.set_disk_analysis(DiskAnalysisResult {
                        root: "".into(),
                        total_bytes: "0 B".into(),
                        total_files: 0,
                        total_folders: 0,
                        incomplete: false,
                        categories: ModelRc::new(VecModel::from(
                            Vec::<CategoryBreakdownRow>::new(),
                        )),
                        large_files: ModelRc::new(VecModel::from(Vec::<LargeFileRow>::new())),
                        old_files: ModelRc::new(VecModel::from(Vec::<OldFileRow>::new())),
                        folders: ModelRc::new(VecModel::from(Vec::<FolderUsageRow>::new())),
                    });
                });
            });
        });
    }
}
