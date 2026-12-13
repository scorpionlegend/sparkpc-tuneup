//! The individual measurable checks. Each one is read-only and returns findings
//! with fixed, documented penalty points.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use tuneup_core::{BatteryStatus, Finding, ScanCategory, Severity, SystemSnapshot};
use tuneup_platform::{format_bytes, format_duration};

use crate::walk::{measure_dir, WalkLimits};
use crate::{Check, CheckOutcome};

const GIB: u64 = 1024 * 1024 * 1024;

fn finding(
    category: ScanCategory,
    id: &str,
    severity: Severity,
    penalty: u8,
    title: String,
    detail: &str,
) -> Finding {
    Finding {
        id: id.to_string(),
        category,
        severity,
        title,
        detail: detail.to_string(),
        penalty,
    }
}

pub struct MemoryCheck;

impl Check for MemoryCheck {
    fn category(&self) -> ScanCategory {
        ScanCategory::Memory
    }

    fn run(&self, snap: &SystemSnapshot, _cancel: &AtomicBool) -> CheckOutcome {
        let Some(pct) = snap.memory.used_percent() else {
            return CheckOutcome::Skipped("The OS did not report memory totals.".into());
        };
        let title = format!(
            "{:.0}% of memory in use ({} of {})",
            pct,
            format_bytes(snap.memory.used_bytes),
            format_bytes(snap.memory.total_bytes)
        );
        let (sev, pen, detail) = if pct >= 90.0 {
            (Severity::Critical, 15, "Memory is nearly full (90% or more). Penalty: 15.")
        } else if pct >= 80.0 {
            (Severity::Warning, 8, "Memory use is high (80% or more). Penalty: 8.")
        } else {
            (Severity::Info, 0, "Below the 80% threshold. No penalty.")
        };
        CheckOutcome::Done(vec![finding(self.category(), "memory-usage", sev, pen, title, detail)])
    }
}

pub struct StorageCheck;

impl Check for StorageCheck {
    fn category(&self) -> ScanCategory {
        ScanCategory::Storage
    }

    fn run(&self, snap: &SystemSnapshot, _cancel: &AtomicBool) -> CheckOutcome {
        let disks: Vec<_> = snap.disks.iter().filter(|d| !d.removable && d.total_bytes > 0).collect();
        if disks.is_empty() {
            return CheckOutcome::Skipped("No fixed volumes were reported.".into());
        }
        let findings = disks
            .iter()
            .map(|d| {
                let free_pct = 100.0 - d.used_percent().unwrap_or(0.0);
                let title = format!(
                    "{}: {} free of {} ({:.0}%)",
                    d.mount_point,
                    format_bytes(d.available_bytes),
                    format_bytes(d.total_bytes),
                    free_pct
                );
                let (sev, pen, detail) = if free_pct < 10.0 || d.available_bytes < 5 * GIB {
                    (Severity::Critical, 15, "Under 10% or under 5 GB free. Penalty: 15.")
                } else if free_pct < 20.0 {
                    (Severity::Warning, 8, "Under 20% free. Penalty: 8.")
                } else {
                    (Severity::Info, 0, "20% or more free. No penalty.")
                };
                finding(self.category(), &format!("storage-{}", d.mount_point), sev, pen, title, detail)
            })
            .collect();
        CheckOutcome::Done(findings)
    }
}

pub struct TempFilesCheck {
    roots: Vec<PathBuf>,
}

impl TempFilesCheck {
    pub fn new() -> Self {
        let mut roots = vec![std::env::temp_dir()];
        if cfg!(target_os = "linux") {
            roots.push(PathBuf::from("/var/tmp"));
        }
        roots.dedup();
        Self { roots }
    }

    #[cfg(test)]
    pub fn with_roots(roots: Vec<PathBuf>) -> Self {
        Self { roots }
    }
}

impl Default for TempFilesCheck {
    fn default() -> Self {
        Self::new()
    }
}

impl Check for TempFilesCheck {
    fn category(&self) -> ScanCategory {
        ScanCategory::TempFiles
    }

    fn run(&self, _snap: &SystemSnapshot, cancel: &AtomicBool) -> CheckOutcome {
        let mut bytes = 0u64;
        let mut files = 0u64;
        let mut incomplete = false;
        let mut unreadable = 0u64;
        for root in self.roots.iter().filter(|r| r.is_dir()) {
            let m = measure_dir(root, WalkLimits::default(), cancel);
            bytes += m.bytes;
            files += m.files;
            incomplete |= m.incomplete;
            unreadable += m.unreadable;
        }
        let prefix = if incomplete { "At least " } else { "" };
        let title = format!("{prefix}{} in {files} temporary files", format_bytes(bytes));
        let (sev, pen, rule) = if bytes >= 5 * GIB {
            (Severity::Warning, 10, "5 GB or more. Penalty: 10.")
        } else if bytes >= GIB {
            (Severity::Warning, 5, "1 GB or more. Penalty: 5.")
        } else {
            (Severity::Info, 0, "Under 1 GB. No penalty.")
        };
        let mut detail = format!("{rule} Measured only; nothing was deleted.");
        if incomplete {
            detail.push_str(" Measurement stopped at its safety limit, so the real total may be larger.");
        }
        if unreadable > 0 {
            detail.push_str(&format!(" {unreadable} entries could not be read."));
        }
        CheckOutcome::Done(vec![finding(self.category(), "temp-size", sev, pen, title, &detail)])
    }
}

