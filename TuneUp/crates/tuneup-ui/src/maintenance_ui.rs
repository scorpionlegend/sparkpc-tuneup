//! Maintenance tab wiring: unified action timeline from the shared
//! database, weekly schedule registration via the platform scheduler,
//! and the headless scheduled-maintenance run (`--maintenance`).

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_platform::format_bytes;
use tuneup_platform::schedule;
use tuneup_storage::Storage;

use crate::{MainWindow, MaintenanceRow};

const TIMELINE_LIMIT: u32 = 50;
const STATS_LIMIT: u32 = 10_000;
const SETTING_DAY: &str = "maintenance_day";
const SETTING_TIME: &str = "maintenance_time";
const SETTING_FREQUENCY: &str = "maintenance_frequency";

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn open_storage() -> Option<Storage> {
    let dir = tuneup_platform::data_dir()?;
    Storage::open(&dir.join("tuneup.sqlite3")).ok()
}

/// Format a Unix timestamp (UTC) as "YYYY-MM-DD HH:MM:SS".
pub(crate) fn format_datetime(unix: i64) -> String {
    if unix < 0 {
        return "Unknown date".to_string();
    }
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    // Civil-from-days algorithm (Howard Hinnant).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!(
        "{year:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

struct TimelineItem {
    started_at: i64,
    seq: i64,
    row: MaintenanceRow,
}

fn load_timeline(storage: &Storage) -> Vec<MaintenanceRow> {
    let mut items: Vec<TimelineItem> = Vec::new();

    if let Ok(scans) = storage.recent_scans(STATS_LIMIT) {
        for (i, s) in scans.iter().enumerate() {
            let detail = match s.score {
                Some(score) => format!("Health score {score} · {} finding(s)", s.finding_count),
                None => format!("Score not available · {} finding(s)", s.finding_count),
            };
            items.push(TimelineItem {
                started_at: s.started_at_unix,
                seq: -(i as i64),
                row: MaintenanceRow {
                    id: format!("scan-{}", s.id).into(),
                    when: format_datetime(s.started_at_unix).into(),
                    title: "Health scan".into(),
                    detail: detail.into(),
                    success: true,
                },
            });
        }
    }

    if let Ok(cleanups) = storage.recent_cleanups(STATS_LIMIT) {
        for (i, c) in cleanups.iter().enumerate() {
            let mut detail = format!(
                "{} file(s) deleted · {} freed",
                c.files_deleted,
                format_bytes(c.bytes_freed)
            );
            if c.error_count > 0 {
                detail.push_str(&format!(" · {} error(s)", c.error_count));
            }
            items.push(TimelineItem {
                started_at: c.started_at_unix,
                seq: -(100_000 + i as i64),
                row: MaintenanceRow {
                    id: format!("cleanup-{}", c.id).into(),
                    when: format_datetime(c.started_at_unix).into(),
                    title: "Junk cleanup".into(),
                    detail: detail.into(),
                    success: c.error_count == 0,
                },
            });
        }
    }

    if let Ok(actions) = storage.recent_actions(STATS_LIMIT) {
        for (i, a) in actions.iter().enumerate() {
            items.push(TimelineItem {
                started_at: a.started_at_unix,
                seq: -(200_000 + i as i64),
                row: MaintenanceRow {
                    id: format!("action-{}", a.id).into(),
                    when: format_datetime(a.started_at_unix).into(),
                    title: a.title.clone().into(),
                    detail: a.detail.clone().into(),
                    success: a.success,
                },
            });
        }
    }

    items.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| a.seq.cmp(&b.seq))
    });
    items.truncate(TIMELINE_LIMIT as usize);
    items.into_iter().map(|i| i.row).collect()
}

fn apply_state(w: &MainWindow, storage: Option<&Storage>) {
    match storage {
        Some(s) => {
            let scans = s.recent_scans(STATS_LIMIT).unwrap_or_default();
            let cleanups = s.recent_cleanups(STATS_LIMIT).unwrap_or_default();
            let actions = s.recent_actions(STATS_LIMIT).unwrap_or_default();
            w.set_maintenance_scans_count(scans.len() as i32);
            w.set_maintenance_cleanups_count(cleanups.len() as i32);
            w.set_maintenance_actions_count(actions.len() as i32);
            let freed: u64 = cleanups.iter().map(|c| c.bytes_freed).sum();
            w.set_maintenance_total_freed(format_bytes(freed).into());
            let files_deleted: u64 = cleanups.iter().map(|c| c.files_deleted).sum();
            w.set_maintenance_total_files_deleted(files_deleted.min(i32::MAX as u64) as i32);
            let day = s
                .setting(SETTING_DAY)
                .ok()
                .flatten()
                .filter(|d| schedule::SCHEDULE_DAYS.contains(&d.as_str()))
                .unwrap_or_else(|| "MON".to_string());
            w.set_maintenance_schedule_day(day.clone().into());
            w.set_maintenance_selected_day(day.into());
            let frequency = s
                .setting(SETTING_FREQUENCY)
                .ok()
                .flatten()
                .filter(|f| f == "DAILY")
                .unwrap_or_else(|| "WEEKLY".to_string());
            w.set_maintenance_schedule_frequency(frequency.clone().into());
            w.set_maintenance_selected_frequency(frequency.into());
            let rows = load_timeline(s);
            w.set_maintenance_entries(ModelRc::new(VecModel::from(rows)));
            w.set_maintenance_storage_note("".into());
        }
        None => {
            w.set_maintenance_storage_note(
                "History is unavailable: the database could not be opened.".into(),
            );
        }
    }
    w.set_maintenance_schedule_enabled(schedule::scheduled_enabled());
    w.set_maintenance_executable(
        std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "this app".to_string())
            .into(),
    );
}

