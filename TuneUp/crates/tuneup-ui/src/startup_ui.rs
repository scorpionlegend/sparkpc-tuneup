//! Startup Manager wiring: discovers startup entries and toggles them via
//! platform-specific code.

use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_core::StartupEntry as CoreStartupEntry;
use tuneup_platform::startup;

use crate::{StartupEntryRow, StartupToggleResult, MainWindow};

fn to_startup_row(e: &CoreStartupEntry) -> StartupEntryRow {
    StartupEntryRow {
        id: e.id.clone().into(),
        name: e.name.clone().into(),
        command: e.command.clone().into(),
        location: e.location.title().into(),
        enabled: e.enabled,
        impact: e.impact as i32,
    }
}

/// How long the busy indicator stays up at minimum. Discovery is just a
/// registry/folder read and finishes in milliseconds; without this floor
/// the flag flips back before the UI ever paints a frame showing it.
fn wait_min_visible(started: Instant, min: Duration) {
    let elapsed = started.elapsed();
    if elapsed < min {
        std::thread::sleep(min - elapsed);
    }
}

/// Wires the Startup Manager screen. Call once from `create_main_window`.
pub fn init_startup(window: &MainWindow) {
    {
        let weak = window.as_weak();
        window.on_refresh_startup(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_startup_refreshing() || w.get_startup_toggling() {
                return;
            }
            // Set the flag before spawning so the screen can show
            // "Refreshing…" while the scan runs on a worker thread.
            // Clear any previous "Done" status so it can't be mistaken
            // for this refresh's result.
            w.set_startup_refresh_status("".into());
            w.set_startup_refreshing(true);
            let started = Instant::now();
            let weak = weak.clone();
            std::thread::spawn(move || {
                let entries: Vec<StartupEntryRow> = startup::discover_startup_entries()
                    .iter()
                    .map(to_startup_row)
                    .collect();
                wait_min_visible(started, Duration::from_millis(1500));
                let count = entries.len();
                let status_text = if count == 1 {
                    format!("Done — {count} startup entry found.")
                } else {
                    format!("Done — {count} startup entries found.")
                };
                let disabled_count =
                    entries.iter().filter(|e| !e.enabled).count() as i32;
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_startup_refreshing(false);
                    w.set_startup_refresh_status(status_text.into());
                    w.set_startup_disabled_count(disabled_count);
                    w.set_startup_entries(ModelRc::new(VecModel::from(entries)));
                });
            });
        });
    }

    {
        let weak = window.as_weak();
        window.on_toggle_startup_entry(move || {
            let Some(w) = weak.upgrade() else { return };
            let entry_id = w.get_startup_toggle_entry_id();
            if entry_id.is_empty() {
                return;
            }
            w.set_startup_toggle_entry_id("".into());
            w.set_startup_toggling(true);

            let started = Instant::now();
            let id: String = entry_id.to_string();
            let weak = weak.clone();
            std::thread::spawn(move || {
                let entries = startup::discover_startup_entries();
                let entry = entries.iter().find(|e| e.id == id);
                let target_enabled = entry.map_or(true, |e| !e.enabled);

                let changes = startup::set_startup_enabled(&id, target_enabled);

                let result = changes.into_iter().next().map_or_else(
                    || StartupToggleResult {
                        success: false,
                        error: "No result returned.".into(),
                    },
                    |c| StartupToggleResult {
                        success: c.success,
                        error: c.error.unwrap_or_default().into(),
                    },
                );

                let entry_name = entry.map_or_else(|| id.clone(), |e| e.name.clone());
                let detail_text = if result.success {
                    "Changed in Startup Manager.".to_string()
                } else {
                    result.error.to_string()
                };
                crate::append_action_log(
                    "startup",
                    &format!(
                        "Startup entry {}: {}",
                        if target_enabled { "enabled" } else { "disabled" },
                        entry_name
                    ),
                    &detail_text,
                    result.success,
                );

                // Refresh entries to reflect the change (done here, off the
                // UI thread, so the "Working…" state can repaint).
                let updated: Vec<StartupEntryRow> = startup::discover_startup_entries()
                    .iter()
                    .map(to_startup_row)
                    .collect();

                wait_min_visible(started, Duration::from_millis(1200));

                let disabled_count =
                    updated.iter().filter(|e| !e.enabled).count() as i32;
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_startup_toggling(false);
                    w.set_startup_last_result(result);
                    w.set_startup_disabled_count(disabled_count);
                    w.set_startup_entries(ModelRc::new(VecModel::from(updated)));
                });
            });
        });
    }
}
