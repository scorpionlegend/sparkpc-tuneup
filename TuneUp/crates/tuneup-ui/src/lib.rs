//! Binds the Slint UI (in `/ui`) to core and platform data.

slint::include_modules!();

mod scan_ui;
mod cleaner_ui;
mod perf_ui;
mod startup_ui;
mod disk_ui;
mod software_ui;
mod drivers_ui;
mod battery_ui;
mod crashes_ui;
mod duplicates_ui;
mod maintenance_ui;
mod network_ui;
mod privacy_ui;
mod registry_ui;
mod settings_ui;

pub use maintenance_ui::run_scheduled_maintenance;
pub use settings_ui::install_pending_update;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use tuneup_core::{
    Availability, BatteryInfo, BatteryStatus, ChargeState, Module, Platform, SystemSnapshot,
};
use tuneup_platform::{format_bytes, format_duration};

/// Append one entry to the unified action log shown in Maintenance.
/// Opens the shared database briefly; failures are ignored (logging must
/// never break the action itself).
pub(crate) fn append_action_log(kind: &str, title: &str, detail: &str, success: bool) {
    let Some(dir) = tuneup_platform::data_dir() else {
        return;
    };
    let Ok(storage) = tuneup_storage::Storage::open(&dir.join("tuneup.sqlite3")) else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let _ = storage.log_action(now, kind, title, detail, success);
}

fn availability_code(a: Availability) -> i32 {
    match a {
        Availability::Implemented => 0,
        Availability::Planned => 1,
        Availability::GuidanceOnly => 2,
        Availability::NotApplicable => 3,
    }
}

/// Sidebar entries: a small set of hubs, AVG TuneUp style. Each hub groups
/// related tools that are selected with sub-tabs inside the page.
fn nav_items() -> Vec<NavItem> {
    let hubs = [
        ("dashboard", "Dashboard", "Device overview and scan results"),
        ("junk-cleaner", "Clean junk", "Junk files, registry and privacy traces"),
        ("software", "Manage programs", "Programs, updates and startup entries"),
        ("disk-analyzer", "Optimize disks", "Disk usage and performance monitoring"),
        ("duplicates", "Manage data", "Duplicate files and the maintenance log"),
        ("drivers", "Driver updates", "Signed driver updates for your hardware"),
        ("network", "System", "Network checks, crash history and battery"),
    ];
    hubs.iter()
        .map(|(id, title, summary)| NavItem {
            id: (*id).into(),
            title: (*title).into(),
            initial: title.chars().next().map(String::from).unwrap_or_default().into(),
            summary: (*summary).into(),
            note: "".into(),
            availability: 0,
        })
        .collect()
}

/// Every module in its canonical order; used for "not available on this
/// platform" placeholder pages.
fn modules(platform: Platform) -> Vec<NavItem> {
    Module::ALL
        .iter()
        .map(|m| NavItem {
            id: m.id().into(),
            title: m.title().into(),
            initial: m.title().chars().next().map(String::from).unwrap_or_default().into(),
            summary: m.summary().into(),
            note: m.platform_note(platform).unwrap_or_default().into(),
            availability: availability_code(m.availability(platform)),
        })
        .collect()
}

fn metric(label: &str, value: impl Into<SharedString>) -> Metric {
    Metric { label: label.into(), value: value.into() }
}

fn rows(items: Vec<Metric>) -> ModelRc<Metric> {
    ModelRc::new(VecModel::from(items))
}

fn or_unknown(v: &Option<String>) -> String {
    v.clone().unwrap_or_else(|| "Not reported".into())
}

fn battery_state(s: ChargeState) -> &'static str {
    match s {
        ChargeState::Charging => "Charging",
        ChargeState::Discharging => "On battery",
        ChargeState::Full => "Fully charged",
        ChargeState::Idle => "Not charging",
        ChargeState::Unknown => "Unknown",
    }
}

fn battery_rows(b: &BatteryInfo) -> Vec<Metric> {
    let mut r = vec![metric("State", battery_state(b.state))];
    if let Some(t) = b.time_to_empty_secs.filter(|_| b.state == ChargeState::Discharging) {
        r.push(metric("Time remaining", format_duration(t)));
    }
    if let Some(t) = b.time_to_full_secs.filter(|_| b.state == ChargeState::Charging) {
        r.push(metric("Time to full", format_duration(t)));
    }
    r.push(metric(
        "Capacity health",
        b.health_percent.map_or("Not reported".into(), |h| format!("{h:.0}% of design capacity")),
    ));
    if let Some(c) = b.cycle_count {
        r.push(metric("Charge cycles", c.to_string()));
    }
    r
}

