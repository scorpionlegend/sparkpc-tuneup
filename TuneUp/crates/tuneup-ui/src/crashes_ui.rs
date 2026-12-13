//! Crash Monitor wiring: lists recent crashes/system errors from the
//! platform log sources (last 30 days).

use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_platform::crashes;

use crate::maintenance_ui::format_datetime;
use crate::{CrashRow, MainWindow};

fn kind_code(kind: &str) -> i32 {
    match kind {
        "App crash" | "System crash" => 3,
        "App hang" | "Error report" | "System error" => 2,
        _ => 0,
    }
}

fn wait_min_visible(started: Instant, min: Duration) {
    let elapsed = started.elapsed();
    if elapsed < min {
        std::thread::sleep(min - elapsed);
    }
}

/// Wires the Crash Monitor screen. Call once from `create_main_window`.
pub fn init_crashes(window: &MainWindow) {
    let weak = window.as_weak();
    window.on_refresh_crashes(move || {
        let Some(w) = weak.upgrade() else { return };
        if w.get_crashes_loading() {
            return;
        }
        w.set_crashes_status("".into());
        w.set_crashes_storage_note("".into());
        w.set_crashes_loading(true);
        let started = Instant::now();

        let weak = weak.clone();
        std::thread::spawn(move || {
            let result = crashes::recent_crashes(50);
            wait_min_visible(started, Duration::from_millis(900));
            let _ = weak.upgrade_in_event_loop(move |w| {
                w.set_crashes_loading(false);
                match result {
                    Ok(records) => {
                        let status = if records.is_empty() {
                            format!(
                                "Done — no crashes or serious system errors in the last {} days.",
                                crashes::LOOKBACK_DAYS
                            )
                        } else {
                            format!(
                                "Done — {} crash(es)/system error(s) in the last {} days.",
                                records.len(),
                                crashes::LOOKBACK_DAYS
                            )
                        };
                        let rows: Vec<CrashRow> = records
                            .iter()
                            .enumerate()
                            .map(|(i, r)| CrashRow {
                                id: format!("{}-{i}", r.when_unix).into(),
                                when: format_datetime(r.when_unix).into(),
                                title: r.app.clone().into(),
                                detail: r.detail.clone().into(),
                                kind_label: r.kind.clone().into(),
                                kind: kind_code(&r.kind),
                            })
                            .collect();
                        w.set_crashes_entries(ModelRc::new(VecModel::from(rows)));
                        w.set_crashes_status(status.into());
                    }
                    Err(e) => {
                        w.set_crashes_storage_note(e.into());
                    }
                }
            });
        });
    });
}