/// Wires the Maintenance screen. Call once from `create_main_window`.
pub fn init_maintenance(window: &MainWindow) {
    {
        let storage = open_storage();
        apply_state(window, storage.as_ref());
    }

    {
        let weak = window.as_weak();
        window.on_refresh_maintenance(move || {
            let Some(w) = weak.upgrade() else { return };
            let storage = open_storage();
            apply_state(&w, storage.as_ref());
        });
    }

    {
        let weak = window.as_weak();
        window.on_set_maintenance_schedule(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_maintenance_busy() {
                return;
            }
            let day = w.get_maintenance_selected_day().to_string();
            let frequency = w.get_maintenance_selected_frequency().to_string();
            let daily = frequency == "DAILY";
            w.set_maintenance_status("".into());
            w.set_maintenance_storage_note("".into());
            w.set_maintenance_busy(true);

            let weak = weak.clone();
            std::thread::spawn(move || {
                let registered = if daily {
                    schedule::set_daily_schedule()
                } else {
                    schedule::set_weekly_schedule(&day)
                };
                let result = registered.and_then(|()| {
                    match open_storage() {
                        Some(s) => {
                            s.set_setting(SETTING_DAY, &day).ok();
                            s.set_setting(SETTING_TIME, schedule::SCHEDULE_TIME).ok();
                            s.set_setting(
                                SETTING_FREQUENCY,
                                if daily { "DAILY" } else { "WEEKLY" },
                            )
                            .ok();
                            Ok(())
                        }
                        None => Ok(()),
                    }
                });
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_maintenance_busy(false);
                    match result {
                        Ok(()) => {
                            w.set_maintenance_schedule_enabled(schedule::scheduled_enabled());
                            w.set_maintenance_schedule_day(day.clone().into());
                            w.set_maintenance_schedule_frequency(
                                frequency.clone().into(),
                            );
                            let status = if daily {
                                format!(
                                    "Done — daily maintenance scheduled at {} local time.",
                                    schedule::SCHEDULE_TIME
                                )
                            } else {
                                format!(
                                    "Done — weekly maintenance scheduled for {} at {} local time.",
                                    day, schedule::SCHEDULE_TIME
                                )
                            };
                            w.set_maintenance_status(status.into());
                        }
                        Err(e) => {
                            w.set_maintenance_storage_note(e.into());
                        }
                    }
                });
            });
        });
    }

    {
        let weak = window.as_weak();
        window.on_remove_maintenance_schedule(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_maintenance_busy() {
                return;
            }
            w.set_maintenance_status("".into());
            w.set_maintenance_storage_note("".into());
            w.set_maintenance_busy(true);

            let weak = weak.clone();
            std::thread::spawn(move || {
                let result = schedule::remove_schedule();
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_maintenance_busy(false);
                    match result {
                        Ok(()) => {
                            if let Some(s) = open_storage() {
                                let _ = s.set_setting(SETTING_DAY, "");
                                let _ = s.set_setting(SETTING_TIME, "");
                                let _ = s.set_setting(SETTING_FREQUENCY, "");
                            }
                            w.set_maintenance_schedule_enabled(false);
                            w.set_maintenance_status(
                                "Done — weekly maintenance schedule removed.".into(),
                            );
                        }
                        Err(e) => {
                            w.set_maintenance_storage_note(e.into());
                        }
                    }
                });
            });
        });
    }
}

