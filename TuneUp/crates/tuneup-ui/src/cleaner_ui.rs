//! Junk Cleaner wiring: maps scan results to Slint display data, runs scans and
//! confirmed cleanups off the UI thread, and logs operations to SQLite.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use tuneup_cleaner::{
    delete_items, delete_paths, scan_all, summarize, CleanCategoryId, CleanItem, CleanPlan,
};
use tuneup_platform::format_bytes;
use tuneup_storage::Storage;

use crate::{
    CleanCategoryItem, CleanFileItem, CleanResultData, MainWindow, ShortcutRow,
};

pub type SharedCleanerState = Arc<Mutex<CleanerState>>;

/// Persistent state for the cleaner: the storage handle and the last scan plan
/// (so deletions know exactly which files to remove).
pub struct CleanerState {
    pub storage: Option<Storage>,
    pub plan: Option<CleanPlan>,
    /// Cleaning mode: "BASIC" (temp/cache preselected), "FULL" (all), or
    /// "CUSTOM" (preserve manual ticks).
    pub mode: String,
    /// Category sort: "size" (default), "items", or "name".
    pub sort_mode: String,
    /// Active sub-tab filter: "disk" (excludes browser caches) or "browser".
    pub subtab: String,
    pub shortcuts: Vec<tuneup_core::BrokenShortcut>,
    pub selected_shortcuts: std::collections::HashSet<String>,
    /// Set by the Cancel button to stop the running scan or cleanup.
    pub cancel: Arc<AtomicBool>,
}

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn empty_result() -> CleanResultData {
    CleanResultData {
        completed: false,
        bytes_freed: "0 B".into(),
        files_deleted: 0,
        error_count: 0,
        summary: "".into(),
    }
}

/// Recompute selected totals from the plan (u64 sums, so multi-GB
/// categories don't overflow the i32 display props).
fn recompute_selected(window: &MainWindow, plan: Option<&CleanPlan>) {
    let cats = window.get_cleaner_categories();
    let (mut bytes, mut files) = (0u64, 0u64);
    for c in cats.iter() {
        if !c.selected {
            continue;
        }
        match plan.and_then(|p| {
            p.results
                .iter()
                .find(|r| r.category.id() == c.id.as_str())
        }) {
            Some(r) => {
                bytes += r.total_bytes;
                files += r.total_files;
            }
            None => {
                bytes += c.size_bytes.max(0) as u64;
                files += c.file_count.max(0) as u64;
            }
        }
    }
    window.set_cleaner_selected_bytes(bytes.min(i32::MAX as u64) as i32);
    window.set_cleaner_selected_files(files.min(i32::MAX as u64) as i32);
    window.set_cleaner_selected_size(format_bytes(bytes).into());
}

/// Format the total byte count (u64) into its human-readable string.
fn set_total_size(window: &MainWindow, total_bytes: u64) {
    window.set_cleaner_total_size(format_bytes(total_bytes).into());
}

fn basic_selected(category: CleanCategoryId) -> bool {
    matches!(
        category,
        CleanCategoryId::TempFiles
            | CleanCategoryId::AppCaches
            | CleanCategoryId::ThumbnailCaches
            | CleanCategoryId::BrowserCaches
    )
}

