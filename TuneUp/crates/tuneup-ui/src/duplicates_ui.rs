//! Duplicates tab wiring: scans the home folder for identical files
//! (size + SHA-256), lets the user review groups and tick removable
//! copies, then deletes only the selected copies.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_cleaner::{delete_paths, shred_paths, summarize};
use tuneup_core::{DuplicateGroup, DuplicateScan};
use tuneup_platform::format_bytes;
use tuneup_scanner::find_duplicates;

use crate::{DuplicateFileRow, DuplicateGroupRow, MainWindow};

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

fn to_group_row(g: &DuplicateGroup, selected: &HashSet<String>) -> DuplicateGroupRow {
    let keeper_name = g.files.first().map_or_else(String::new, |p| file_name(p));
    DuplicateGroupRow {
        id: format!("{}|{}", g.size_bytes, g.hash).into(),
        title: keeper_name.into(),
        detail: format!(
            "{} copies · {} each · {} reclaimable",
            g.files.len(),
            format_bytes(g.size_bytes),
            format_bytes(g.reclaimable_bytes())
        )
        .into(),
        files: ModelRc::new(VecModel::from(
            g.files
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let id = p.to_string_lossy().to_string();
                    DuplicateFileRow {
                        id: id.clone().into(),
                        name: file_name(p).into(),
                        path: p.to_string_lossy().to_string().into(),
                        size: format_bytes(g.size_bytes).into(),
                        keeper: i == 0,
                        selected: i > 0 && selected.contains(&id),
                    }
                })
                .collect::<Vec<_>>(),
        )),
    }
}

fn refresh_rows(
    w: &MainWindow,
    groups: &[DuplicateGroup],
    selected: &HashSet<String>,
) {
    let rows: Vec<DuplicateGroupRow> =
        groups.iter().map(|g| to_group_row(g, selected)).collect();
    w.set_duplicates_entries(ModelRc::new(VecModel::from(rows)));

    let total_groups = groups.len();
    let total_copies: usize = groups.iter().map(|g| g.copies()).sum();
    let reclaimable: u64 = groups.iter().map(|g| g.reclaimable_bytes()).sum();
    w.set_duplicates_groups_count(total_groups as i32);
    w.set_duplicates_copies_count(total_copies as i32);
    w.set_duplicates_reclaimable(format_bytes(reclaimable).into());

    let selected_files: Vec<&DuplicateGroup> = groups
        .iter()
        .filter(|g| g.files[1..].iter().any(|p| selected.contains(&p.to_string_lossy().to_string())))
        .collect();
    let selected_count = selected_files
        .iter()
        .map(|g| {
            g.files[1..]
                .iter()
                .filter(|p| selected.contains(&p.to_string_lossy().to_string()))
                .count()
        })
        .sum::<usize>();
    let selected_bytes: u64 = selected_files
        .iter()
        .map(|g| {
            g.size_bytes
                * g.files[1..]
                    .iter()
                    .filter(|p| selected.contains(&p.to_string_lossy().to_string()))
                    .count() as u64
        })
        .sum();
    w.set_duplicates_selected_count(selected_count as i32);
    w.set_duplicates_selected_size(format_bytes(selected_bytes).into());
    let removable_total: usize = total_copies;
    w.set_duplicates_select_all_value(
        removable_total > 0 && selected_count == removable_total,
    );
}

fn wait_min_visible(started: Instant, min: Duration) {
    let elapsed = started.elapsed();
    if elapsed < min {
        std::thread::sleep(min - elapsed);
    }
}

