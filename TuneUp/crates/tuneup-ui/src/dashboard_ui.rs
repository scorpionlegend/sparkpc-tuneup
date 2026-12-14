//! Dashboard action widgets. Auto-clean can be turned on/off and
//! rescheduled right from the Dashboard; the software and driver update
//! widgets reuse the callbacks owned by their modules, so their actions
//! also run in place instead of navigating to the tool's page.

use slint::ComponentHandle;
use tuneup_platform::schedule;
use tuneup_storage::Storage;

use crate::MainWindow;

/// Day keys in the order the dashboard pills show them (Mon..Sun).
pub(crate) const DAY_KEYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

fn read(storage: &Storage, key: &str, default: &str) -> String {
    storage
        .setting(key)
        .ok()
        .flatten()
        .unwrap_or_else(|| default.to_string())
}

fn open_storage() -> Option<Storage> {
    let dir = tuneup_platform::data_dir()?;
    Storage::open(&dir.join("tuneup.sqlite3")).ok()
}

/// Push the persisted Auto-clean state into the window. The dashboard
/// widget and the settings page read the same properties, so both stay
/// in sync.
pub(crate) fn refresh_auto_clean(w: &MainWindow, storage: &Storage) {
    w.set_settings_auto_clean_enabled(read(storage, "auto_clean_enabled", "0") == "1");
    w.set_settings_schedule_enabled(schedule::scheduled_enabled());
    w.set_auto_clean_frequency(
        if read(storage, "auto_clean_frequency", "WEEKLY") == "DAILY" {
            1
        } else {
            0
        },
    );
    let day = read(storage, "auto_clean_day", "SUN");
    w.set_auto_clean_day_index(DAY_KEYS.iter().position(|d| *d == day).unwrap_or(6) as i32);
}

/// Persist the Auto-clean preferences. Kept free of OS-scheduler calls so it
/// can be tested against a temporary database; the callbacks apply the
/// schedule after this succeeds.
pub(crate) fn save_auto_clean_settings(
    storage: &Storage,
    enable: bool,
    daily: bool,
    day: &str,
) -> Result<(), String> {
    storage
        .set_setting("auto_clean_enabled", if enable { "1" } else { "0" })
        .map_err(|e| format!("Could not save the setting: {e}"))?;
    storage
        .set_setting("auto_clean_frequency", if daily { "DAILY" } else { "WEEKLY" })
        .map_err(|e| format!("Could not save the setting: {e}"))?;
    storage
        .set_setting("auto_clean_day", day)
        .map_err(|e| format!("Could not save the setting: {e}"))
}

fn schedule_text(daily: bool, day: &str) -> String {
    if daily {
        format!("every day at {}", schedule::SCHEDULE_TIME)
    } else {
        format!("every {day} at {}", schedule::SCHEDULE_TIME)
    }
}

/// Register or remove the OS schedule to match the given preferences.
fn apply_schedule(enable: bool, daily: bool, day: &str) -> Result<(), String> {
    if enable {
        if daily {
            schedule::set_daily_schedule()
        } else {
            schedule::set_weekly_schedule(day)
        }
    } else {
        schedule::remove_schedule()
    }
    .map_err(|e| format!("Could not update the schedule: {e}"))
}