/// Build display rows from a plan applying mode preselection and sorting.
/// `preserved` holds currently-ticked category ids (CUSTOM mode).
fn build_items(
    plan: &CleanPlan,
    mode: &str,
    sort_mode: &str,
    preserved: &std::collections::HashSet<String>,
    subtab: &str,
) -> Vec<CleanCategoryItem> {
    let mut items: Vec<CleanCategoryItem> = plan
        .results
        .iter()
        .filter(|r| match subtab {
            "browser" => r.category == CleanCategoryId::BrowserCaches,
            _ => r.category != CleanCategoryId::BrowserCaches,
        })
        .map(|r| {
            let category = CleanCategoryId::from_id(r.category.id()).unwrap_or(r.category);
            let available = r.total_files > 0;
            let selected = available
                && match mode {
                    "FULL" => true,
                    "CUSTOM" => preserved.contains(category.id()),
                    _ => basic_selected(category),
                };
            CleanCategoryItem {
                id: category.id().into(),
                title: category.title().into(),
                description: category.description().into(),
                safety_note: category.safety_note().into(),
                selected,
                size_bytes: r.total_bytes.min(i32::MAX as u64) as i32,
                size: format_bytes(r.total_bytes).into(),
                file_count: r.total_files.min(i32::MAX as u64) as i32,
                available,
                note: r.error.clone().unwrap_or_default().into(),
            }
        })
        .collect();
    match sort_mode {
        "items" => items.sort_by(|a, b| b.file_count.cmp(&a.file_count)),
        "name" => items.sort_by(|a, b| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
        }),
        _ => items.sort_by(|a, b| {
            let total = |id: &slint::SharedString| {
                plan.results
                    .iter()
                    .find(|r| r.category.id() == id.as_str())
                    .map(|r| r.total_bytes)
                    .unwrap_or(0)
            };
            total(&b.id).cmp(&total(&a.id))
        }),
    }
    items
}

/// Map a scan plan to display data, keeping the plan in `state` for deletion.
fn apply_plan(window: &MainWindow, state: &SharedCleanerState) {
    let (plan, mode, sort_mode, subtab) = match state.lock() {
        Ok(s) => (
            s.plan.clone(),
            s.mode.clone(),
            s.sort_mode.clone(),
            s.subtab.clone(),
        ),
        Err(_) => (
            None,
            "BASIC".to_string(),
            "size".to_string(),
            "disk".to_string(),
        ),
    };
    let Some(plan) = plan else {
        window.set_cleaner_categories(ModelRc::default());
        window.set_cleaner_total_bytes(0);
        window.set_cleaner_total_files(0);
        window.set_cleaner_category_count(0);
        window.set_cleaner_selected_bytes(0);
        window.set_cleaner_selected_files(0);
        set_total_size(window, 0);
        return;
    };

    let preserved: std::collections::HashSet<String> = if mode == "CUSTOM" {
        window
            .get_cleaner_categories()
            .iter()
            .filter(|c| c.selected)
            .map(|c| c.id.to_string())
            .collect()
    } else {
        std::collections::HashSet::new()
    };
    let items = build_items(&plan, &mode, &sort_mode, &preserved, &subtab);
    let visible = |r: &tuneup_cleaner::CleanCategoryResult| match subtab.as_str() {
        "browser" => r.category == CleanCategoryId::BrowserCaches,
        _ => r.category != CleanCategoryId::BrowserCaches,
    };
    let total_bytes: u64 = plan
        .results
        .iter()
        .filter(|r| visible(r))
        .map(|r| r.total_bytes)
        .sum();
    let total_files: u64 = plan
        .results
        .iter()
        .filter(|r| visible(r))
        .map(|r| r.total_files)
        .sum();
    let category_count = plan
        .results
        .iter()
        .filter(|r| visible(r) && r.total_files > 0)
        .count() as u32;

    window.set_cleaner_categories(ModelRc::new(VecModel::from(items)));
    window.set_cleaner_total_bytes(total_bytes.min(i32::MAX as u64) as i32);
    window.set_cleaner_total_files(total_files.min(i32::MAX as u64) as i32);
    window.set_cleaner_category_count(category_count as i32);
    set_total_size(window, total_bytes);
    recompute_selected(window, Some(&plan));
}

