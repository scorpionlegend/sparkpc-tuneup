//! Data model for performance monitoring. Pure data: no UI, no long-running loops.

use std::time::SystemTime;

/// One instantaneous performance reading.
#[derive(Debug, Clone, Default)]
pub struct PerformanceSnapshot {
    pub sampled_at_unix: i64,
    /// Overall CPU usage 0-100, or `None` if the OS did not report it.
    pub cpu_percent: Option<f32>,
    /// Memory usage 0-100.
    pub memory_percent: Option<f32>,
    /// Memory used / total bytes.
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    /// Cumulative disk bytes read/written since boot, summed over all disks.
    /// The UI converts the delta between consecutive samples into a
    /// per-second rate.
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
    /// Running processes, sorted by CPU then memory (top N shown in UI).
    pub processes: Vec<ProcessInfo>,
    /// Battery state where available.
    pub battery: Option<BatteryReading>,
    /// GPU information where the platform exposes it.
    pub gpu: Option<GpuInfo>,
    /// Temperature readings where hardware APIs support them.
    pub temperatures: Vec<TemperatureReading>,
}

/// One running process.
#[derive(Debug, Clone, Default)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    /// CPU usage 0-100.
    pub cpu_percent: f32,
    /// Memory used in bytes.
    pub memory_bytes: u64,
}

/// Battery reading for the performance view.
#[derive(Debug, Clone, Default)]
pub struct BatteryReading {
    pub charge_percent: f32,
    /// `true` when currently charging.
    pub charging: bool,
    /// Estimated time remaining when discharging, minutes.
    pub time_remaining_minutes: Option<u32>,
}

/// GPU information where available.
#[derive(Debug, Clone, Default)]
pub struct GpuInfo {
    pub name: String,
    /// VRAM used / total bytes.
    pub vram_used_bytes: u64,
    pub vram_total_bytes: u64,
    /// GPU load 0-100 where reported.
    pub load_percent: Option<f32>,
}

/// One temperature sensor reading.
#[derive(Debug, Clone, Default)]
pub struct TemperatureReading {
    pub label: String,
    /// Temperature in degrees Celsius.
    pub celsius: f32,
    /// `true` when the reading is at or above a critical threshold.
    pub critical: bool,
}

/// Historical sample for graphing. Kept in a fixed-size ring buffer by the UI.
#[derive(Debug, Clone, Default)]
pub struct HistorySample {
    pub t_unix: i64,
    pub cpu_percent: f32,
    pub memory_percent: f32,
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
}

impl PerformanceSnapshot {
    pub fn now() -> Self {
        Self {
            sampled_at_unix: SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
            ..Default::default()
        }
    }
}
