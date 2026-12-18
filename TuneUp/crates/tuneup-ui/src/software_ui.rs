//! Software tab wiring: discovers installed software via the platform
//! layer, filters it by the search text, can run an app's own uninstaller
//! (Windows), and checks/installs winget program updates (Windows).

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_core::{ProgramUpgrade, SoftwareEntry};
use tuneup_platform::format_bytes;
use tuneup_platform::software;

use crate::{MainWindow, ProgramUpgradeRow, SoftwareRow};

fn any_busy(w: &MainWindow) -> bool {
    w.get_software_refreshing()
        || w.get_software_checking_updates()
        || w.get_software_updating()
        || w.get_software_uninstalling()
}

fn to_upgrade_row(u: &ProgramUpgrade, selected: &HashSet<String>) -> ProgramUpgradeRow {
    ProgramUpgradeRow {
        id: u.id.clone().into(),
        name: u.name.clone().into(),
        current: u.current_version.clone().into(),
        available: u.available_version.clone().into(),
        source: u.source.clone().into(),
        selected: selected.contains(&u.id),
    }
}

/// Replace the winget update list, drop selections for programs that are no
/// longer offered, and push the rows plus selection counters to the window.
fn apply_upgrade_list(
    w: &MainWindow,
    upgrades: &Arc<Mutex<Vec<ProgramUpgrade>>>,
    selected: &Arc<Mutex<HashSet<String>>>,
    list: Vec<ProgramUpgrade>,
) {
    let ids: HashSet<String> = list.iter().map(|u| u.id.clone()).collect();
    let selected_now = {
        let mut sel = selected.lock().unwrap();
        sel.retain(|id| ids.contains(id));
        sel.clone()
    };
    let rows: Vec<ProgramUpgradeRow> = list
        .iter()
        .map(|u| to_upgrade_row(u, &selected_now))
        .collect();
    w.set_software_updates(ModelRc::new(VecModel::from(rows)));
    w.set_software_selected_updates_count(selected_now.len() as i32);
    w.set_software_select_all_updates(!list.is_empty() && selected_now.len() == list.len());
    w.set_software_searched_updates(true);
    *upgrades.lock().unwrap() = list;
}

fn apply_upgrade_outcome(
    w: &MainWindow,
    upgrades: &Arc<Mutex<Vec<ProgramUpgrade>>>,
    selected: &Arc<Mutex<HashSet<String>>>,
    result: Result<String, String>,
    refreshed: Option<Result<Vec<ProgramUpgrade>, String>>,
) {
    w.set_software_updating(false);
    match refreshed {
        Some(Ok(list)) => {
            let remaining = list.len();
            apply_upgrade_list(w, upgrades, selected, list);
            let base = match result {
                Ok(msg) => msg,
                Err(e) => {
                    w.set_software_storage_note(e.into());
                    String::new()
                }
            };
            let status = if remaining == 1 {
                format!("{base} 1 program update still available.")
            } else {
                format!("{base} {remaining} program updates still available.")
            };
            w.set_software_status(status.trim().into());
        }
        Some(Err(e)) => {
            match result {
                Ok(msg) => w.set_software_status(msg.into()),
                Err(err) => w.set_software_storage_note(err.into()),
            }
            w.set_software_storage_note(format!("Could not refresh available updates: {e}").into());
        }
        None => {
            if let Err(e) = result {
                w.set_software_storage_note(e.into());
            }
        }
    }
}

fn to_row(e: &SoftwareEntry) -> SoftwareRow {
    SoftwareRow {
        id: e.id.clone().into(),
        name: e.name.clone().into(),
        publisher: e.publisher.clone().into(),
        version: e.version.clone().into(),
        // Prefer the install path; fall back to the registration source.
        location: if e.install_location.is_empty() {
            e.source.clone().into()
        } else {
            e.install_location.clone().into()
        },
        size: e
            .size_bytes
            .map(|b| format_bytes(b).into())
            .unwrap_or_else(|| "Not reported".into()),
        uninstallable: !e.uninstall_command.is_empty(),
        initial: e
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_else(|| "?".to_string())
            .into(),
        installed: if e.install_date.is_empty() {
            "Not reported".to_string()
        } else {
            e.install_date.clone()
        }
        .into(),
    }
}