pub struct BatteryCheck;

impl Check for BatteryCheck {
    fn category(&self) -> ScanCategory {
        ScanCategory::Battery
    }

    fn run(&self, snap: &SystemSnapshot, _cancel: &AtomicBool) -> CheckOutcome {
        match &snap.battery {
            BatteryStatus::NoBattery => CheckOutcome::Skipped("No battery detected on this device.".into()),
            BatteryStatus::Unsupported => {
                CheckOutcome::Skipped("Battery detection is not available on this platform yet.".into())
            }
            BatteryStatus::Present(list) => {
                let findings = list
                    .iter()
                    .enumerate()
                    .map(|(i, b)| {
                        let id = format!("battery-health-{i}");
                        match b.health_percent {
                            None => finding(
                                self.category(),
                                &id,
                                Severity::Info,
                                0,
                                "Battery capacity health was not reported".into(),
                                "The OS did not provide design capacity. No penalty.",
                            ),
                            Some(h) => {
                                let title = format!("Battery holds {h:.0}% of its design capacity");
                                let (sev, pen, detail) = if h < 40.0 {
                                    (Severity::Critical, 12, "Under 40% of design capacity. Penalty: 12.")
                                } else if h < 60.0 {
                                    (Severity::Warning, 6, "Under 60% of design capacity. Penalty: 6.")
                                } else {
                                    (Severity::Info, 0, "60% or more of design capacity. No penalty.")
                                };
                                finding(self.category(), &id, sev, pen, title, detail)
                            }
                        }
                    })
                    .collect();
                CheckOutcome::Done(findings)
            }
        }
    }
}

pub struct UptimeCheck;

impl Check for UptimeCheck {
    fn category(&self) -> ScanCategory {
        ScanCategory::Uptime
    }

    fn run(&self, snap: &SystemSnapshot, _cancel: &AtomicBool) -> CheckOutcome {
        let secs = snap.os.uptime_secs;
        if secs == 0 {
            return CheckOutcome::Skipped("The OS did not report uptime.".into());
        }
        let title = format!("Running for {} since last restart", format_duration(secs));
        let (sev, pen, detail) = if secs >= 30 * 86_400 {
            (Severity::Warning, 3, "30 days or more without a restart. Penalty: 3.")
        } else {
            (Severity::Info, 0, "Under 30 days. No penalty.")
        };
        CheckOutcome::Done(vec![finding(self.category(), "uptime", sev, pen, title, detail)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tuneup_core::{BatteryInfo, ChargeState, DiskInfo, MemoryInfo, OsInfo};

    fn snap() -> SystemSnapshot {
        SystemSnapshot {
            os: OsInfo { uptime_secs: 40 * 86_400, ..Default::default() },
            cpu: Default::default(),
            memory: MemoryInfo { total_bytes: 100, used_bytes: 85, available_bytes: 15, ..Default::default() },
            disks: vec![DiskInfo {
                mount_point: "/".into(),
                total_bytes: 1000 * GIB,
                available_bytes: 150 * GIB,
                ..Default::default()
            }],
            battery: BatteryStatus::Present(vec![BatteryInfo {
                charge_percent: 50.0,
                state: ChargeState::Discharging,
                health_percent: Some(35.0),
                cycle_count: None,
                time_to_empty_secs: None,
                time_to_full_secs: None,
                ..Default::default()
            }]),
        }
    }

    fn done(o: CheckOutcome) -> Vec<Finding> {
        match o {
            CheckOutcome::Done(f) => f,
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[test]
    fn thresholds_produce_expected_penalties() {
        let c = AtomicBool::new(false);
        let s = snap();
        assert_eq!(done(MemoryCheck.run(&s, &c))[0].penalty, 8); // 85% used
        assert_eq!(done(StorageCheck.run(&s, &c))[0].penalty, 8); // 15% free
        assert_eq!(done(BatteryCheck.run(&s, &c))[0].penalty, 12); // 35% health
        assert_eq!(done(UptimeCheck.run(&s, &c))[0].penalty, 3); // 40 days
    }

    #[test]
    fn missing_data_is_skipped_not_scored() {
        let c = AtomicBool::new(false);
        let mut s = snap();
        s.battery = BatteryStatus::NoBattery;
        s.memory = MemoryInfo::default();
        s.os.uptime_secs = 0;
        s.disks.clear();
        assert!(matches!(BatteryCheck.run(&s, &c), CheckOutcome::Skipped(_)));
        assert!(matches!(MemoryCheck.run(&s, &c), CheckOutcome::Skipped(_)));
        assert!(matches!(UptimeCheck.run(&s, &c), CheckOutcome::Skipped(_)));
        assert!(matches!(StorageCheck.run(&s, &c), CheckOutcome::Skipped(_)));
    }

    #[test]
    fn temp_check_reports_measured_size() {
        let dir = std::env::temp_dir().join(format!("tuneup-tempcheck-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x"), [0u8; 2048]).unwrap();
        let f = done(TempFilesCheck::with_roots(vec![dir.clone()]).run(&snap(), &AtomicBool::new(false)));
        assert!(f[0].title.contains("2.0 KB"), "{}", f[0].title);
        assert_eq!(f[0].penalty, 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
