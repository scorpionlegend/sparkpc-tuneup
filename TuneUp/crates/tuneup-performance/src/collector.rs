//! Performance data collection using sysinfo. Read-only sampling; call off the UI thread.

use std::time::Duration;

use sysinfo::{
    CpuRefreshKind, Disks, MemoryRefreshKind, MINIMUM_CPU_UPDATE_INTERVAL,
    ProcessesToUpdate, System,
};
use tuneup_core::{
    BatteryStatus, ChargeState,
};

use crate::model::{
    BatteryReading, HistorySample, PerformanceSnapshot, ProcessInfo,
};

/// How many top processes to return.
const TOP_PROCESSES: usize = 15;

/// Collects one performance sample.
pub struct Collector {
    sys: System,
    disks: Disks,
    first_sample: bool,
}

impl Collector {
    pub fn new() -> Result<Self, String> {
        let sys = System::new().map_err(|e| format!("failed to initialize sysinfo: {e}"))?;
        let disks = Disks::new_with_refreshed_list()
            .map_err(|e| format!("failed to initialize sysinfo disks: {e}"))?;
        Ok(Self {
            sys,
            disks,
            first_sample: true,
        })
    }

    /// Take one sample. The first sample primes CPU measurement; subsequent
    /// samples return real usage percentages.
    pub fn sample(&mut self) -> PerformanceSnapshot {
        let snap = PerformanceSnapshot::now();

        if self.first_sample {
            self.first_sample = false;
            self.sys.refresh_cpu_specifics(CpuRefreshKind::everything());
            self.sys.refresh_memory_specifics(MemoryRefreshKind::everything());
            std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL.max(Duration::from_millis(200)));
            self.sys.refresh_cpu_specifics(CpuRefreshKind::everything());
        } else {
            self.sys.refresh_cpu_specifics(CpuRefreshKind::everything());
            self.sys.refresh_memory_specifics(MemoryRefreshKind::everything());
        }

        let cpu_percent = self.sys.global_cpu_usage();

        let memory_total = self.sys.total_memory();
        let memory_used = self.sys.used_memory();
        let memory_percent = if memory_total > 0 {
            Some(memory_used as f32 / memory_total as f32 * 100.0)
        } else {
            None
        };

        // Refresh the retained disk list and sum cumulative counters.
        // The UI layer turns deltas between samples into a per-second rate.
        self.disks.refresh(false);
        let (disk_read_total, disk_write_total) =
            self.disks.iter().fold((0u64, 0u64), |(r, w), disk| {
                let usage = disk.usage();
                (r + usage.total_read_bytes, w + usage.total_written_bytes)
            });

        let processes = self.top_processes();

        let battery = self.battery_reading();
        let gpu = None;
        let temperatures = Vec::new();

        PerformanceSnapshot {
            sampled_at_unix: snap.sampled_at_unix,
            cpu_percent: Some(cpu_percent),
            memory_percent,
            memory_used_bytes: memory_used,
            memory_total_bytes: memory_total,
            disk_read_bytes: disk_read_total,
            disk_write_bytes: disk_write_total,
            processes,
            battery,
            gpu,
            temperatures,
        }
    }

    fn top_processes(&mut self) -> Vec<ProcessInfo> {
        self.sys
            .refresh_processes(ProcessesToUpdate::All, true);

        let mut procs: Vec<ProcessInfo> = self
            .sys
            .processes()
            .iter()
            .map(|(pid, proc)| ProcessInfo {
                pid: pid.as_u32(),
                name: proc.name().to_string_lossy().to_string(),
                cpu_percent: proc.cpu_usage(),
                memory_bytes: proc.memory(),
            })
            .collect();
        procs.sort_by(|a, b| {
            b.cpu_percent
                .partial_cmp(&a.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.memory_bytes.cmp(&a.memory_bytes))
        });
        procs.truncate(TOP_PROCESSES);
        procs
    }

    fn battery_reading(&self) -> Option<BatteryReading> {
        match tuneup_platform::battery::detect() {
            BatteryStatus::Present(list) => {
                let first = &list[0];
                Some(BatteryReading {
                    charge_percent: first.charge_percent,
                    charging: matches!(
                        first.state,
                        ChargeState::Charging | ChargeState::Full
                    ),
                    time_remaining_minutes: first
                        .time_to_empty_secs
                        .filter(|_| matches!(first.state, ChargeState::Discharging))
                        .map(|s| s as u32 / 60),
                })
            }
            BatteryStatus::NoBattery => None,
            BatteryStatus::Unsupported => None,
        }
    }
}

/// Build a history sample from two snapshots for graphing.
pub fn history_sample(
    now_unix: i64,
    current: &PerformanceSnapshot,
    previous: Option<&PerformanceSnapshot>,
) -> HistorySample {
    let disk_read = previous
        .map(|p| current.disk_read_bytes.saturating_sub(p.disk_read_bytes))
        .unwrap_or(0);
    let disk_write = previous
        .map(|p| current.disk_write_bytes.saturating_sub(p.disk_write_bytes))
        .unwrap_or(0);
    HistorySample {
        t_unix: now_unix,
        cpu_percent: current.cpu_percent.unwrap_or(0.0),
        memory_percent: current.memory_percent.unwrap_or(0.0),
        disk_read_bytes: disk_read,
        disk_write_bytes: disk_write,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_sample_uses_zero_when_no_previous() {
        let cur = PerformanceSnapshot {
            sampled_at_unix: 1000,
            cpu_percent: Some(50.0),
            memory_percent: Some(60.0),
            disk_read_bytes: 100,
            disk_write_bytes: 200,
            ..Default::default()
        };
        let h = history_sample(1000, &cur, None);
        assert_eq!(
            (
                h.cpu_percent,
                h.memory_percent,
                h.disk_read_bytes,
                h.disk_write_bytes,
            ),
            (50.0, 60.0, 0, 0)
        );
    }
}