fn home_root() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Wires the Duplicates screen. Call once from `create_main_window`.
pub fn init_duplicates(window: &MainWindow) {
    let groups: Arc<Mutex<Vec<DuplicateGroup>>> = Arc::new(Mutex::new(Vec::new()));
    let selected: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));

    // ----- Scan -----
    {
        let weak = window.as_weak();
        let groups = groups.clone();
        let selected = selected.clone();
        window.on_scan_duplicates(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_duplicates_scanning() || w.get_duplicates_cleaning() {
                return;
            }
            w.set_duplicates_status("".into());
            w.set_duplicates_storage_note("".into());
            w.set_duplicates_scanning(true);
            let root = home_root();
            w.set_duplicates_root(root.display().to_string().into());

            let started = Instant::now();
            let weak = weak.clone();
            let groups = groups.clone();
            let selected = selected.clone();
            std::thread::spawn(move || {
                let cancel = std::sync::atomic::AtomicBool::new(false);
                let scan: DuplicateScan = find_duplicates(&root, &cancel);
                wait_min_visible(started, Duration::from_millis(900));
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_duplicates_scanning(false);
                    selected.lock().unwrap().clear();
                    w.set_duplicates_files_scanned(scan.files_scanned as i32);
                    w.set_duplicates_incomplete(scan.incomplete);
                    let status = if scan.groups.is_empty() {
                        format!(
                            "Done — scanned {} files. No identical duplicates found.",
                            scan.files_scanned
                        )
                    } else {
                        let copies = scan.total_copies();
                        let copies_text = if copies == 1 {
                            "1 extra copy".to_string()
                        } else {
                            format!("{copies} extra copies")
                        };
                        format!(
                            "Done — scanned {} files. Found {} duplicate group(s); {} reclaim {}.",
                            scan.files_scanned,
                            scan.groups.len(),
                            copies_text,
                            format_bytes(scan.reclaimable_bytes())
                        )
                    };
                    let list = scan.groups.clone();
                    refresh_rows(&w, &list, &selected.lock().unwrap().clone());
                    *groups.lock().unwrap() = list;
                    w.set_duplicates_status(status.into());
                });
            });
        });
    }

    // ----- Toggle one removable copy -----
    {
        let weak = window.as_weak();
        let groups = groups.clone();
        let selected = selected.clone();
        window.on_toggle_duplicate(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_duplicates_toggle_id().to_string();
            w.set_duplicates_toggle_id("".into());
            if id.is_empty() {
                return;
            }
            // Only removable copies (never the keeper) can be selected.
            let removable: HashSet<String> = groups
                .lock()
                .unwrap()
                .iter()
                .flat_map(|g| g.files[1..].iter().map(|p| p.to_string_lossy().to_string()))
                .collect();
            if !removable.contains(&id) {
                return;
            }
            {
                let mut sel = selected.lock().unwrap();
                if sel.contains(&id) {
                    sel.remove(&id);
                } else {
                    sel.insert(id);
                }
            }
            let groups_now = groups.lock().unwrap().clone();
            let selected_now = selected.lock().unwrap().clone();
            refresh_rows(&w, &groups_now, &selected_now);
        });
    }

    // ----- Select all duplicates / clear -----
    {
        let weak = window.as_weak();
        let groups = groups.clone();
        let selected = selected.clone();
        window.on_select_all_duplicates(move || {
            let Some(w) = weak.upgrade() else { return };
            let all = w.get_duplicates_select_all_value();
            let groups_now = groups.lock().unwrap().clone();
            {
                let mut sel = selected.lock().unwrap();
                if all {
                    for g in &groups_now {
                        for p in &g.files[1..] {
                            sel.insert(p.to_string_lossy().to_string());
                        }
                    }
                } else {
                    sel.clear();
                }
            }
            let selected_now = selected.lock().unwrap().clone();
            refresh_rows(&w, &groups_now, &selected_now);
        });
    }

    // ----- Delete selected copies -----
    {
        let weak = window.as_weak();
        let groups = groups.clone();
        let selected = selected.clone();
        window.on_clean_duplicates(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_duplicates_scanning() || w.get_duplicates_cleaning() {
                return;
            }
            let selected_now = selected.lock().unwrap().clone();
            let targets: Vec<PathBuf> = groups
                .lock()
                .unwrap()
                .iter()
                .flat_map(|g| g.files[1..].iter())
                .filter(|p| selected_now.contains(&p.to_string_lossy().to_string()))
                .cloned()
                .collect();
            if targets.is_empty() {
                w.set_duplicates_storage_note(
                    "Tick at least one duplicate copy first (the keeper is never deletable).".into(),
                );
                return;
            }
            w.set_duplicates_status("".into());
            w.set_duplicates_storage_note("".into());
            w.set_duplicates_cleaning(true);
            let started = Instant::now();

            // Data Shredder preference: overwrite before deleting when enabled.
            let (shred, zeroes) = match tuneup_platform::data_dir()
                .and_then(|dir| tuneup_storage::Storage::open(&dir.join("tuneup.sqlite3")).ok())
            {
                Some(s) => (
                    s.setting("shredder_enabled").ok().flatten().as_deref() == Some("1"),
                    s.setting("shredder_algorithm").ok().flatten().as_deref() == Some("ZERO"),
                ),
                None => (false, false),
            };

            let weak = weak.clone();
            let groups = groups.clone();
            let selected = selected.clone();
            std::thread::spawn(move || {
                let result = if shred {
                    shred_paths(&targets, zeroes)
                } else {
                    delete_paths(&targets)
                };
                let note = summarize(&result);
                crate::append_action_log(
                    "duplicate-clean",
                    "Duplicates clean",
                    &note,
                    result.error_count() == 0,
                );
                wait_min_visible(started, Duration::from_millis(900));
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_duplicates_cleaning(false);
                    w.set_duplicates_status(note.into());

                    // Drop deleted/missing paths from groups; keep files
                    // that failed to delete. Groups below 2 files vanish.
                    let failed: HashSet<String> = result
                        .errors
                        .iter()
                        .map(|e| e.path.to_string_lossy().to_string())
                        .collect();
                    let target_ids: HashSet<String> = targets
                        .iter()
                        .map(|p| p.to_string_lossy().to_string())
                        .collect();
                    let retained: Vec<DuplicateGroup> = groups
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|g| DuplicateGroup {
                            size_bytes: g.size_bytes,
                            hash: g.hash.clone(),
                            files: g
                                .files
                                .iter()
                                .filter(|p| {
                                    let id = p.to_string_lossy().to_string();
                                    !target_ids.contains(&id) || failed.contains(&id)
                                })
                                .cloned()
                                .collect(),
                        })
                        .filter(|g| g.files.len() >= 2)
                        .collect();
                    {
                        let mut sel = selected.lock().unwrap();
                        sel.retain(|id| failed.contains(id));
                    }
                    let selected_now = selected.lock().unwrap().clone();
                    *groups.lock().unwrap() = retained.clone();
                    refresh_rows(&w, &retained, &selected_now);
                    if result.error_count() > 0 {
                        w.set_duplicates_storage_note(
                            "Some files could not be deleted (in use? no permission?). They remain listed and selected."
                                .into(),
                        );
                    }
                });
            });
        });
    }
}
