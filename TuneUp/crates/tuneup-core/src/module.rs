use crate::Platform;

/// Every feature area of the app. The UI navigation is generated from this list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Module {
    Dashboard,
    ScanCenter,
    JunkCleaner,
    StartupManager,
    PerformanceMonitor,
    DiskAnalyzer,
    SoftwareManager,
    DriverUpdater,
    PrivacyCleaner,
    MaintenanceCenter,
    DuplicateFinder,
    NetworkDiagnostics,
    CrashMonitor,
    BatteryPower,
    RegistryCleaner,
}

/// What a module can honestly offer on a given platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// Built and working on this platform.
    Implemented,
    /// Planned for this platform; not built yet.
    Planned,
    /// Only guidance/instructions can be offered (OS does not allow direct action).
    GuidanceOnly,
    /// The OS does not support this feature at all.
    NotApplicable,
}

impl Module {
    pub const ALL: [Module; 15] = [
        Self::Dashboard,
        Self::ScanCenter,
        Self::JunkCleaner,
        Self::StartupManager,
        Self::PerformanceMonitor,
        Self::DiskAnalyzer,
        Self::SoftwareManager,
        Self::DriverUpdater,
        Self::PrivacyCleaner,
        Self::MaintenanceCenter,
        Self::DuplicateFinder,
        Self::NetworkDiagnostics,
        Self::CrashMonitor,
        Self::BatteryPower,
        Self::RegistryCleaner,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Dashboard => "Dashboard",
            Self::ScanCenter => "Scan Center",
            Self::JunkCleaner => "Junk Cleaner",
            Self::StartupManager => "Startup Manager",
            Self::PerformanceMonitor => "Performance",
            Self::DiskAnalyzer => "Disk Analyzer",
            Self::SoftwareManager => "Software",
            Self::DriverUpdater => "Drivers",
            Self::PrivacyCleaner => "Privacy",
            Self::MaintenanceCenter => "Maintenance",
            Self::DuplicateFinder => "Duplicates",
            Self::NetworkDiagnostics => "Network",
            Self::CrashMonitor => "Crash Monitor",
            Self::BatteryPower => "Battery & Power",
            Self::RegistryCleaner => "Registry",
        }
    }

    pub const fn summary(self) -> &'static str {
        match self {
            Self::Dashboard => "Device overview and health summary.",
            Self::ScanCenter => "Run measurable checks across the device.",
            Self::JunkCleaner => "Find and remove temporary and cache files, with preview.",
            Self::StartupManager => "Review and disable programs that launch at startup.",
            Self::PerformanceMonitor => "Live CPU, memory, disk and network usage.",
            Self::DiskAnalyzer => "See what is using your storage.",
            Self::SoftwareManager => "Review installed software and its size.",
            Self::DriverUpdater => "Check drivers against trusted sources only.",
            Self::PrivacyCleaner => "Clear browser and app traces you choose.",
            Self::MaintenanceCenter => "Scheduled maintenance and a log of past actions.",
            Self::DuplicateFinder => "Find identical files and review before removing.",
            Self::NetworkDiagnostics => "Connectivity, DNS and latency checks.",
            Self::CrashMonitor => "Recent application and system crashes.",
            Self::BatteryPower => "Battery health and power usage.",
            Self::RegistryCleaner => "Remove broken registry references, with backup.",
        }
    }

    /// Short stable identifier, also usable for persistence.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Dashboard => "dashboard",
            Self::ScanCenter => "scan-center",
            Self::JunkCleaner => "junk-cleaner",
            Self::StartupManager => "startup-manager",
            Self::PerformanceMonitor => "performance",
            Self::DiskAnalyzer => "disk-analyzer",
            Self::SoftwareManager => "software",
            Self::DriverUpdater => "drivers",
            Self::PrivacyCleaner => "privacy",
            Self::MaintenanceCenter => "maintenance",
            Self::DuplicateFinder => "duplicates",
            Self::NetworkDiagnostics => "network",
            Self::CrashMonitor => "crash-monitor",
            Self::BatteryPower => "battery-power",
            Self::RegistryCleaner => "registry",
        }
    }

    pub fn availability(self, platform: Platform) -> Availability {
        use Availability::*;
        match self {
            Self::Dashboard | Self::ScanCenter => Implemented,
            Self::JunkCleaner => match platform {
                Platform::Android | Platform::Ios => Planned,
                _ => Implemented,
            },
            Self::StartupManager => match platform {
                Platform::Windows | Platform::Linux | Platform::MacOs => Implemented,
                Platform::Android | Platform::Ios => Planned,
                Platform::Unknown => Planned,
            },
            Self::SoftwareManager => match platform {
                Platform::Windows | Platform::Linux | Platform::MacOs => Implemented,
                Platform::Ios => NotApplicable,
                _ => Planned,
            },
            Self::DriverUpdater => match platform {
                // Device/driver scan works on both. Online driver updates
                // are Windows-only (Windows Update); Linux stays scan +
                // guidance, macOS guidance-only.
                Platform::Windows | Platform::Linux => Implemented,
                Platform::MacOs => GuidanceOnly,
                _ => NotApplicable,
            },
            Self::PrivacyCleaner => match platform {
                Platform::Windows | Platform::Linux | Platform::MacOs => Implemented,
                _ => NotApplicable,
            },
            Self::MaintenanceCenter => match platform {
                Platform::Windows | Platform::Linux | Platform::MacOs => Implemented,
                _ => NotApplicable,
            },
            Self::DuplicateFinder => match platform {
                Platform::Windows | Platform::Linux | Platform::MacOs => Implemented,
                _ => NotApplicable,
            },
            Self::NetworkDiagnostics => match platform {
                Platform::Windows | Platform::Linux | Platform::MacOs => Implemented,
                _ => NotApplicable,
            },
            Self::CrashMonitor => match platform {
                Platform::Windows | Platform::Linux | Platform::MacOs => Implemented,
                _ => NotApplicable,
            },
            Self::BatteryPower => match platform {
                Platform::Windows | Platform::Linux | Platform::MacOs => Implemented,
                Platform::Unknown => NotApplicable,
                _ => NotApplicable,
            },
            // The Windows registry only exists on Windows.
            Self::RegistryCleaner => match platform {
                Platform::Windows => Implemented,
                _ => NotApplicable,
            },
            _ => Planned,
        }
    }

    /// Why a module is limited on this platform, if it is.
    pub fn platform_note(self, platform: Platform) -> Option<&'static str> {
        match self.availability(platform) {
            Availability::GuidanceOnly => Some(
                "macOS manages system drivers through system updates. Tune Up can only offer guidance here.",
            ),
            Availability::NotApplicable => Some(match self {
                Self::DriverUpdater => "Mobile operating systems do not expose driver management to apps.",
                _ => "This feature is not available to apps on this operating system.",
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = Module::ALL.iter().map(|m| m.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), Module::ALL.len());
    }

    #[test]
    fn drivers_availability_per_platform() {
        assert_eq!(Module::DriverUpdater.availability(Platform::Windows), Availability::Implemented);
        assert_eq!(Module::DriverUpdater.availability(Platform::Linux), Availability::Implemented);
        assert_eq!(Module::DriverUpdater.availability(Platform::MacOs), Availability::GuidanceOnly);
        assert_eq!(Module::DriverUpdater.availability(Platform::Android), Availability::NotApplicable);
        assert_eq!(Module::DriverUpdater.availability(Platform::Ios), Availability::NotApplicable);
    }

    #[test]
    fn implemented_modules_on_desktop() {
        for m in Module::ALL {
            let implemented = m.availability(Platform::Windows) == Availability::Implemented;
            assert_eq!(
                implemented,
                matches!(
                    m,
                    Module::Dashboard
                        | Module::ScanCenter
                        | Module::JunkCleaner
                        | Module::StartupManager
                        | Module::SoftwareManager
                        | Module::DriverUpdater
                        | Module::PrivacyCleaner
                        | Module::MaintenanceCenter
                        | Module::DuplicateFinder
                        | Module::NetworkDiagnostics
                        | Module::CrashMonitor
                        | Module::BatteryPower
                        | Module::RegistryCleaner
                )
            );
        }
    }

    #[test]
    fn junk_cleaner_is_planned_on_mobile() {
        assert_eq!(
            Module::JunkCleaner.availability(Platform::Android),
            Availability::Planned
        );
        assert_eq!(
            Module::JunkCleaner.availability(Platform::Ios),
            Availability::Planned
        );
    }
}