/// Wires the dashboard Auto-clean widget. Call once from `create_main_window`.
pub fn init_dashboard(window: &MainWindow) {
    // ----- Turn Auto-clean on / off -----
    {
        let weak = window.as_weak();
        window.on_auto_clean_toggle(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_auto_clean_busy() {
                return;
            }
            let enable = !w.get_settings_auto_clean_enabled();
            let daily = w.get_auto_clean_frequency() == 1;
            let day = DAY_KEYS[w.get_auto_clean_day_index().clamp(0, 6) as usize].to_string();
            w.set_auto_clean_busy(true);
            w.set_auto_clean_status("".into());
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result: Result<String, String> = (|| {
                    let storage = open_storage()
                        .ok_or_else(|| "No data directory available.".to_string())?;
                    save_auto_clean_settings(&storage, enable, daily, &day)?;
                    apply_schedule(enable, daily, &day)?;
                    Ok(if enable {
                        format!("Auto-clean is on: {}", schedule_text(daily, &day))
                    } else {
                        "Auto-clean is off and the schedule was removed.".to_string()
                    })
                })();
                let (detail, success) = match &result {
                    Ok(message) => (message.clone(), true),
                    Err(e) => (e.clone(), false),
                };
                crate::append_action_log(
                    "auto-clean",
                    if enable { "Enable Auto-clean" } else { "Disable Auto-clean" },
                    &detail,
                    success,
                );
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_auto_clean_busy(false);
                    match result {
                        Ok(message) => {
                            w.set_auto_clean_status(message.into());
                            crate::settings_ui::refresh_all(&w);
                        }
                        Err(e) => w.set_auto_clean_status(e.into()),
                    }
                });
            });
        });
    }

    // ----- Save the schedule (frequency + day) from the widget -----
    {
        let weak = window.as_weak();
        window.on_auto_clean_apply(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_auto_clean_busy() {
                return;
            }
            let daily = w.get_auto_clean_frequency() == 1;
            let day = DAY_KEYS[w.get_auto_clean_day_index().clamp(0, 6) as usize].to_string();
            w.set_auto_clean_busy(true);
            w.set_auto_clean_status("".into());
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result: Result<String, String> = (|| {
                    let storage = open_storage()
                        .ok_or_else(|| "No data directory available.".to_string())?;
                    let enabled = read(&storage, "auto_clean_enabled", "0") == "1";
                    save_auto_clean_settings(&storage, enabled, daily, &day)?;
                    if enabled {
                        apply_schedule(true, daily, &day)?;
                        Ok(format!("Schedule saved: {}", schedule_text(daily, &day)))
                    } else {
                        Ok("Schedule saved. Turn Auto-clean on to use it.".to_string())
                    }
                })();
                let (detail, success) = match &result {
                    Ok(message) => (message.clone(), true),
                    Err(e) => (e.clone(), false),
                };
                crate::append_action_log("auto-clean", "Auto-clean schedule", &detail, success);
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_auto_clean_busy(false);
                    match result {
                        Ok(message) => {
                            w.set_auto_clean_status(message.into());
                            crate::settings_ui::refresh_all(&w);
                        }
                        Err(e) => w.set_auto_clean_status(e.into()),
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_storage(name: &str) -> (Storage, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "sparkpc-dashboard-test-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.sqlite3")).unwrap();
        (storage, dir)
    }

    #[test]
    fn day_keys_are_unique_and_cover_the_week() {
        let mut sorted = DAY_KEYS;
        sorted.sort();
        assert_eq!(sorted, ["FRI", "MON", "SAT", "SUN", "THU", "TUE", "WED"]);
    }

    #[test]
    fn auto_clean_settings_round_trip() {
        let (storage, dir) = temp_storage("round-trip");
        // Defaults before anything is saved.
        assert_eq!(read(&storage, "auto_clean_enabled", "0"), "0");
        assert_eq!(read(&storage, "auto_clean_frequency", "WEEKLY"), "WEEKLY");
        assert_eq!(read(&storage, "auto_clean_day", "SUN"), "SUN");

        save_auto_clean_settings(&storage, true, true, "WED").unwrap();
        assert_eq!(read(&storage, "auto_clean_enabled", "0"), "1");
        assert_eq!(read(&storage, "auto_clean_frequency", "WEEKLY"), "DAILY");
        assert_eq!(read(&storage, "auto_clean_day", "SUN"), "WED");

        save_auto_clean_settings(&storage, false, false, "MON").unwrap();
        assert_eq!(read(&storage, "auto_clean_enabled", "1"), "0");
        assert_eq!(read(&storage, "auto_clean_frequency", "DAILY"), "WEEKLY");
        assert_eq!(read(&storage, "auto_clean_day", "WED"), "MON");
        drop(storage);
        std::fs::remove_dir_all(dir).ok();
    }
}
