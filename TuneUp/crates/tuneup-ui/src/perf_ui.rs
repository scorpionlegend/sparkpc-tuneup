//! Performance Monitor wiring: samples system metrics off the UI thread and
//! maps them to Slint display data.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_performance::{
    collector::history_sample, Collector, PerformanceSnapshot as CoreSnapshot,
};

use tuneup_platform::format_bytes;

use crate::{HistoryPoint, PerfSnapshot, ProcessRow, MainWindow};

const HISTORY_LIMIT: usize = 60;

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Per-second disk rates from cumulative counters of consecutive samples.
/// Returns (0, 0) without a previous sample or a usable elapsed time.
fn disk_rates(
    previous: Option<&CoreSnapshot>,
    current: &CoreSnapshot,
    elapsed_secs: Option<f64>,
) -> (u64, u64) {
    let (Some(prev), Some(elapsed)) = (previous, elapsed_secs) else {
        return (0, 0);
    };
    if elapsed <= 0.0 {
        return (0, 0);
    }
    let read = current.disk_read_bytes.saturating_sub(prev.disk_read_bytes) as f64 / elapsed;
    let write = current.disk_write_bytes.saturating_sub(prev.disk_write_bytes) as f64 / elapsed;
    (read as u64, write as u64)
}

/// Keep the busy indicator up briefly; see startup_ui::wait_min_visible.
fn wait_min_visible(started: Instant, min: Duration) {
    let elapsed = started.elapsed();
    if elapsed < min {
        std::thread::sleep(min - elapsed);
    }
}

fn to_perf_snapshot(s: &CoreSnapshot, disk_read_rate: u64, disk_write_rate: u64) -> PerfSnapshot {
    PerfSnapshot {
        cpu_percent: s.cpu_percent.unwrap_or(-1.0),
        memory_percent: s.memory_percent.unwrap_or(-1.0),
        // Byte counts exceed i32; format in Rust instead of casting.
        memory_used_bytes: format_bytes(s.memory_used_bytes).into(),
        memory_total_bytes: format_bytes(s.memory_total_bytes).into(),
        // Rates (bytes/sec since the previous sample), not cumulative totals.
        disk_read_bytes: format_bytes(disk_read_rate).into(),
        disk_write_bytes: format_bytes(disk_write_rate).into(),
        battery_percent: s.battery.as_ref().map_or(-1.0, |b| b.charge_percent),
        battery_charging: s.battery.as_ref().map_or(false, |b| b.charging),
        battery_time_remaining: s.battery
            .as_ref()
            .map_or(-1i32, |b| b.time_remaining_minutes.map_or(-1i32, |m| m as i32)),
    }
}

fn to_process_row(p: &tuneup_performance::ProcessInfo, sleeping: bool) -> ProcessRow {
    ProcessRow {
        pid: p.pid as i32,
        name: p.name.clone().into(),
        cpu_percent: p.cpu_percent,
        memory_bytes: format_bytes(p.memory_bytes).into(),
        sleeping,
    }
}

fn to_history_point(h: &tuneup_performance::HistorySample) -> HistoryPoint {
    HistoryPoint {
        t_unix: h.t_unix as i32,
        cpu_percent: h.cpu_percent,
        memory_percent: h.memory_percent,
        disk_read_bytes: h.disk_read_bytes as i32,
        disk_write_bytes: h.disk_write_bytes as i32,
    }
}

/// Shared state for the performance monitor: collector + history.
pub struct PerfState {
    pub collector: Mutex<Collector>,
    pub history: Vec<HistoryPoint>,
    pub previous: Option<CoreSnapshot>,
    pub previous_at: Option<Instant>,
    /// PIDs currently suspended via Sleep Mode.
    pub suspended: std::collections::HashSet<u32>,
    /// Processes from the most recent sample (for Sleep/Resume re-renders).
    pub last_processes: Vec<tuneup_performance::ProcessInfo>,
}

pub type SharedPerfState = Arc<Mutex<PerfState>>;