/// Maps measured data to display data. Pure, so it can be tested without a window.
pub fn dashboard_data(s: &SystemSnapshot) -> DashboardData {
    let unknown = -1.0_f32;

    let mut cpu_rows = vec![metric("Model", or_unknown(&s.cpu.brand))];
    cpu_rows.push(metric(
        "Cores",
        match s.cpu.physical_cores {
            Some(p) => format!("{p} physical, {} logical", s.cpu.logical_cores),
            None => format!("{} logical", s.cpu.logical_cores),
        },
    ));
    if let Some(f) = s.cpu.frequency_mhz {
        cpu_rows.push(metric("Frequency", format!("{:.2} GHz", f as f64 / 1000.0)));
    }

    let m = &s.memory;
    let mut mem_rows = vec![
        metric("Used", format!("{} of {}", format_bytes(m.used_bytes), format_bytes(m.total_bytes))),
        metric("Available", format_bytes(m.available_bytes)),
    ];
    if m.swap_total_bytes > 0 {
        mem_rows.push(metric(
            "Swap / page file",
            format!("{} of {}", format_bytes(m.swap_used_bytes), format_bytes(m.swap_total_bytes)),
        ));
    }

    let disks: Vec<DiskRow> = s
        .disks
        .iter()
        .map(|d| {
            let label = if d.name.is_empty() { &d.mount_point } else { &d.name };
            let kind = if d.removable { ", removable" } else { "" };
            DiskRow {
                title: format!("{} ({})", label, d.mount_point).into(),
                detail: format!(
                    "{} free of {} · {}{}",
                    format_bytes(d.available_bytes),
                    format_bytes(d.total_bytes),
                    if d.file_system.is_empty() { "unknown file system" } else { &d.file_system },
                    kind
                )
                .into(),
                percent: d.used_percent().unwrap_or(0.0),
            }
        })
        .collect();

    let os = &s.os;
    let os_rows = vec![
        metric("Operating system", os.version.clone().or_else(|| os.name.clone()).unwrap_or_else(|| "Not reported".into())),
        metric("Kernel", or_unknown(&os.kernel)),
        metric("Device name", or_unknown(&os.host_name)),
        metric("Architecture", os.arch.clone()),
        metric("Uptime", format_duration(os.uptime_secs)),
    ];

    let (battery_kind, battery_percent, battery_rows) = match &s.battery {
        BatteryStatus::Present(list) => {
            let first = &list[0];
            let mut r = battery_rows(first);
            if list.len() > 1 {
                r.push(metric("Batteries", format!("{} detected, showing the first", list.len())));
            }
            (0, first.charge_percent, r)
        }
        BatteryStatus::NoBattery => (1, unknown, vec![]),
        BatteryStatus::Unsupported => (2, unknown, vec![]),
    };

    DashboardData {
        loaded: true,
        os_rows: rows(os_rows),
        cpu_percent: s.cpu.usage_percent.unwrap_or(unknown),
        cpu_rows: rows(cpu_rows),
        memory_percent: m.used_percent().unwrap_or(unknown),
        memory_rows: rows(mem_rows),
        disks: ModelRc::new(VecModel::from(disks)),
        battery_kind,
        battery_percent,
        battery_rows: rows(battery_rows),
    }
}

/// Reads the system on a worker thread (CPU sampling takes ~200 ms) and updates the window.
fn refresh(window: &MainWindow) {
    window.set_refreshing(true);
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let snap = tuneup_platform::snapshot();
        let _ = weak.upgrade_in_event_loop(move |w| {
            w.set_dashboard(dashboard_data(&snap));
            w.set_refreshing(false);
        });
    });
}

