//! OS-facing queries. Everything here is read-only. Values the OS does not report
//! are returned as `None`/empty instead of being estimated.

use std::time::Duration;

use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, System, MINIMUM_CPU_UPDATE_INTERVAL};
use tuneup_core::{CpuInfo, DiskInfo, MemoryInfo, OsInfo, SystemSnapshot};

pub mod battery;
pub mod crashes;
pub mod drivers;
pub mod network;
pub mod process_sleep;
pub mod registry;
pub mod schedule;
pub mod shortcuts;
pub mod software;
pub mod startup;
pub mod updater;

/// Builds a child-process command that never shows a console/terminal
/// window. The app is a GUI program, so console tools it shells out to
/// (PowerShell, pnputil, reg, schtasks, ...) would otherwise flash a
/// terminal window on screen — notably during the startup scan.
pub fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: do not allocate a console for the child.
        command.creation_flags(0x0800_0000);
    }
    command
}

/// Per-user directory for app data (database, logs). Not created here.
pub fn data_dir() -> Option<std::path::PathBuf> {
    use std::env::var_os;
    use std::path::PathBuf;
    if cfg!(target_os = "windows") {
        var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("TuneUp"))
    } else if cfg!(target_os = "macos") {
        var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support/TuneUp"))
    } else if let Some(x) = var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(PathBuf::from(x).join("tuneup"))
    } else {
        var_os("HOME").map(|p| PathBuf::from(p).join(".local/share/tuneup"))
    }
}

/// Collects a fresh snapshot. Blocks for ~200 ms to measure CPU usage over a real
/// interval, so call it off the UI thread.
pub fn snapshot() -> SystemSnapshot {
    let sys = System::new().ok().map(|mut sys| {
        sys.refresh_cpu_specifics(CpuRefreshKind::everything());
        sys.refresh_memory_specifics(MemoryRefreshKind::everything());
        std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL.max(Duration::from_millis(200)));
        sys.refresh_cpu_specifics(CpuRefreshKind::everything());
        sys
    });

    let cpus = sys.as_ref().map_or(&[][..], |s| s.cpus());
    let cpu = CpuInfo {
        brand: cpus
            .first()
            .map(|c| c.brand().trim().to_string())
            .filter(|b| !b.is_empty()),
        physical_cores: System::physical_core_count().ok(),
        logical_cores: std::thread::available_parallelism().map_or(cpus.len().max(1), |n| n.get()),
        frequency_mhz: cpus.first().map(|c| c.frequency()).filter(|f| *f > 0),
        usage_percent: sys
            .as_ref()
            .filter(|_| !cpus.is_empty())
            .map(|s| s.global_cpu_usage().clamp(0.0, 100.0)),
    };

    let memory = sys.as_ref().map_or_else(MemoryInfo::default, |s| MemoryInfo {
        total_bytes: s.total_memory(),
        used_bytes: s.used_memory(),
        available_bytes: s.available_memory(),
        swap_total_bytes: s.total_swap(),
        swap_used_bytes: s.used_swap(),
    });

    SystemSnapshot {
        os: OsInfo {
            name: System::name().ok(),
            version: System::long_os_version().or_else(|_| System::os_version()).ok(),
            kernel: System::kernel_version().ok(),
            host_name: System::host_name().ok(),
            arch: std::env::consts::ARCH.to_string(),
            uptime_secs: System::uptime().unwrap_or(0),
        },
        cpu,
        memory,
        disks: disks(),
        battery: battery::detect(),
    }
}

fn disks() -> Vec<DiskInfo> {
    let Ok(list) = Disks::new_with_refreshed_list() else {
        return Vec::new();
    };
    let mut out: Vec<DiskInfo> = list
        .iter()
        .filter(|d| d.total_space() > 0)
        .map(|d| DiskInfo {
            name: d.name().to_string_lossy().into_owned(),
            mount_point: d.mount_point().to_string_lossy().into_owned(),
            file_system: d.file_system().to_string_lossy().into_owned(),
            total_bytes: d.total_space(),
            available_bytes: d.available_space(),
            removable: d.is_removable(),
        })
        .collect();
    out.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    out.dedup_by(|a, b| a.mount_point == b.mount_point);
    out
}

/// Formats a byte count using binary units, e.g. `15.9 GB`.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Formats seconds as e.g. `3d 4h`, `5h 12m`, or `7m`.
pub fn format_duration(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60);
    match (d, h) {
        (0, 0) => format!("{m}m"),
        (0, _) => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tuneup_core::BatteryStatus;

    #[test]
    fn formats_bytes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(16 * 1024 * 1024 * 1024), "16.0 GB");
    }

    #[test]
    fn formats_duration() {
        assert_eq!(format_duration(420), "7m");
        assert_eq!(format_duration(5 * 3600 + 12 * 60), "5h 12m");
        assert_eq!(format_duration(3 * 86_400 + 4 * 3600), "3d 4h");
    }

    #[test]
    fn hidden_command_sets_program() {
        assert_eq!(hidden_command("some-tool").get_program(), "some-tool");
    }

    #[test]
    fn snapshot_is_consistent() {
        let s = snapshot();
        assert!(s.memory.total_bytes > 0);
        assert!(s.memory.used_bytes <= s.memory.total_bytes);
        assert!(s.cpu.logical_cores >= 1);
        if let Some(u) = s.cpu.usage_percent {
            assert!((0.0..=100.0).contains(&u));
        }
        assert!(!s.disks.is_empty());
        for d in &s.disks {
            assert!(d.available_bytes <= d.total_bytes);
        }
        if let BatteryStatus::Present(list) = &s.battery {
            for b in list {
                assert!((0.0..=100.0).contains(&b.charge_percent));
            }
        }
    }
}
