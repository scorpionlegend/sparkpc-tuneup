//! Privacy tab wiring: scans browser/app traces (counts and sizes only),
//! lets the user select items, and cleans the selected ones.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_cleaner::{clean_traces_filtered, scan_traces, PrivacyFilter, PrivacyTrace};
use tuneup_platform::format_bytes;

use crate::{MainWindow, PrivacyRow};

/// Privacy preferences from Settings: the cookie allowlist and the
/// cookie/history age delays. Stored as comma-separated domains and
/// ALWAYS / 1D / 1W / 1M values.
pub(crate) fn current_filter() -> PrivacyFilter {
    let Some(dir) = tuneup_platform::data_dir() else {
        return PrivacyFilter::default();
    };
    let Ok(storage) = tuneup_storage::Storage::open(&dir.join("tuneup.sqlite3")) else {
        return PrivacyFilter::default();
    };
    let read = |key: &str, default: &str| {
        storage
            .setting(key)
            .ok()
            .flatten()
            .unwrap_or_else(|| default.to_string())
    };
    let age = |value: String| match value.as_str() {
        "1D" => Some(1),
        "1W" => Some(7),
        "1M" => Some(30),
        _ => None,
    };
    PrivacyFilter {
        cookie_allowlist: read("browser_cookie_allowlist", "")
            .split(',')
            .map(|site| site.trim().to_string())
            .filter(|site| !site.is_empty())
            .collect(),
        cookie_age_days: age(read("browser_cookies_delay", "ALWAYS")),
        history_age_days: age(read("browser_history_delay", "ALWAYS")),
    }
}

fn format_count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn to_row(t: &PrivacyTrace, selected: &HashSet<String>) -> PrivacyRow {
    let detail = if t.kind == tuneup_cleaner::PrivacyKind::RecentItems {
        "Windows Recent folder".to_string()
    } else {
        t.profile.clone()
    };
    PrivacyRow {
        id: t.id.clone().into(),
        title: format!("{} · {}", t.browser, t.kind.title()).into(),
        detail: detail.into(),
        records: t
            .count
            .map(|n| format!("{} {}", format_count(n), t.kind.record_noun()).into())
            .unwrap_or_else(|| "Records not reported".into()),
        size: format_bytes(t.size_bytes).into(),
        selected: selected.contains(&t.id),
    }
}

fn refresh_rows(
    w: &MainWindow,
    traces: &[PrivacyTrace],
    selected: &HashSet<String>,
) {
    let rows: Vec<PrivacyRow> = traces.iter().map(|t| to_row(t, selected)).collect();
    w.set_privacy_entries(ModelRc::new(VecModel::from(rows)));
    let chosen: Vec<&PrivacyTrace> = traces
        .iter()
        .filter(|t| selected.contains(&t.id))
        .collect();
    w.set_privacy_selected_count(chosen.len() as i32);
    let records: u64 = chosen.iter().filter_map(|t| t.count).sum();
    w.set_privacy_selected_records(format!("{} records", format_count(records)).into());
    let bytes: u64 = chosen.iter().map(|t| t.size_bytes).sum();
    w.set_privacy_selected_size(format_bytes(bytes).into());
    w.set_privacy_select_all_value(!traces.is_empty() && chosen.len() == traces.len());
}

fn wait_min_visible(started: Instant, min: Duration) {
    let elapsed = started.elapsed();
    if elapsed < min {
        std::thread::sleep(min - elapsed);
    }
}