/// Wires the Performance Monitor screen. Call once from `create_main_window`.
pub fn init_perf(window: &MainWindow) -> SharedPerfState {
    let collector = Collector::new().expect("sysinfo initialized");
    let state: SharedPerfState = Arc::new(Mutex::new(PerfState {
        collector: Mutex::new(collector),
        history: Vec::new(),
        previous: None,
        previous_at: None,
        suspended: std::collections::HashSet::new(),
        last_processes: Vec::new(),
    }));

    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_refresh_perf(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_perf_refreshing() {
                return;
            }
            // Actually raise the flag (previously only cleared) so the
            // Refresh button disables and shows its busy state.
            w.set_perf_refreshing(true);
            let started = Instant::now();
            let state = state.clone();
            let weak = weak.clone();
            std::thread::spawn(move || {
                let mut s = state.lock().unwrap();
                let snapshot = s.collector.lock().unwrap().sample();
                let sampled_at = Instant::now();
                let now = now_unix();
                let hist = history_sample(now, &snapshot, s.previous.as_ref());

                let elapsed = s
                    .previous_at
                    .map(|t| sampled_at.duration_since(t).as_secs_f64());
                let (read_rate, write_rate) =
                    disk_rates(s.previous.as_ref(), &snapshot, elapsed);
                let snapshot_for_ui = to_perf_snapshot(&snapshot, read_rate, write_rate);
                let processes: Vec<ProcessRow> = snapshot
                    .processes
                    .iter()
                    .map(|p| to_process_row(p, s.suspended.contains(&p.pid)))
                    .collect();
                let last_processes = snapshot.processes.clone();
                let history_point = to_history_point(&hist);
                s.history.push(history_point);
                if s.history.len() > HISTORY_LIMIT {
                    s.history.remove(0);
                }
                s.previous = Some(snapshot);
                s.previous_at = Some(sampled_at);
                s.last_processes = last_processes;
                let history_clone = s.history.clone();
                drop(s);

                // After dropping the lock, so other samples aren't blocked.
                wait_min_visible(started, Duration::from_millis(900));

                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_perf_refreshing(false);
                    w.set_perf_snapshot(snapshot_for_ui);
                    w.set_perf_processes(ModelRc::new(VecModel::from(processes)));
                    w.set_perf_history(ModelRc::new(VecModel::from(history_clone)));
                });
            });
        });
    }

    // ----- Sleep / resume one process -----
    {
        let weak = window.as_weak();
        let state = state.clone();
        window.on_toggle_sleep_process(move || {
            let Some(w) = weak.upgrade() else { return };
            let pid_i = w.get_perf_sleep_pid();
            w.set_perf_sleep_pid(0);
            if pid_i <= 4 || w.get_perf_refreshing() {
                return;
            }
            let pid = pid_i as u32;
            let currently_sleeping = state
                .lock()
                .map(|s| s.suspended.contains(&pid))
                .unwrap_or(false);
            w.set_perf_status("".into());
            w.set_perf_storage_note("".into());

            let weak = weak.clone();
            let state = state.clone();
            std::thread::spawn(move || {
                let result = if currently_sleeping {
                    tuneup_platform::process_sleep::resume_process(pid)
                } else {
                    tuneup_platform::process_sleep::suspend_process(pid)
                };
                crate::append_action_log(
                    "process-sleep",
                    &format!(
                        "{} process {pid}",
                        if currently_sleeping { "Resumed" } else { "Slept" }
                    ),
                    result.as_deref().unwrap_or("failed"),
                    result.is_ok(),
                );
                let _ = weak.upgrade_in_event_loop(move |w| {
                    match result {
                        Ok(msg) => {
                            let rows = {
                                let mut s = state.lock().unwrap();
                                if currently_sleeping {
                                    s.suspended.remove(&pid);
                                } else {
                                    s.suspended.insert(pid);
                                }
                                s.last_processes
                                    .iter()
                                    .map(|p| to_process_row(p, s.suspended.contains(&p.pid)))
                                    .collect::<Vec<_>>()
                            };
                            w.set_perf_processes(ModelRc::new(VecModel::from(rows)));
                            w.set_perf_status(msg.into());
                        }
                        Err(e) => {
                            w.set_perf_storage_note(e.into());
                        }
                    }
                });
            });
        });
    }

    state
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(read: u64, write: u64) -> CoreSnapshot {
        CoreSnapshot {
            disk_read_bytes: read,
            disk_write_bytes: write,
            ..Default::default()
        }
    }

    #[test]
    fn disk_rates_divide_delta_by_elapsed() {
        let prev = snap(1_000_000, 2_000_000);
        let cur = snap(3_000_000, 6_000_000);
        assert_eq!(disk_rates(Some(&prev), &cur, Some(2.0)), (1_000_000, 2_000_000));
    }

    #[test]
    fn disk_rates_zero_without_previous_or_elapsed() {
        let cur = snap(3_000_000, 6_000_000);
        assert_eq!(disk_rates(None, &cur, Some(2.0)), (0, 0));
        let prev = snap(1_000_000, 2_000_000);
        assert_eq!(disk_rates(Some(&prev), &cur, Some(0.0)), (0, 0));
        assert_eq!(disk_rates(Some(&prev), &cur, None), (0, 0));
    }

    #[test]
    fn disk_rates_counter_reset_does_not_underflow() {
        // Counters can reset (e.g. reboot); saturating_sub keeps it at 0.
        let prev = snap(5_000_000, 5_000_000);
        let cur = snap(1_000, 1_000);
        assert_eq!(disk_rates(Some(&prev), &cur, Some(1.0)), (0, 0));
    }
}
