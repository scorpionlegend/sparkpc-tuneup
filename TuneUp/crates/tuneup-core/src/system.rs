//! Plain data describing the device, as measured by the platform layer.
//! Every value the OS did not report is `None` rather than a guess.

#[derive(Debug, Clone, Default)]
pub struct OsInfo {
    pub name: Option<String>,
    pub version: Option<String>,
    pub kernel: Option<String>,
    pub host_name: Option<String>,
    pub arch: String,
    pub uptime_secs: u64,
}

#[derive(Debug, Clone, Default)]
pub struct CpuInfo {
    pub brand: Option<String>,
    pub physical_cores: Option<usize>,
    pub logical_cores: usize,
    pub frequency_mhz: Option<u64>,
    /// Overall usage 0-100, measured over a real sampling interval.
    pub usage_percent: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct MemoryInfo {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
}

impl MemoryInfo {
    pub fn used_percent(&self) -> Option<f32> {
        percent(self.used_bytes, self.total_bytes)
    }
}

#[derive(Debug, Clone, Default)]
pub struct DiskInfo {
    pub name: String,
    pub mount_point: String,
    pub file_system: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub removable: bool,
}

impl DiskInfo {
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.available_bytes)
    }
    pub fn used_percent(&self) -> Option<f32> {
        percent(self.used_bytes(), self.total_bytes)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChargeState {
    Charging,
    Discharging,
    Full,
    Idle,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Default)]
pub struct BatteryInfo {
    pub charge_percent: f32,
    pub state: ChargeState,
    /// Full-charge capacity relative to design capacity; `None` if not reported.
    pub health_percent: Option<f32>,
    pub cycle_count: Option<u32>,
    pub time_to_empty_secs: Option<u64>,
    pub time_to_full_secs: Option<u64>,
    /// Energy currently stored (Wh); `None` if not reported.
    pub energy_now_wh: Option<f64>,
    /// Energy at full charge (Wh); `None` if not reported.
    pub energy_full_wh: Option<f64>,
    /// Design energy capacity (Wh); `None` if not reported.
    pub energy_design_wh: Option<f64>,
    /// Instantaneous power rate (W); `None` if not reported.
    pub power_watts: Option<f64>,
    /// Battery voltage (V); `None` if not reported.
    pub voltage_volts: Option<f64>,
    /// Battery temperature (Celsius); `None` if not reported.
    pub temperature_c: Option<f32>,
    /// Chemistry label, e.g. "Lithium-ion"; empty if not reported.
    pub technology: String,
    /// Battery vendor as reported; empty if not reported. (The serial
    /// number is deliberately not collected.)
    pub vendor: String,
    /// Battery model as reported; empty if not reported.
    pub model: String,
}

/// Battery detection outcome: absence of a battery is distinct from detection being unsupported.
#[derive(Debug, Clone)]
pub enum BatteryStatus {
    Present(Vec<BatteryInfo>),
    NoBattery,
    Unsupported,
}

#[derive(Debug, Clone)]
pub struct SystemSnapshot {
    pub os: OsInfo,
    pub cpu: CpuInfo,
    pub memory: MemoryInfo,
    pub disks: Vec<DiskInfo>,
    pub battery: BatteryStatus,
}

/// `part / whole` as 0-100, or `None` when `whole` is zero.
pub fn percent(part: u64, whole: u64) -> Option<f32> {
    (whole > 0).then(|| (part as f64 / whole as f64 * 100.0).clamp(0.0, 100.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_handles_zero_and_bounds() {
        assert_eq!(percent(1, 0), None);
        assert_eq!(percent(50, 200), Some(25.0));
        assert_eq!(percent(300, 200), Some(100.0));
    }

    #[test]
    fn disk_used_never_underflows() {
        let d = DiskInfo { total_bytes: 10, available_bytes: 20, ..Default::default() };
        assert_eq!(d.used_bytes(), 0);
    }
}