/// Headless weekly maintenance run (invoked as `<exe> --maintenance` by
/// the OS scheduler): deletes safe temp/cache categories, saves a health
/// scan, and logs everything. Never opens a window, never deletes the
/// Recycle Bin or personal files.
pub fn run_scheduled_maintenance() {
    let started_at = now_unix();
    let started = Instant::now();
    let cancel = Arc::new(AtomicBool::new(false));

    // Auto-Clean preferences from Settings. Defaults keep the original
    // behaviour (junk + browser cache on, cookies/history off).
    let prefs = open_storage();
    let pref = |key: &str, default: &str| {
        prefs
            .as_ref()
            .and_then(|s| s.setting(key).ok().flatten())
            .unwrap_or_else(|| default.to_string())
    };
    let clean_junk = pref("auto_clean_junk", "1") != "0";
    let clean_browser_cache = pref("auto_clean_browser_cache", "1") != "0";
    let clean_cookies = pref("auto_clean_cookies", "0") == "1";
    let clean_history = pref("auto_clean_history", "0") == "1";

    let mut safe_categories: Vec<tuneup_cleaner::CleanCategoryId> = Vec::new();
    if clean_junk {
        safe_categories.push(tuneup_cleaner::CleanCategoryId::TempFiles);
        safe_categories.push(tuneup_cleaner::CleanCategoryId::AppCaches);
        safe_categories.push(tuneup_cleaner::CleanCategoryId::ThumbnailCaches);
    }
    if clean_browser_cache {
        safe_categories.push(tuneup_cleaner::CleanCategoryId::BrowserCaches);
    }
    let plan = tuneup_cleaner::scan_all(&cancel);
    let items: Vec<tuneup_cleaner::CleanItem> = plan
        .results
        .iter()
        .filter(|r| safe_categories.contains(&r.category))
        .flat_map(|r| r.items.iter().cloned())
        .collect();
    let result = tuneup_cleaner::delete_items(&items, &cancel);
    let clean_duration_ms = started.elapsed().as_millis() as u64;

    let report = tuneup_scanner::run_scan(Arc::new(AtomicBool::new(false)), |_| {});
    let score = tuneup_core::health_score(&report.results);

    let score_text = score
        .value
        .map(|v| v.to_string())
        .unwrap_or_else(|| "not available".to_string());
    let mut detail = format!(
        "Cleaned temporary/cache files: {} freed ({} files, {} errors). Health scan score: {}.",
        format_bytes(result.deleted_bytes),
        result.deleted_files,
        result.error_count(),
        score_text
    );

    // Auto-Update (Software tab toggle): upgrade winget programs too.
    let mut storage_opt = open_storage();
    let auto_update = storage_opt
        .as_ref()
        .and_then(|s| s.setting("software_auto_update").ok().flatten())
        .map(|v| v == "1")
        .unwrap_or(false);
    let mut success = result.error_count() == 0 && !report.cancelled;
    if auto_update {
        match tuneup_platform::software::upgrade_all_programs() {
            Ok(msg) => detail.push_str(&format!(" Program updates: {msg}")),
            Err(e) => {
                detail.push_str(&format!(" Program updates failed: {e}"));
                success = false;
            }
        }
    }

    // Optional cookies / history cleaning, limited to the selected browsers.
    if clean_cookies || clean_history {
        let browsers: Vec<&str> = [
            ("auto_clean_browser_chrome", "Chrome"),
            ("auto_clean_browser_firefox", "Firefox"),
            ("auto_clean_browser_edge", "Edge"),
            ("auto_clean_browser_opera", "Opera"),
        ]
        .iter()
        .filter(|(key, _)| pref(key, "1") != "0")
        .map(|(_, name)| *name)
        .collect();
        let traces: Vec<tuneup_cleaner::PrivacyTrace> = tuneup_cleaner::scan_traces()
            .into_iter()
            .filter(|t| {
                let wanted = (clean_cookies && t.kind == tuneup_cleaner::PrivacyKind::Cookies)
                    || (clean_history && t.kind == tuneup_cleaner::PrivacyKind::History);
                wanted && (browsers.is_empty() || browsers.iter().any(|b| t.browser.contains(*b)))
            })
            .collect();
        if !traces.is_empty() {
            let res = tuneup_cleaner::clean_traces_filtered(
                &traces,
                &crate::privacy_ui::current_filter(),
            );
            detail.push_str(&format!(
                " Privacy: {} item(s) cleared, {} record(s), {} freed, {} failed.",
                res.cleared_items,
                res.records_deleted,
                format_bytes(res.bytes_freed),
                res.failed_items
            ));
            if res.failed_items > 0 {
                success = false;
            }
        }
    }

    match storage_opt.take() {
        Some(mut storage) => {
            let failed_files: Vec<(std::path::PathBuf, bool, Option<String>)> = result
                .errors
                .iter()
                .map(|e| (e.path.clone(), false, Some(e.message.clone())))
                .collect();
            let _ = storage.save_cleanup_operation(
                started_at,
                clean_duration_ms,
                result.deleted_bytes,
                result.deleted_files,
                result.error_count(),
                &failed_files,
            );
            if !report.cancelled {
                let _ = storage.save_scan(&report, &score);
            }
            let _ = storage.log_action(
                started_at,
                "scheduled-maintenance",
                "Scheduled maintenance",
                &detail,
                success,
            );
        }
        None => {
            eprintln!("SparkPC maintenance: database unavailable. {detail}");
        }
    }
    eprintln!("SparkPC maintenance: {detail}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_timestamps() {
        // 2023-11-14 22:13:20 UTC
        assert_eq!(format_datetime(1_700_000_000), "2023-11-14 22:13:20");
        assert_eq!(format_datetime(0), "1970-01-01 00:00:00");
        // 2024-02-29 12:00:00 UTC (leap day)
        assert_eq!(format_datetime(1_709_208_000), "2024-02-29 12:00:00");
        assert_eq!(format_datetime(-1), "Unknown date");
    }
}