fn sort_entries(entries: &mut [SoftwareEntry], mode: &str) {
    match mode {
        "size" => entries.sort_by(|a, b| match (a.size_bytes, b.size_bytes) {
            (Some(x), Some(y)) => y.cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }),
        "installed" => entries.sort_by(|a, b| {
            match (a.install_date.is_empty(), b.install_date.is_empty()) {
                (false, true) => std::cmp::Ordering::Less,
                (true, false) => std::cmp::Ordering::Greater,
                _ => b.install_date.cmp(&a.install_date),
            }
        }),
        _ => entries.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.version.cmp(&b.version))
        }),
    }
}

fn matches_query(e: &SoftwareEntry, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    e.name.to_lowercase().contains(query_lower)
        || e.publisher.to_lowercase().contains(query_lower)
        || e.version.to_lowercase().contains(query_lower)
        || e.install_location.to_lowercase().contains(query_lower)
        || e.source.to_lowercase().contains(query_lower)
}

/// Wires the Software screen. Call once from `create_main_window`.
pub fn init_software(window: &MainWindow) {
    let discovered: Arc<Mutex<Vec<SoftwareEntry>>> = Arc::new(Mutex::new(Vec::new()));
    let upgrades: Arc<Mutex<Vec<ProgramUpgrade>>> = Arc::new(Mutex::new(Vec::new()));
    let selected_upgrades: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    let sort_mode: Arc<Mutex<String>> = Arc::new(Mutex::new("name".to_string()));

    // Restore the Auto-Update preference (persisted in the settings table;
    // the scheduled maintenance run reads it too).
    if let Some(dir) = tuneup_platform::data_dir() {
        if let Ok(storage) = tuneup_storage::Storage::open(&dir.join("tuneup.sqlite3")) {
            if let Ok(Some(v)) = storage.setting("software_auto_update") {
                window.set_software_auto_update(v == "1");
            }
        }
    }

    {
        let weak = window.as_weak();
        let discovered = discovered.clone();
        let sort_mode = sort_mode.clone();
        window.on_refresh_software(move || {
            let Some(w) = weak.upgrade() else { return };
            if any_busy(&w) {
                return;
            }
            w.set_software_status("".into());
            w.set_software_refreshing(true);
            let started = Instant::now();

            let weak = weak.clone();
            let discovered = discovered.clone();
            let sort_mode = sort_mode.clone();
            std::thread::spawn(move || {
                let mut entries = software::discover_installed_software();
                sort_entries(&mut entries, &sort_mode.lock().unwrap().clone());
                let count = entries.len();
                *discovered.lock().unwrap() = entries.clone();
                let rows: Vec<SoftwareRow> = entries.iter().map(to_row).collect();
                let preview_rows: Vec<SoftwareRow> = entries
                    .iter()
                    .filter(|e| !e.uninstall_command.is_empty())
                    .map(to_row)
                    .collect();

                // Keep "Refreshing…" visible briefly; discovery on some
                // systems finishes before a frame can paint.
                let elapsed = started.elapsed();
                let min_visible = Duration::from_millis(900);
                if elapsed < min_visible {
                    std::thread::sleep(min_visible - elapsed);
                }

                let status_text = if count == 1 {
                    format!("Done — {count} installed application found.")
                } else {
                    format!("Done — {count} installed applications found.")
                };
                let scanned_at = crate::maintenance_ui::format_datetime(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs() as i64),
                );
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_software_refreshing(false);
                    w.set_software_last_scan(scanned_at.into());
                    w.set_software_status(status_text.into());
                    w.set_software_entries(ModelRc::new(VecModel::from(rows)));
                    w.set_software_preview(ModelRc::new(VecModel::from(preview_rows)));
                });
            });
        });
    }

    {
        let weak = window.as_weak();
        let discovered = discovered.clone();
        window.on_search_software(move || {
            let Some(w) = weak.upgrade() else { return };
            let query = w.get_software_search_query().to_lowercase();
            let rows: Vec<SoftwareRow> = discovered
                .lock()
                .unwrap()
                .iter()
                .filter(|e| matches_query(e, &query))
                .map(to_row)
                .collect();
            w.set_software_entries(ModelRc::new(VecModel::from(rows)));
        });
    }

    // ----- Check for program updates online (winget) -----
    {
        let weak = window.as_weak();
        let upgrades = upgrades.clone();
        let selected_upgrades = selected_upgrades.clone();
        window.on_check_software_updates(move || {
            let Some(w) = weak.upgrade() else { return };
            if any_busy(&w) {
                return;
            }
            w.set_software_status("".into());
            w.set_software_storage_note("".into());
            w.set_software_searched_updates(false);
            w.set_software_checking_updates(true);

            let weak = weak.clone();
            let upgrades = upgrades.clone();
            let selected_upgrades = selected_upgrades.clone();
            std::thread::spawn(move || {
                let result = software::list_program_upgrades();
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_software_checking_updates(false);
                    match result {
                        Ok(list) => {
                            let status = if list.len() == 1 {
                                "Done — winget offers 1 program update.".to_string()
                            } else {
                                format!("Done — winget offers {} program updates.", list.len())
                            };
                            apply_upgrade_list(&w, &upgrades, &selected_upgrades, list);
                            w.set_software_status(status.into());
                        }
                        Err(e) => {
                            w.set_software_storage_note(e.into());
                        }
                    }
                });
            });
        });
    }

    // ----- Update one program -----
    {
        let weak = window.as_weak();
        let upgrades = upgrades.clone();
        let selected_upgrades = selected_upgrades.clone();
        window.on_update_software(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_software_update_id().to_string();
            w.set_software_update_id("".into());
            if id.is_empty() || any_busy(&w) {
                return;
            }
            w.set_software_status("".into());
            w.set_software_storage_note("".into());
            w.set_software_updating(true);

            let weak = weak.clone();
            let upgrades = upgrades.clone();
            let selected_upgrades = selected_upgrades.clone();
            std::thread::spawn(move || {
                let result = software::upgrade_program(&id);
                crate::append_action_log(
                    "software-update",
                    &format!("Program update: {id}"),
                    result.as_deref().unwrap_or("failed"),
                    result.is_ok(),
                );
                let refreshed = match &result {
                    Ok(_) => Some(software::list_program_upgrades()),
                    Err(_) => None,
                };
                let _ = weak.upgrade_in_event_loop(move |w| {
                    apply_upgrade_outcome(&w, &upgrades, &selected_upgrades, result, refreshed);
                });
            });
        });
    }

    // ----- Update all programs -----
    {
        let weak = window.as_weak();
        let upgrades = upgrades.clone();
        let selected_upgrades = selected_upgrades.clone();
        window.on_update_all_software(move || {
            let Some(w) = weak.upgrade() else { return };
            if any_busy(&w) {
                return;
            }
            if upgrades.lock().unwrap().is_empty() {
                w.set_software_storage_note(
                    "No program updates are available. Click Check for updates first.".into(),
                );
                return;
            }
            w.set_software_status("".into());
            w.set_software_storage_note("".into());
            w.set_software_updating(true);

            let weak = weak.clone();
            let upgrades = upgrades.clone();
            let selected_upgrades = selected_upgrades.clone();
            std::thread::spawn(move || {
                let result = software::upgrade_all_programs();
                crate::append_action_log(
                    "software-update",
                    "Update all programs (winget)",
                    result.as_deref().unwrap_or("failed"),
                    result.is_ok(),
                );
                let refreshed = match &result {
                    Ok(_) => Some(software::list_program_upgrades()),
                    Err(_) => None,
                };
                let _ = weak.upgrade_in_event_loop(move |w| {
                    apply_upgrade_outcome(&w, &upgrades, &selected_upgrades, result, refreshed);
                });
            });
        });
    }

    // ----- Tick one program update -----
    {
        let weak = window.as_weak();
        let upgrades = upgrades.clone();
        let selected_upgrades = selected_upgrades.clone();
        window.on_toggle_software_update(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_software_update_toggle_id().to_string();
            w.set_software_update_toggle_id("".into());
            if id.is_empty() {
                return;
            }
            {
                let mut sel = selected_upgrades.lock().unwrap();
                if !sel.remove(&id) {
                    sel.insert(id);
                }
            }
            let list = upgrades.lock().unwrap().clone();
            apply_upgrade_list(&w, &upgrades, &selected_upgrades, list);
        });
    }

    // ----- Select all / clear program updates -----
    {
        let weak = window.as_weak();
        let upgrades = upgrades.clone();
        let selected_upgrades = selected_upgrades.clone();
        window.on_select_all_software_updates(move || {
            let Some(w) = weak.upgrade() else { return };
            let all = w.get_software_select_all_updates();
            let list = upgrades.lock().unwrap().clone();
            {
                let mut sel = selected_upgrades.lock().unwrap();
                sel.clear();
                if all {
                    sel.extend(list.iter().map(|u| u.id.clone()));
                }
            }
            apply_upgrade_list(&w, &upgrades, &selected_upgrades, list);
        });
    }

    // ----- Update only the ticked programs -----
    {
        let weak = window.as_weak();
        let upgrades = upgrades.clone();
        let selected_upgrades = selected_upgrades.clone();
        window.on_update_selected_software(move || {
            let Some(w) = weak.upgrade() else { return };
            if any_busy(&w) {
                return;
            }
            let ids: Vec<String> = {
                let sel = selected_upgrades.lock().unwrap();
                upgrades
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|u| sel.contains(&u.id))
                    .map(|u| u.id.clone())
                    .collect()
            };
            if ids.is_empty() {
                w.set_software_storage_note("Tick at least one program update first.".into());
                return;
            }
            w.set_software_status("".into());
            w.set_software_storage_note("".into());
            w.set_software_updating(true);

            let weak = weak.clone();
            let upgrades = upgrades.clone();
            let selected_upgrades = selected_upgrades.clone();
            std::thread::spawn(move || {
                let mut done = 0usize;
                let mut failures: Vec<String> = Vec::new();
                for id in &ids {
                    let result = software::upgrade_program(id);
                    crate::append_action_log(
                        "software-update",
                        &format!("Program update: {id}"),
                        result.as_deref().unwrap_or("failed"),
                        result.is_ok(),
                    );
                    match result {
                        Ok(_) => done += 1,
                        Err(e) => failures.push(format!("{id}: {e}")),
                    }
                }
                let result = if failures.is_empty() {
                    Ok(format!("Updated {done} selected program(s)."))
                } else if done == 0 {
                    Err(format!(
                        "No selected program could be updated. {}",
                        failures.join(" ")
                    ))
                } else {
                    Ok(format!(
                        "Updated {done} selected program(s); {} failed: {}",
                        failures.len(),
                        failures.join(" ")
                    ))
                };
                let refreshed = if done > 0 {
                    Some(software::list_program_upgrades())
                } else {
                    None
                };
                let _ = weak.upgrade_in_event_loop(move |w| {
                    apply_upgrade_outcome(&w, &upgrades, &selected_upgrades, result, refreshed);
                });
            });
        });
    }

    // ----- Uninstall one program -----
    {
        let weak = window.as_weak();
        let discovered = discovered.clone();
        let sort_mode = sort_mode.clone();
        window.on_uninstall_software(move || {
            let Some(w) = weak.upgrade() else { return };
            let entry_id = w.get_software_uninstall_id().to_string();
            w.set_software_uninstall_id("".into());
            if entry_id.is_empty() || any_busy(&w) {
                return;
            }
            let Some(entry) = discovered
                .lock()
                .unwrap()
                .iter()
                .find(|e| e.id == entry_id)
                .cloned()
            else {
                w.set_software_storage_note(
                    "That program is no longer in the list. Refresh and try again.".into(),
                );
                return;
            };
            if entry.uninstall_command.is_empty() {
                w.set_software_storage_note(format!(
                    "No uninstaller was reported for {}. Remove it from your system software settings.",
                    entry.name
                ).into());
                return;
            }
            w.set_software_status("".into());
            w.set_software_storage_note("".into());
            w.set_software_uninstalling(true);

            let weak = weak.clone();
            let discovered = discovered.clone();
            let sort_mode_for_thread = sort_mode.clone();
            std::thread::spawn(move || {
                let result = software::uninstall_software(&entry.uninstall_command);
                let (detail_text, success) = match &result {
                    Ok(msg) => (msg.clone(), true),
                    Err(e) => (e.clone(), false),
                };
                crate::append_action_log(
                    "software-uninstall",
                    &format!("Uninstall {}", entry.name),
                    &detail_text,
                    success,
                );
                let refreshed = match &result {
                    Ok(_) => Some(software::discover_installed_software()),
                    Err(_) => None,
                };
                let sort_mode = sort_mode_for_thread.clone();
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_software_uninstalling(false);
                    match refreshed {
                        Some(mut list) => {
                            sort_entries(&mut list, &sort_mode.lock().unwrap().clone());
                            let count = list.len();
                            let query = w.get_software_search_query().to_lowercase();
                            let rows: Vec<SoftwareRow> = list
                                .iter()
                                .filter(|e| matches_query(e, &query))
                                .map(to_row)
                                .collect();
                            let preview_rows: Vec<SoftwareRow> = list
                                .iter()
                                .filter(|e| !e.uninstall_command.is_empty())
                                .map(to_row)
                                .collect();
                            *discovered.lock().unwrap() = list;
                            w.set_software_entries(ModelRc::new(VecModel::from(rows)));
                            w.set_software_preview(ModelRc::new(VecModel::from(preview_rows)));
                            w.set_software_status(
                                format!("{detail_text} {count} installed applications remain.").into(),
                            );
                        }
                        None => {
                            if let Err(e) = result {
                                w.set_software_storage_note(e.into());
                            }
                        }
                    }
                });
            });
        });
    }

    // ----- Sort installed list -----
    {
        let weak = window.as_weak();
        let discovered = discovered.clone();
        let sort_mode = sort_mode.clone();
        window.on_sort_software(move || {
            let Some(w) = weak.upgrade() else { return };
            let mode = w.get_software_sort_id().to_string();
            if mode.is_empty() {
                return;
            }
            *sort_mode.lock().unwrap() = mode.clone();
            let mut list = discovered.lock().unwrap().clone();
            sort_entries(&mut list, &mode);
            *discovered.lock().unwrap() = list.clone();
            let query = w.get_software_search_query().to_lowercase();
            let rows: Vec<SoftwareRow> = list
                .iter()
                .filter(|e| matches_query(e, &query))
                .map(to_row)
                .collect();
            w.set_software_entries(ModelRc::new(VecModel::from(rows)));
        });
    }

    // "Notify me" update mode: populate the updater list at launch without
    // installing anything.
    let notify_updates = tuneup_platform::data_dir()
        .and_then(|dir| tuneup_storage::Storage::open(&dir.join("tuneup.sqlite3")).ok())
        .and_then(|s| s.setting("software_update_mode").ok().flatten())
        .map(|value| value == "NOTIFY")
        .unwrap_or(false);
    if notify_updates {
        window.invoke_check_software_updates();
    }

    // ----- Auto-Update toggle (persisted; scheduled run reads it) -----
    {
        let weak = window.as_weak();
        window.on_toggle_software_auto_update(move || {
            let Some(w) = weak.upgrade() else { return };
            let enabled = w.get_software_auto_update();
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result: Result<(), String> = (|| {
                    let dir = tuneup_platform::data_dir()
                        .ok_or_else(|| "No data directory available.".to_string())?;
                    let storage = tuneup_storage::Storage::open(&dir.join("tuneup.sqlite3"))
                        .map_err(|e| format!("Could not open the database: {e}"))?;
                    storage
                        .set_setting("software_auto_update", if enabled { "1" } else { "0" })
                        .map_err(|e| format!("Could not save the setting: {e}"))?;
                    if enabled && !tuneup_platform::schedule::scheduled_enabled() {
                        tuneup_platform::schedule::set_weekly_schedule("MON")?;
                        storage.set_setting("maintenance_day", "MON").ok();
                        storage.set_setting("maintenance_frequency", "WEEKLY").ok();
                        storage
                            .set_setting("maintenance_time", tuneup_platform::schedule::SCHEDULE_TIME)
                            .ok();
                    }
                    Ok(())
                })();
                let _ = weak.upgrade_in_event_loop(move |w| {
                    match result {
                        Ok(()) => {
                            w.set_software_status(
                                if enabled {
                                    "Done — Auto-Update on: winget programs upgrade during the weekly scheduled maintenance run."
                                } else {
                                    "Done — Auto-Update off. Scheduled maintenance will no longer update programs."
                                }
                                .into(),
                            );
                        }
                        Err(e) => {
                            w.set_software_auto_update(!enabled);
                            w.set_software_storage_note(e.into());
                        }
                    }
                });
            });
        });
    }
}