/// Wires the Privacy screen. Call once from `create_main_window`.
pub fn init_privacy(window: &MainWindow) {
    let traces: Arc<Mutex<Vec<PrivacyTrace>>> = Arc::new(Mutex::new(Vec::new()));
    let selected: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));

    // ----- Scan -----
    {
        let weak = window.as_weak();
        let traces = traces.clone();
        let selected = selected.clone();
        window.on_scan_privacy(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_privacy_scanning() || w.get_privacy_cleaning() {
                return;
            }
            w.set_privacy_status("".into());
            w.set_privacy_storage_note("".into());
            w.set_privacy_scanning(true);
            let started = Instant::now();

            let weak = weak.clone();
            let traces = traces.clone();
            let selected = selected.clone();
            std::thread::spawn(move || {
                let list = scan_traces();
                wait_min_visible(started, Duration::from_millis(900));
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_privacy_scanning(false);
                    selected.lock().unwrap().clear();
                    let status = if list.is_empty() {
                        "Done — no browser or app traces found on this device.".to_string()
                    } else if list.len() == 1 {
                        "Done — found 1 trace item. Review and select what to clear.".to_string()
                    } else {
                        format!(
                            "Done — found {} trace items. Review and select what to clear.",
                            list.len()
                        )
                    };
                    refresh_rows(&w, &list, &selected.lock().unwrap().clone());
                    *traces.lock().unwrap() = list;
                    w.set_privacy_status(status.into());
                });
            });
        });
    }

    // ----- Toggle one checkbox -----
    {
        let weak = window.as_weak();
        let traces = traces.clone();
        let selected = selected.clone();
        window.on_toggle_privacy_trace(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_privacy_toggle_id().to_string();
            w.set_privacy_toggle_id("".into());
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
            let traces_now = traces.lock().unwrap().clone();
            let selected_now = selected.lock().unwrap().clone();
            refresh_rows(&w, &traces_now, &selected_now);
        });
    }

    // ----- Select all / clear all -----
    {
        let weak = window.as_weak();
        let traces = traces.clone();
        let selected = selected.clone();
        window.on_select_all_privacy(move || {
            let Some(w) = weak.upgrade() else { return };
            let all = w.get_privacy_select_all_value();
            let traces_now = traces.lock().unwrap().clone();
            {
                let mut sel = selected.lock().unwrap();
                if all {
                    for t in &traces_now {
                        sel.insert(t.id.clone());
                    }
                } else {
                    sel.clear();
                }
            }
            let selected_now = selected.lock().unwrap().clone();
            refresh_rows(&w, &traces_now, &selected_now);
        });
    }

    // ----- Clean selected -----
    {
        let weak = window.as_weak();
        let traces = traces.clone();
        let selected = selected.clone();
        window.on_clean_privacy(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_privacy_scanning() || w.get_privacy_cleaning() {
                return;
            }
            let selected_now = selected.lock().unwrap().clone();
            let targets: Vec<PrivacyTrace> = traces
                .lock()
                .unwrap()
                .iter()
                .filter(|t| selected_now.contains(&t.id))
                .cloned()
                .collect();
            if targets.is_empty() {
                w.set_privacy_storage_note("Select at least one trace item first.".into());
                return;
            }
            w.set_privacy_status("".into());
            w.set_privacy_storage_note("".into());
            w.set_privacy_cleaning(true);
            let started = Instant::now();

            let weak = weak.clone();
            let traces = traces.clone();
            let selected = selected.clone();
            let filter = current_filter();
            std::thread::spawn(move || {
                let result = clean_traces_filtered(&targets, &filter);
                crate::append_action_log(
                    "privacy-clean",
                    "Privacy clean",
                    &format!(
                        "Cleared {} items ({} records, {} failed).",
                        result.cleared_items,
                        result.records_deleted,
                        result.failed_items
                    ),
                    result.failed_items == 0,
                );
                wait_min_visible(started, Duration::from_millis(900));
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_privacy_cleaning(false);

                    // Keep only items that failed (still present, still
                    // selected so they can be retried); drop cleared ones.
                    let failed_ids: HashSet<String> =
                        result.errors.iter().map(|e| e.item_id.clone()).collect();
                    let retained: Vec<PrivacyTrace> = traces
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|t| failed_ids.contains(&t.id))
                        .cloned()
                        .collect();
                    {
                        let mut sel = selected.lock().unwrap();
                        sel.retain(|id| failed_ids.contains(id));
                    }
                    let selected_now = selected.lock().unwrap().clone();
                    *traces.lock().unwrap() = retained.clone();
                    refresh_rows(&w, &retained, &selected_now);

                    if result.cleared_items > 0 {
                        let total_records = result.records_deleted;
                        let mut status = format!(
                            "Done — cleared {} items ({} records",
                            result.cleared_items,
                            format_count(total_records)
                        );
                        if result.bytes_freed > 0 {
                            status.push_str(&format!(
                                " · {} freed",
                                format_bytes(result.bytes_freed)
                            ));
                        }
                        status.push_str(").");
                        w.set_privacy_status(status.into());
                    }
                    if !result.errors.is_empty() {
                        let mut note = result
                            .errors
                            .iter()
                            .take(5)
                            .map(|e| format!("{}: {}", e.title, e.message))
                            .collect::<Vec<_>>()
                            .join("\n");
                        if result.errors.len() > 5 {
                            note.push_str(&format!(
                                "\n(and {} more — close the browser/app and try again)",
                                result.errors.len() - 5
                            ));
                        } else {
                            note.push_str(
                                "\nTip: close the browser/app first — running browsers lock their databases.",
                            );
                        }
                        w.set_privacy_storage_note(note.into());
                    }
                });
            });
        });
    }
}