/// Scan for junk on a worker thread and apply the current mode/sort/sub-tab to
/// the results. Shared by the RE-SCAN button and the cleaning-mode pills (a
/// mode click with no scan yet starts one so the choice has something to
/// apply to).
fn start_scan(w: &MainWindow, state: &SharedCleanerState) {
    if w.get_cleaner_cleaning() {
        return;
    }
    let weak = w.as_weak();
    let state = state.clone();
    let flag = match state.lock() {
        Ok(s) => {
            s.cancel.store(false, Ordering::Relaxed);
            s.cancel.clone()
        }
        Err(_) => Arc::new(AtomicBool::new(false)),
    };
    w.set_cleaner_cleaning(true);
    w.set_cleaner_progress(0.0);
    w.set_cleaner_step("Scanning for junk files…".into());
    w.set_cleaner_result(empty_result());

    std::thread::spawn(move || {
        let report = scan_all(&flag);

        if let Ok(mut s) = state.lock() {
            s.plan = Some(report);
        }

        let _ = weak.upgrade_in_event_loop(move |w| {
            w.set_cleaner_cleaning(false);
            apply_plan(&w, &state);
            w.set_cleaner_last_scan(crate::maintenance_ui::format_datetime(now_unix()).into());
            if w.get_cleaner_storage_note().is_empty() {
                w.set_cleaner_storage_note("".into());
            }
        });
    });
}

fn refresh_shortcut_rows(w: &MainWindow, state: &SharedCleanerState) {
    let (rows, count, all) = {
        let s = state.lock().unwrap();
        (
            shortcut_rows(&s.shortcuts, &s.selected_shortcuts),
            s.selected_shortcuts.len(),
            !s.shortcuts.is_empty() && s.selected_shortcuts.len() == s.shortcuts.len(),
        )
    };
    w.set_cleaner_shortcuts(ModelRc::new(VecModel::from(rows)));
    w.set_cleaner_shortcuts_selected_count(count as i32);
    w.set_cleaner_shortcuts_select_all_value(all);
}

fn shortcut_rows(
    shortcuts: &[tuneup_core::BrokenShortcut],
    selected: &std::collections::HashSet<String>,
) -> Vec<ShortcutRow> {
    shortcuts
        .iter()
        .map(|s| {
            let id = s.shortcut_path.to_string_lossy().to_string();
            ShortcutRow {
                id: id.clone().into(),
                name: s.name.clone().into(),
                path: s.shortcut_path.to_string_lossy().to_string().into(),
                target: s.target.clone().into(),
                selected: selected.contains(&id),
            }
        })
        .collect()
}

