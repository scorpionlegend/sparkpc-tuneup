//! Registry tab wiring: scans for objectively broken registry
//! references, backs up affected keys, removes only selected issues.

use std::collections::{HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_core::RegistryIssue;
use tuneup_platform::registry;

use crate::{MainWindow, RegistryRow};

fn to_row(issue: &RegistryIssue, selected: &HashSet<String>) -> RegistryRow {
    RegistryRow {
        id: issue.id.clone().into(),
        title: issue.title.clone().into(),
        category: issue.category.clone().into(),
        detail: issue.detail.clone().into(),
        selected: selected.contains(&issue.id),
    }
}

fn refresh_rows(
    w: &MainWindow,
    issues: &[RegistryIssue],
    selected: &HashSet<String>,
) {
    let rows: Vec<RegistryRow> = issues.iter().map(|i| to_row(i, selected)).collect();
    w.set_registry_entries(ModelRc::new(VecModel::from(rows)));
    w.set_registry_issues_count(issues.len() as i32);
    let mut categories: Vec<&str> = issues.iter().map(|i| i.category.as_str()).collect();
    categories.sort();
    categories.dedup();
    w.set_registry_categories_count(categories.len() as i32);
    let selected_count = issues.iter().filter(|i| selected.contains(&i.id)).count();
    w.set_registry_selected_count(selected_count as i32);
    w.set_registry_select_all_value(
        !issues.is_empty() && selected_count == issues.len(),
    );
}

fn wait_min_visible(started: Instant, min: Duration) {
    let elapsed = started.elapsed();
    if elapsed < min {
        std::thread::sleep(min - elapsed);
    }
}

/// Wires the Registry screen. Call once from `create_main_window`.
pub fn init_registry(window: &MainWindow) {
    let issues: Arc<Mutex<Vec<RegistryIssue>>> = Arc::new(Mutex::new(Vec::new()));
    let selected: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));

    // ----- Scan -----
    {
        let weak = window.as_weak();
        let issues = issues.clone();
        let selected = selected.clone();
        window.on_scan_registry(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_registry_scanning() || w.get_registry_cleaning() {
                return;
            }
            w.set_registry_status("".into());
            w.set_registry_storage_note("".into());
            w.set_registry_searched(false);
            w.set_registry_scanning(true);
            let started = Instant::now();

            let weak = weak.clone();
            let issues = issues.clone();
            let selected = selected.clone();
            std::thread::spawn(move || {
                let result = registry::scan_registry_issues();
                wait_min_visible(started, Duration::from_millis(900));
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_registry_scanning(false);
                    match result {
                        Ok(list) => {
                            selected.lock().unwrap().clear();
                            let status = if list.is_empty() {
                                "Done — no broken registry references or traces found.".to_string()
                            } else {
                                format!(
                                    "Done — found {} issue(s). Review each one before cleaning.",
                                    list.len()
                                )
                            };
                            refresh_rows(&w, &list, &selected.lock().unwrap().clone());
                            *issues.lock().unwrap() = list;
                            w.set_registry_searched(true);
                            w.set_registry_status(status.into());
                        }
                        Err(e) => {
                            w.set_registry_storage_note(e.into());
                        }
                    }
                });
            });
        });
    }

    // ----- Toggle one issue -----
    {
        let weak = window.as_weak();
        let issues = issues.clone();
        let selected = selected.clone();
        window.on_toggle_registry_issue(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_registry_toggle_id().to_string();
            w.set_registry_toggle_id("".into());
            if id.is_empty() {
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
            let issues_now = issues.lock().unwrap().clone();
            let selected_now = selected.lock().unwrap().clone();
            refresh_rows(&w, &issues_now, &selected_now);
        });
    }

    // ----- Select all / clear -----
    {
        let weak = window.as_weak();
        let issues = issues.clone();
        let selected = selected.clone();
        window.on_select_all_registry(move || {
            let Some(w) = weak.upgrade() else { return };
            let all = w.get_registry_select_all_value();
            let issues_now = issues.lock().unwrap().clone();
            {
                let mut sel = selected.lock().unwrap();
                if all {
                    for i in &issues_now {
                        sel.insert(i.id.clone());
                    }
                } else {
                    sel.clear();
                }
            }
            let selected_now = selected.lock().unwrap().clone();
            refresh_rows(&w, &issues_now, &selected_now);
        });
    }

    // ----- Clean selected (backup first, inside the platform layer) -----
    {
        let weak = window.as_weak();
        let issues = issues.clone();
        let selected = selected.clone();
        window.on_clean_registry(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_registry_scanning() || w.get_registry_cleaning() {
                return;
            }
            let selected_now = selected.lock().unwrap().clone();
            let targets: Vec<RegistryIssue> = issues
                .lock()
                .unwrap()
                .iter()
                .filter(|i| selected_now.contains(&i.id))
                .cloned()
                .collect();
            if targets.is_empty() {
                w.set_registry_storage_note("Tick at least one issue first.".into());
                return;
            }
            let backup_dir = registry::default_backup_dir()
                .unwrap_or_else(|| std::env::temp_dir().join("tuneup-backups"));
            w.set_registry_status("".into());
            w.set_registry_storage_note("".into());
            w.set_registry_cleaning(true);
            let started = Instant::now();

            let weak = weak.clone();
            let issues = issues.clone();
            let selected = selected.clone();
            std::thread::spawn(move || {
                let result = registry::clean_registry_issues(&targets, &backup_dir);
                let backup_summary = if result.backup_files.is_empty() {
                    "no backup files".to_string()
                } else {
                    format!("{} backup file(s) in {}", result.backup_files.len(), backup_dir.display())
                };
                crate::append_action_log(
                    "registry-clean",
                    "Registry clean",
                    &format!(
                        "Removed {} issue(s), {} failed. Backups: {backup_summary}.",
                        result.cleaned, result.failed
                    ),
                    result.failed == 0,
                );
                wait_min_visible(started, Duration::from_millis(900));
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_registry_cleaning(false);
                    let failed_ids: HashSet<String> =
                        result.failed_ids.iter().cloned().collect();
                    let retained: Vec<RegistryIssue> = issues
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|i| failed_ids.contains(&i.id))
                        .cloned()
                        .collect();
                    {
                        let mut sel = selected.lock().unwrap();
                        sel.retain(|id| failed_ids.contains(id));
                    }
                    let selected_now = selected.lock().unwrap().clone();
                    *issues.lock().unwrap() = retained.clone();
                    refresh_rows(&w, &retained, &selected_now);
                    w.set_registry_status(
                        format!(
                            "Done — removed {} issue(s). Backup: {backup_summary}.",
                            result.cleaned
                        )
                        .into(),
                    );
                    if !result.errors.is_empty() {
                        let mut note = result.errors.join("\n");
                        if result.errors.len() > 5 {
                            note = format!(
                                "{}\n(and {} more errors)",
                                result.errors[..5].join("\n"),
                                result.errors.len() - 5
                            );
                        }
                        w.set_registry_storage_note(note.into());
                    }
                });
            });
        });
    }
}