/// Builds the main window and starts the first system reading.
pub fn create_main_window() -> Result<MainWindow, slint::PlatformError> {
    let window = MainWindow::new()?;
    let platform = Platform::current();

    window.set_nav_items(ModelRc::new(VecModel::from(nav_items())));
    window.set_modules(ModelRc::new(VecModel::from(modules(platform))));
    window.set_is_mobile_platform(platform.is_mobile());
    window.set_drivers_supported(matches!(platform, Platform::Windows | Platform::Linux));
    window.set_drivers_online_supported(matches!(platform, Platform::Windows));
    window.set_privacy_supported(matches!(
        platform,
        Platform::Windows | Platform::Linux | Platform::MacOs
    ));
    window.set_maintenance_supported(matches!(
        platform,
        Platform::Windows | Platform::Linux | Platform::MacOs
    ));
    window.set_duplicates_supported(matches!(
        platform,
        Platform::Windows | Platform::Linux | Platform::MacOs
    ));
    window.set_network_supported(matches!(
        platform,
        Platform::Windows | Platform::Linux | Platform::MacOs
    ));
    window.set_crashes_supported(matches!(
        platform,
        Platform::Windows | Platform::Linux | Platform::MacOs
    ));
    window.set_battery_supported(matches!(
        platform,
        Platform::Windows | Platform::Linux | Platform::MacOs
    ));
    window.set_software_online_supported(matches!(platform, Platform::Windows));
    window.set_registry_supported(matches!(platform, Platform::Windows));
    window.set_cleaner_shortcuts_supported(matches!(
        platform,
        Platform::Windows | Platform::Linux
    ));
    window.set_app_version(env!("CARGO_PKG_VERSION").into());

    let weak = window.as_weak();
    window.on_refresh(move || {
        if let Some(w) = weak.upgrade() {
            refresh(&w);
        }
    });
    refresh(&window);
    // Keep the storage handle alive for the lifetime of the window's callbacks.
    let _ = scan_ui::init(&window);
    let _ = cleaner_ui::init(&window);
    let _ = perf_ui::init_perf(&window);
    let _ = startup_ui::init_startup(&window);
    let _ = disk_ui::init_disk(&window);
    let _ = software_ui::init_software(&window);
    let _ = drivers_ui::init_drivers(&window);
    let _ = privacy_ui::init_privacy(&window);
    let _ = maintenance_ui::init_maintenance(&window);
    let _ = duplicates_ui::init_duplicates(&window);
    let _ = network_ui::init_network(&window);
    let _ = crashes_ui::init_crashes(&window);
    let _ = battery_ui::init_battery(&window);
    let _ = registry_ui::init_registry(&window);
    let _ = settings_ui::init_settings(&window);
    // Populate the Startup Manager list up front so its toggles are visible
    // as soon as the user opens that page.
    window.invoke_refresh_startup();
    // Take a first Performance sample up front so that page isn't empty
    // ("Not reported") the first time it is opened.
    window.invoke_refresh_perf();
    // Populate the Software list up front, like Startup Manager.
    window.invoke_refresh_software();
    // Scan devices up front so the Drivers page isn't empty (online
    // driver check is left to the user: it queries Windows Update).
    window.invoke_refresh_drivers();
    // Scan privacy traces up front (counts/sizes only, nothing deleted).
    window.invoke_scan_privacy();
    // Load recent crashes up front (read-only log query).
    window.invoke_refresh_crashes();
    // Load battery details up front.
    window.invoke_refresh_battery();
    // Scan the registry up front (read-only; nothing is deleted).
    window.invoke_scan_registry();

    // Sidebar collapse preference: save on change, restore on launch.
    {
        let weak = window.as_weak();
        window.on_sidebar_preference_changed(move || {
            let Some(w) = weak.upgrade() else { return };
            if let Some(dir) = tuneup_platform::data_dir() {
                if let Ok(storage) = tuneup_storage::Storage::open(&dir.join("tuneup.sqlite3")) {
                    let _ = storage.set_setting(
                        "sidebar_collapsed",
                        if w.get_sidebar_collapsed() { "1" } else { "0" },
                    );
                    let _ = storage.set_setting(
                        "sidebar_manual",
                        if w.get_sidebar_manual() { "1" } else { "0" },
                    );
                }
            }
        });
        if let Some(dir) = tuneup_platform::data_dir() {
            if let Ok(storage) = tuneup_storage::Storage::open(&dir.join("tuneup.sqlite3")) {
                if let Ok(Some(v)) = storage.setting("sidebar_collapsed") {
                    window.set_sidebar_collapsed(v == "1");
                }
                if let Ok(Some(v)) = storage.setting("sidebar_manual") {
                    window.set_sidebar_manual(v == "1");
                }
            }
        }
    }
    // Scan for broken shortcuts up front (read-only).
    if matches!(platform, Platform::Windows | Platform::Linux) {
        window.invoke_scan_shortcuts();
    }
    Ok(window)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;
    use tuneup_core::{CpuInfo, DiskInfo, MemoryInfo, OsInfo};

    fn snap(battery: BatteryStatus) -> SystemSnapshot {
        SystemSnapshot {
            os: OsInfo { arch: "x86_64".into(), ..Default::default() },
            cpu: CpuInfo { logical_cores: 4, usage_percent: None, ..Default::default() },
            memory: MemoryInfo { total_bytes: 1000, used_bytes: 250, available_bytes: 750, ..Default::default() },
            disks: vec![DiskInfo {
                name: "C:".into(),
                mount_point: "C:\\".into(),
                total_bytes: 200,
                available_bytes: 50,
                ..Default::default()
            }],
            battery,
        }
    }

    #[test]
    fn unreported_values_are_not_fabricated() {
        let d = dashboard_data(&snap(BatteryStatus::NoBattery));
        assert!(d.cpu_percent < 0.0);
        assert_eq!(d.battery_kind, 1);
        assert_eq!(d.battery_rows.row_count(), 0);
        assert_eq!(d.memory_percent, 25.0);
        assert_eq!(d.disks.row_data(0).unwrap().percent, 75.0);
    }

    #[test]
    fn battery_present_maps_fields() {
        let b = BatteryInfo {
            charge_percent: 80.0,
            state: ChargeState::Discharging,
            health_percent: None,
            cycle_count: Some(12),
            time_to_empty_secs: Some(7200),
            time_to_full_secs: None,
            ..Default::default()
        };
        let d = dashboard_data(&snap(BatteryStatus::Present(vec![b])));
        assert_eq!(d.battery_kind, 0);
        assert_eq!(d.battery_percent, 80.0);
        let labels: Vec<String> = d.battery_rows.iter().map(|m| m.label.to_string()).collect();
        assert!(labels.contains(&"Time remaining".to_string()));
        assert!(labels.contains(&"Charge cycles".to_string()));
    }
}