pub fn init(window: &MainWindow) -> SharedCleanerState {
    let (storage, note) = match tuneup_platform::data_dir() {
        None => (None, "Cleanup history is unavailable: no data directory could be determined.".to_string()),
        Some(dir) => match Storage::open(&dir.join("tuneup.sqlite3")) {
            Ok(s) => (Some(s), String::new()),
            Err(e) => (None, format!("Cleanup history is unavailable: could not open the database ({e}).")),
        },
    };
    let state: SharedCleanerState = Arc::new(Mutex::new(CleanerState {
        storage,
        plan: None,
        mode: "BASIC".to_string(),
        sort_mode: "size".to_string(),
        subtab: "disk".to_string(),
        shortcuts: Vec::new(),
        selected_shortcuts: std::collections::HashSet::new(),
        cancel: Arc::new(AtomicBool::new(false)),
    }));

    window.set_cleaner_storage_note(note.clone().into());
    apply_plan(window, &state);

    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_start_cleaner_scan(move || {
            let Some(w) = weak.upgrade() else { return };
            start_scan(&w, &state);
        });
    }

    {
        // Dashboard "CLEAN ALL": scan and remove the safe junk categories
        // (temporary files, app/thumbnail caches, browser caches) in one go.
        let weak = window.as_weak();
        let state = state.clone();
        window.on_quick_clean(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_cleaner_cleaning() {
                return;
            }
            w.set_cleaner_cleaning(true);
            w.set_cleaner_progress(0.0);
            w.set_cleaner_step("Quick clean: scanning for junk…".into());
            w.set_cleaner_status("".into());

            let weak = weak.clone();
            let state = state.clone();
            std::thread::spawn(move || {
                let flag = match state.lock() {
                    Ok(s) => {
                        s.cancel.store(false, Ordering::Relaxed);
                        s.cancel.clone()
                    }
                    Err(_) => Arc::new(AtomicBool::new(false)),
                };
                let report = scan_all(&flag);
                let safe = [
                    CleanCategoryId::TempFiles,
                    CleanCategoryId::AppCaches,
                    CleanCategoryId::ThumbnailCaches,
                    CleanCategoryId::BrowserCaches,
                ];
                let items: Vec<CleanItem> = report
                    .results
                    .iter()
                    .filter(|r| safe.contains(&r.category))
                    .flat_map(|r| r.items.iter().cloned())
                    .collect();
                let cleaned: std::collections::HashSet<std::path::PathBuf> =
                    items.iter().map(|i| i.path.clone()).collect();
                let result = delete_items(&items, &flag);
                let note = summarize(&result);
                crate::append_action_log(
                    "quick-clean",
                    "Quick clean",
                    &note,
                    result.error_count() == 0,
                );

                // Refresh the shared plan so the Junk Cleaner page agrees
                // with the dashboard after the cleanup.
                if let Ok(mut s) = state.lock() {
                    let mut plan = report;
                    for r in &mut plan.results {
                        r.items.retain(|it| !cleaned.contains(&it.path));
                    }
                    s.plan = Some(plan);
                }
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_cleaner_cleaning(false);
                    apply_plan(&w, &state);
                    w.set_cleaner_status(format!("Quick clean finished: {note}").into());
                });
            });
        });
    }

    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_toggle_cleaner_category(move || {
            let Some(w) = weak.upgrade() else { return };
            let i = w.get_cleaner_toggle_category_index();
            let cats = w.get_cleaner_categories();
            let mut updated = Vec::with_capacity(cats.row_count() as usize);
            for (n, c) in cats.iter().enumerate() {
                let mut cc = c.clone();
                if n as i32 == i && cc.available {
                    cc.selected = !cc.selected;
                }
                updated.push(cc);
            }
            w.set_cleaner_toggle_category_index(-1);
            if let Ok(mut s) = state.lock() {
                s.mode = "CUSTOM".to_string();
            }
            w.set_cleaner_cleaning_mode("CUSTOM".into());
            w.set_cleaner_categories(ModelRc::new(VecModel::from(updated)));
            let plan_now = state.lock().ok().and_then(|s| s.plan.clone());
            recompute_selected(&w, plan_now.as_ref());
        });
    }

    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_select_all_cleaner(move || {
            let Some(w) = weak.upgrade() else { return };
            let select = w.get_cleaner_select_all_value();
            let cats = w.get_cleaner_categories();
            let mut updated = Vec::with_capacity(cats.row_count() as usize);
            for c in cats.iter() {
                let mut cc = c.clone();
                if cc.available {
                    cc.selected = select;
                }
                updated.push(cc);
            }
            w.set_cleaner_select_all_value(false);
            if let Ok(mut s) = state.lock() {
                s.mode = "CUSTOM".to_string();
            }
            w.set_cleaner_cleaning_mode("CUSTOM".into());
            w.set_cleaner_categories(ModelRc::new(VecModel::from(updated)));
            let plan_now = state.lock().ok().and_then(|s| s.plan.clone());
            recompute_selected(&w, plan_now.as_ref());
        });
    }

    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_toggle_cleaner_preview(move || {
            let Some(w) = weak.upgrade() else { return };
            let i = w.get_cleaner_toggle_preview_index();
            w.set_cleaner_toggle_preview_index(-1);
            if i < 0 {
                w.set_cleaner_preview_category(-1);
                w.set_cleaner_preview(ModelRc::default());
                return;
            }
            let current = w.get_cleaner_preview_category();
            if current == i {
                w.set_cleaner_preview_category(-1);
                w.set_cleaner_preview(ModelRc::default());
                return;
            }
            let cats = w.get_cleaner_categories();
            let id = cats.row_data(i as usize).map(|c| c.id.clone());
            let files: Vec<CleanFileItem> = id.and_then(|id| {
                state.lock().ok().and_then(|s| {
                    s.plan.as_ref().and_then(|p| {
                        CleanCategoryId::from_id(&id).and_then(|cat| {
                            p.category(cat).map(|cat_result| {
                                cat_result
                                    .items
                                    .iter()
                                    .map(|item| CleanFileItem {
                                        path: item.path.to_string_lossy().to_string().into(),
                                        size_bytes: item.size_bytes as i32,
                                        size: format_bytes(item.size_bytes).into(),
                                    })
                                    .collect()
                            })
                        })
                    })
                })
            }).unwrap_or_default();
            w.set_cleaner_preview(ModelRc::new(VecModel::from(files)));
            w.set_cleaner_preview_category(i);
        });
    }

    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_run_cleaner_clean(move || {
            let Some(w) = weak.upgrade() else { return };
            let cats = w.get_cleaner_categories();
            let selected_ids: Vec<String> = cats
                .iter()
                .filter(|c| c.selected)
                .map(|c| c.id.to_string())
                .collect();
            if selected_ids.is_empty() {
                return;
            }
            let plan = match state.lock() {
                Ok(s) => s.plan.clone(),
                Err(_) => None,
            };
            let items: Vec<CleanItem> = plan
                .into_iter()
                .flat_map(|p| p.results.into_iter())
                .filter(|r| selected_ids.iter().any(|id| id == r.category.id()))
                .flat_map(|r| r.items)
                .collect();

            let started_at = now_unix();
            w.set_cleaner_cleaning(true);
            w.set_cleaner_progress(0.0);
            w.set_cleaner_step("Deleting selected files…".into());

            let weak = weak.clone();
            let state = state.clone();
            let storage_note = w.get_cleaner_storage_note();
            std::thread::spawn(move || {
                let cancel = match state.lock() {
                    Ok(s) => {
                        s.cancel.store(false, Ordering::Relaxed);
                        s.cancel.clone()
                    }
                    Err(_) => Arc::new(AtomicBool::new(false)),
                };
                let result = delete_items(&items, &cancel);

                // Update the plan: remove anything that no longer exists (deleted
                // or already missing), keeping only files still present or that
                // could not be deleted due to an error.
                if let Ok(mut s) = state.lock() {
                    if let Some(plan) = s.plan.as_mut() {
                        for r in &mut plan.results {
                            r.items.retain(|item| {
                                item.path.exists()
                                    || result.errors.iter().any(|e| e.path == item.path)
                            });
                            r.total_bytes = r.items.iter().map(|i| i.size_bytes).sum();
                            r.total_files = r.items.len() as u64;
                        }
                        plan.total_bytes = plan.results.iter().map(|r| r.total_bytes).sum();
                        plan.total_files = plan.results.iter().map(|r| r.total_files).sum();
                    }
                }

                // Log the operation to SQLite.
                let failed_files: Vec<(std::path::PathBuf, bool, Option<String>)> = result
                    .errors
                    .iter()
                    .map(|e| (e.path.clone(), false, Some(e.message.clone())))
                    .collect();
                if let Ok(mut s) = state.lock() {
                    if let Some(storage) = s.storage.as_mut() {
                        let _ = storage.save_cleanup_operation(
                            started_at,
                            0,
                            result.deleted_bytes,
                            result.deleted_files,
                            result.error_count(),
                            &failed_files,
                        );
                    }
                }

                let summary = tuneup_cleaner::delete::summarize(&result);
                let bytes_freed = format_bytes(result.deleted_bytes);

                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_cleaner_cleaning(false);
                    w.set_cleaner_result(CleanResultData {
                        completed: true,
                        bytes_freed: bytes_freed.into(),
                        files_deleted: result.deleted_files as i32,
                        error_count: result.error_count() as i32,
                        summary: summary.into(),
                    });
                    apply_plan(&w, &state);
                    if !storage_note.is_empty() {
                        w.set_cleaner_storage_note(storage_note.into());
                    }
                });
            });
        });
    }

    // ----- Cancel the running scan or cleanup -----
    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_cancel_cleaner(move || {
            let Some(w) = weak.upgrade() else { return };
            if let Ok(s) = state.lock() {
                s.cancel.store(true, Ordering::Relaxed);
            }
            w.set_cleaner_step("Cancelling…".into());
        });
    }

    // ----- Cleaning mode (Basic / Full / Custom) -----
    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_cleaning_mode_changed(move || {
            let Some(w) = weak.upgrade() else { return };
            let mode = w.get_cleaner_cleaning_mode().to_string();
            let has_plan = match state.lock() {
                Ok(mut s) => {
                    s.mode = mode;
                    s.plan.is_some()
                }
                Err(_) => true,
            };
            apply_plan(&w, &state);
            // Nothing scanned yet: the mode has no categories to select, so
            // run the scan the user would otherwise have to trigger first.
            if !has_plan && !w.get_cleaner_cleaning() {
                start_scan(&w, &state);
            }
        });
    }

    // ----- Sort categories -----
    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_sort_cleaner(move || {
            let Some(w) = weak.upgrade() else { return };
            let sort_id = w.get_cleaner_sort_id().to_string();
            if let Ok(mut s) = state.lock() {
                s.sort_mode = sort_id;
            }
            apply_plan(&w, &state);
        });
    }

    // ----- Broken shortcuts: scan -----
    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_scan_shortcuts(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_cleaner_shortcuts_scanning() || w.get_cleaner_cleaning() {
                return;
            }
            w.set_cleaner_status("".into());
            w.set_cleaner_storage_note("".into());
            w.set_cleaner_shortcuts_searched(false);
            w.set_cleaner_shortcuts_scanning(true);

            let weak = weak.clone();
            let state = state.clone();
            std::thread::spawn(move || {
                let result = tuneup_platform::shortcuts::scan_broken_shortcuts();
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_cleaner_shortcuts_scanning(false);
                    match result {
                        Ok(list) => {
                            let status = if list.is_empty() {
                                "Done — no broken shortcuts found.".to_string()
                            } else {
                                format!("Done — found {} broken shortcut(s).", list.len())
                            };
                            if let Ok(mut s) = state.lock() {
                                s.shortcuts = list;
                                s.selected_shortcuts.clear();
                            }
                            refresh_shortcut_rows(&w, &state);
                            w.set_cleaner_shortcuts_searched(true);
                            w.set_cleaner_status(status.into());
                        }
                        Err(e) => {
                            w.set_cleaner_storage_note(e.into());
                        }
                    }
                });
            });
        });
    }

    // ----- Broken shortcuts: toggle one -----
    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_toggle_shortcut(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_cleaner_shortcut_toggle_id().to_string();
            w.set_cleaner_shortcut_toggle_id("".into());
            if id.is_empty() {
                return;
            }
            {
                let mut s = state.lock().unwrap();
                if s.selected_shortcuts.contains(&id) {
                    s.selected_shortcuts.remove(&id);
                } else {
                    s.selected_shortcuts.insert(id);
                }
            }
            refresh_shortcut_rows(&w, &state);
        });
    }

    // ----- Broken shortcuts: delete selected .lnk/.desktop files -----
    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_clean_shortcuts(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_cleaner_shortcuts_scanning() || w.get_cleaner_cleaning() {
                return;
            }
            let targets: Vec<std::path::PathBuf> = {
                let s = state.lock().unwrap();
                s.shortcuts
                    .iter()
                    .filter(|sc| {
                        s.selected_shortcuts
                            .contains(&sc.shortcut_path.to_string_lossy().to_string())
                    })
                    .map(|sc| sc.shortcut_path.clone())
                    .collect()
            };
            if targets.is_empty() {
                w.set_cleaner_storage_note("Tick at least one broken shortcut first.".into());
                return;
            }
            w.set_cleaner_status("".into());
            w.set_cleaner_storage_note("".into());
            w.set_cleaner_cleaning(true);

            let weak = weak.clone();
            let state = state.clone();
            std::thread::spawn(move || {
                let result = delete_paths(&targets);
                let note = tuneup_cleaner::delete::summarize(&result);
                crate::append_action_log(
                    "shortcut-clean",
                    "Broken shortcuts cleaned",
                    &note,
                    result.error_count() == 0,
                );
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_cleaner_cleaning(false);
                    let failed: std::collections::HashSet<String> = result
                        .errors
                        .iter()
                        .map(|e| e.path.to_string_lossy().to_string())
                        .collect();
                    {
                        let mut s = state.lock().unwrap();
                        s.shortcuts
                            .retain(|sc| failed.contains(&sc.shortcut_path.to_string_lossy().to_string()));
                        s.selected_shortcuts.retain(|id| failed.contains(id));
                    }
                    refresh_shortcut_rows(&w, &state);
                    w.set_cleaner_status(note.into());
                    if result.error_count() > 0 {
                        w.set_cleaner_storage_note(
                            "Some shortcuts could not be deleted (access denied?). They remain listed and selected."
                                .into(),
                        );
                    }
                });
            });
        });
    }

    // ----- Broken shortcuts: select all / clear -----
    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_select_all_shortcuts(move || {
            let Some(w) = weak.upgrade() else { return };
            let all = w.get_cleaner_shortcuts_select_all_value();
            {
                let mut s = state.lock().unwrap();
                if all {
                    let ids: Vec<String> = s
                        .shortcuts
                        .iter()
                        .map(|sc| sc.shortcut_path.to_string_lossy().to_string())
                        .collect();
                    for id in ids {
                        s.selected_shortcuts.insert(id);
                    }
                } else {
                    s.selected_shortcuts.clear();
                }
            }
            refresh_shortcut_rows(&w, &state);
        });
    }

    // ----- Sub-tab switch (disk / browser filter) -----
    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_cleaner_subtab_changed(move || {
            let Some(w) = weak.upgrade() else { return };
            let subtab = w.get_cleaner_subtab().to_string();
            if let Ok(mut s) = state.lock() {
                s.subtab = subtab;
            }
            w.set_cleaner_preview_category(-1);
            w.set_cleaner_preview(ModelRc::default());
            apply_plan(&w, &state);
        });
    }

    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use tuneup_cleaner::{CleanCategoryId, CleanCategoryResult, CleanPlan, CleanResult};

    fn sample_plan() -> CleanPlan {
        let results = CleanCategoryId::ALL
            .iter()
            .map(|c| CleanCategoryResult {
                category: *c,
                items: vec![],
                total_bytes: 1,
                total_files: 1,
                error: None,
            })
            .collect();
        CleanPlan {
            results,
            total_bytes: 5,
            total_files: 5,
        }
    }

    fn selected(items: &[CleanCategoryItem], id: &str) -> bool {
        items
            .iter()
            .find(|i| i.id.as_str() == id)
            .map(|i| i.selected)
            .unwrap_or(false)
    }

    #[test]
    fn cleaning_modes_select_expected_categories() {
        let plan = sample_plan();
        let none = std::collections::HashSet::new();

        let basic = build_items(&plan, "BASIC", "size", &none, "disk");
        assert!(selected(&basic, "temp-files"));
        assert!(selected(&basic, "app-caches"));
        assert!(selected(&basic, "thumbnail-caches"));
        // Basic deliberately leaves the Recycle Bin alone.
        assert!(!selected(&basic, "recycle-bin"));

        let full = build_items(&plan, "FULL", "size", &none, "disk");
        assert!(selected(&full, "recycle-bin"));
        assert!(selected(&full, "temp-files"));

        let preserved: std::collections::HashSet<String> =
            ["recycle-bin".to_string()].into();
        let custom = build_items(&plan, "CUSTOM", "size", &preserved, "disk");
        assert!(selected(&custom, "recycle-bin"));
        assert!(!selected(&custom, "temp-files"));
    }

    #[test]
    fn summarize_reports_deleted_bytes() {
        let result = CleanResult {
            deleted_bytes: 1024 * 1024,
            deleted_files: 3,
            ..Default::default()
        };
        let s = tuneup_cleaner::delete::summarize(&result);
        assert!(s.contains("1.0 MB"));
        assert!(s.contains("3 files"));
    }
}
