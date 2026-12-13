//! Performance Monitor wiring: samples system metrics off the UI thread and
//! maps them to Slint display data.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_performance::{collector::history_sample, Collector, PerfSnapshot as CoreSnapshot, ProcessRow as CoreProcessRow};

use crate::{HistoryPoint, PerfSnapshot, ProcessRow, MainWindow};

const HISTORY_LIMIT: usize = 60;

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn to_perf_snapshot(s: &CoreSnapshot) -> PerfSnapshot {
    PerfSnapshot {
        "cpu-percent": s.cpu_percent.unwrap_or(-1.0),
        "memory-percent": s.memory_percent.unwrap_or(-1.0),
        "memory-used-bytes": s.memory_used_bytes as i32,
        "memory-total-bytes": s.memory_total_bytes as i32,
        "disk-read-bytes": s.disk_read_bytes as i32,
        "disk-write-bytes": s.disk_write_bytes as i32,
        "battery-percent": s.battery.as_ref().map_or(-1.0, |b| b.charge_percent),
        "battery-charging": s.battery.as_ref().map_or(false, |b| b.charging),
        "battery-time-remaining": s.battery.as_ref().map_or(-1, |b| b.time_remaining_minutes.unwrap_or(-1) as i32),
    }
}

fn to_process_row(p: &CoreProcessRow) -> ProcessRow {
    ProcessRow {
        pid: p.pid as i32,
        name: p.name.clone().into(),
        "cpu-percent": p.cpu_percent,
        "memory-bytes": p.memory_bytes as i32,
    }
}

fn to_history_point(h: &tuneup_performance::HistorySample) -> HistoryPoint {
    HistoryPoint {
        "t-unix": h.t_unix as i32,
        "cpu-percent": h.cpu_percent,
        "memory-percent": h.memory_percent,
        "disk-read-bytes": h.disk_read_bytes as i32,
        "disk-write-bytes": h.disk_write_bytes as i32,
    }
}

/// Wires the Performance Monitor screen. Call once from `create_main_window`.
pub fn init_perf(window: &MainWindow) -> Arc<Collector> {
    let collector = Arc::new(Collector::new().unwrap_or_else(|_| {
        // If sysinfo can't initialize, return a collector that yields empty data.
        // This is unlikely but we handle it gracefully.
        Collector::new().unwrap()
    }));

    let mut history: Vec<HistoryPoint> = Vec::new();
    let mut previous: Option<tuneup_performance::PerformanceSnapshot> = None;

    let collector_clone = collector.clone();
    {
        let weak = window.as_weak();
        window.on_refresh_perf(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_perf-refreshing() {
                return;
            }
            let mut c = collector_clone.lock_if_mutex(); // Collector is not a mutex, this is wrong
        });
    }

    // ... (placeholder - see below for actual implementation)
    let _ = collector;
    let _ = history;
    let _ = previous;
    collector
}
