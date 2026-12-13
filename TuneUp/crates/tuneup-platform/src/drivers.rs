//! Driver/device discovery and (Windows) online driver updates.
//!
//! Devices are enumerated with pnputil (Windows) or sysfs (Linux).
//! Online driver updates come from the Windows Update Agent API —
//! Microsoft's signed driver catalog matched to this machine's hardware.
//! Nothing is downloaded from third-party websites.

#[cfg(any(target_os = "windows", test))]
use std::collections::{HashMap, HashSet};

use tuneup_core::{DriverDevice, DriverUpdateOffer};

/// List connected devices and the driver package each one uses.
pub fn discover_driver_devices() -> Result<Vec<DriverDevice>, String> {
    #[cfg(target_os = "windows")]
    {
        windows_devices()
    }
    #[cfg(target_os = "linux")]
    {
        Ok(linux_devices())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Ok(Vec::new())
    }
}

/// Search Windows Update online for driver updates applicable to this
/// machine that are not yet installed. Windows-only.
pub fn search_driver_updates() -> Result<Vec<DriverUpdateOffer>, String> {
    #[cfg(target_os = "windows")]
    {
        windows_search_updates()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Online driver updates are only available on Windows in this version.".to_string())
    }
}

/// Install the given driver updates (by Windows Update identity) through
/// the Windows Update Agent, elevated. Returns a human-readable outcome.
/// Windows-only.
pub fn install_driver_updates(updates: &[(String, i64)]) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        windows_install_updates(updates)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = updates;
        Err("Driver installation is only available on Windows in this version.".to_string())
    }
}

// ---------------------------------------------------------------------------
// Parsing helpers (labelled-block formats from pnputil; unit-tested with
// captured output, so they are compiled on every platform).
// ---------------------------------------------------------------------------

/// Parse pnputil-style output into blocks of (label, value) pairs,
/// separated by blank lines.
#[cfg(any(target_os = "windows", test))]
fn parse_labelled_blocks(text: &str) -> Vec<Vec<(String, String)>> {
    let mut blocks = Vec::new();
    let mut current: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
            continue;
        }
        if let Some((label, value)) = line.split_once(':') {
            current.push((label.trim().to_string(), value.trim().to_string()));
        }
    }
    if !current.is_empty() {
        blocks.push(current);
    }
    blocks
}

#[cfg(any(target_os = "windows", test))]
fn block_value<'a>(block: &'a [(String, String)], label: &str) -> &'a str {
    block
        .iter()
        .find(|(k, _)| k == label)
        .map(|(_, v)| v.as_str())
        .unwrap_or("")
}

/// "Published Name" -> "Driver Version" map from `pnputil /enum-drivers`.
#[cfg(any(target_os = "windows", test))]
fn parse_driver_packages(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for block in parse_labelled_blocks(text) {
        let published = block_value(&block, "Published Name");
        let version = block_value(&block, "Driver Version");
        if !published.is_empty() && !version.is_empty() {
            map.insert(published.to_lowercase(), version.to_string());
        }
    }
    map
}

/// Parse `pnputil /enum-devices` output, joined with driver-package
/// versions. Devices in `problem_ids` get status "Problem".
#[cfg(any(target_os = "windows", test))]
fn parse_devices(
    text: &str,
    packages: &HashMap<String, String>,
    problem_ids: &HashSet<String>,
) -> Vec<DriverDevice> {
    let mut out = Vec::new();
    for block in parse_labelled_blocks(text) {
        let id = block_value(&block, "Instance ID");
        let name = block_value(&block, "Device Description");
        if id.is_empty() && name.is_empty() {
            continue;
        }
        let driver_package = block_value(&block, "Driver Name").to_string();
        let driver_version = packages
            .get(&driver_package.to_lowercase())
            .cloned()
            .unwrap_or_default();
        let mut status = block_value(&block, "Status").to_string();
        if problem_ids.contains(&id.to_lowercase()) {
            status = "Problem".to_string();
        }
        out.push(DriverDevice {
            id: id.to_string(),
            name: name.to_string(),
            class_name: block_value(&block, "Class Name").to_string(),
            manufacturer: block_value(&block, "Manufacturer Name").to_string(),
            status,
            driver_package,
            driver_version,
        });
    }
    out
}

/// Extract (date, version) from a Windows Update title when present, e.g.
/// "Intel - System - 4/12/2017 12:00:00 AM - 14.28.47.630"
/// -> ("4/12/2017", "14.28.47.630"). Best effort; empty when absent.
#[cfg(any(target_os = "windows", test))]
fn parse_update_title(title: &str) -> (String, String) {
    let segments: Vec<&str> = title.split(" - ").collect();
    for (i, seg) in segments.iter().enumerate().skip(2) {
        if seg.contains('/') {
            let date = seg.split_whitespace().next().unwrap_or("").to_string();
            let version = segments.get(i + 1).map(|s| s.trim().to_string()).unwrap_or_default();
            return (date, version);
        }
    }
    (String::new(), String::new())
}

/// Escape a string for a PowerShell single-quoted literal.
#[cfg(any(target_os = "windows", test))]
fn ps_single_quote(value: &str) -> String {
    value.replace('\'', "''")
}

/// Build the elevated install script. Pure text generation (unit-tested);
/// `updates` must already be validated by the caller.
#[cfg(any(target_os = "windows", test))]
fn build_install_script(updates: &[(String, i64)]) -> String {
    let targets = updates
        .iter()
        .map(|(id, rev)| format!("@{{Id='{}';Rev={}}}", ps_single_quote(id), rev))
        .collect::<Vec<_>>()
        .join(",");
    const TEMPLATE: &str = r#"$ErrorActionPreference = 'Stop'
$targets = @(__TARGETS__)
$s = New-Object -ComObject Microsoft.Update.Searcher
$s.ServerSelection = 2
$r = $s.Search("IsInstalled=0 and IsHidden=0 and Type='Driver'")
$sel = New-Object -ComObject Microsoft.Update.UpdateColl
foreach ($u in $r.Updates) {
    foreach ($t in $targets) {
        if ($u.Identity.UpdateID -eq $t.Id -and [int]$u.Identity.RevisionNumber -eq [int]$t.Rev) {
            $sel.Add($u)
        }
    }
}
if ($sel.Count -eq 0) { exit 2 }
$d = New-Object -ComObject Microsoft.Update.Downloader
$d.Updates = $sel
$dr = $d.Download()
if ($dr.ResultCode -ne 2 -and $dr.ResultCode -ne 3) { exit 30 }
$i = New-Object -ComObject Microsoft.Update.Installer
$i.Updates = $sel
$ir = $i.Install()
exit (10 + [int]$ir.ResultCode)
"#;
    TEMPLATE.replace("__TARGETS__", &targets)
}

#[cfg(any(target_os = "windows", test))]
fn build_elevated_command(script_path: &std::path::Path) -> String {
    format!(
        "try {{ $p = Start-Process powershell -Verb RunAs -Wait -PassThru -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','{}'; $code = $p.ExitCode; if ($null -eq $code) {{ exit 21 }}; exit $code }} catch {{ exit 20 }}",
        ps_single_quote(&script_path.to_string_lossy())
    )
}

#[cfg(any(target_os = "windows", test))]
fn valid_update_id(id: &str) -> bool {
    id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

// ---------------------------------------------------------------------------
// Windows implementation.
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
fn run_pnputil(args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("pnputil")
        .args(args)
        .output()
        .map_err(|e| format!("Could not run pnputil: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim().lines().next().unwrap_or("unknown error");
        return Err(format!("pnputil {} failed: {detail}", args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(target_os = "windows")]
fn windows_devices() -> Result<Vec<DriverDevice>, String> {
    let packages = parse_driver_packages(&run_pnputil(&["/enum-drivers"])?);
    let connected = run_pnputil(&["/enum-devices", "/connected"])?;
    let problems = run_pnputil(&["/enum-devices", "/problem"]).unwrap_or_default();
    let problem_ids: HashSet<String> = parse_labelled_blocks(&problems)
        .iter()
        .map(|b| block_value(b, "Instance ID").to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let mut devices = parse_devices(&connected, &packages, &problem_ids);
    devices.sort_by(|a, b| {
        a.class_name
            .to_lowercase()
            .cmp(&b.class_name.to_lowercase())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(devices)
}

#[cfg(target_os = "windows")]
const UPDATE_SEARCH_SCRIPT: &str = r#"
$s = New-Object -ComObject Microsoft.Update.Searcher
$s.ServerSelection = 2
$r = $s.Search("IsInstalled=0 and IsHidden=0 and Type='Driver'")
if ($r.ResultCode -ne 2 -and $r.ResultCode -ne 3) {
    Write-Error ("Windows Update search failed with result code " + $r.ResultCode)
    exit 3
}
$out = @()
for ($i = 0; $i -lt $r.Updates.Count; $i++) {
    $u = $r.Updates.Item($i)
    $out += [pscustomobject]@{
        Title = [string]$u.Title
        UpdateId = [string]$u.Identity.UpdateID
        Revision = [int64]$u.Identity.RevisionNumber
        Manufacturer = [string]$u.DriverManufacturer
        Model = [string]$u.DriverModel
        VerDate = [string]$u.DriverVerDate
        Class = [string]$u.DriverClass
    }
}
ConvertTo-Json -InputObject @($out) -Compress
"#;

#[cfg(target_os = "windows")]
fn windows_search_updates() -> Result<Vec<DriverUpdateOffer>, String> {
    let output = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            UPDATE_SEARCH_SCRIPT,
        ])
        .output()
        .map_err(|e| format!("Could not run the Windows Update search: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim().lines().next().unwrap_or("unknown error");
        return Err(format!("Windows Update search failed: {detail}"));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let Some(start) = stdout.find('[') else {
        return Ok(Vec::new());
    };
    let value: serde_json::Value = serde_json::from_str(&stdout[start..])
        .map_err(|e| format!("Could not read the Windows Update reply: {e}"))?;
    let Some(items) = value.as_array() else {
        return Ok(Vec::new());
    };
    let mut offers = Vec::new();
    for item in items {
        let get = |key: &str| {
            item.get(key)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let title = get("Title");
        if title.is_empty() {
            continue;
        }
        let revision = item.get("Revision").and_then(|v| v.as_i64()).unwrap_or(0);
        let ver_date_raw = get("VerDate");
        let date_from_prop = ver_date_raw
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string();
        let (title_date, title_version) = parse_update_title(&title);
        offers.push(DriverUpdateOffer {
            id: get("UpdateId"),
            revision,
            title,
            manufacturer: get("Manufacturer"),
            model: get("Model"),
            class_name: get("Class"),
            version: title_version,
            date: if date_from_prop.is_empty() {
                title_date
            } else {
                date_from_prop
            },
        });
    }
    offers.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    Ok(offers)
}

#[cfg(target_os = "windows")]
fn windows_install_updates(updates: &[(String, i64)]) -> Result<String, String> {
    if updates.is_empty() {
        return Err("No driver update was selected.".to_string());
    }
    for (id, revision) in updates {
        if !valid_update_id(id) || *revision < 0 {
            return Err(format!("Invalid driver update selection ({id})."));
        }
    }

    let script_path = std::env::temp_dir().join(format!(
        "tuneup-driver-install-{}.ps1",
        std::process::id()
    ));
    std::fs::write(&script_path, build_install_script(updates))
        .map_err(|e| format!("Could not prepare the installer script: {e}"))?;

    let outer = build_elevated_command(&script_path);
    let result = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &outer,
        ])
        .status();
    let _ = std::fs::remove_file(&script_path);

    let code = result
        .map_err(|e| format!("Could not start the elevated installer: {e}"))?
        .code()
        .unwrap_or(-1);
    // Exit codes from the script: 10 + WUA OperationResultCode
    // (2 = Succeeded, 3 = SucceededWithErrors, 4 = Failed, 5 = Aborted).
    match code {
        12 => Ok("Windows Update reported the driver update installed successfully.".to_string()),
        13 => Ok("Windows Update installed the driver with errors. Check the device in Device Manager.".to_string()),
        2 => Err("That driver update is no longer offered (it may already be installed).".to_string()),
        20 | 21 => Err("The elevated installer did not start. If Windows showed a security prompt, it may have been declined.".to_string()),
        30 => Err("Windows Update could not download the driver package.".to_string()),
        14 | 15 => Err("Windows Update reported the installation failed. Try again, or open Windows Update settings.".to_string()),
        _ => Err(format!("Windows Update installer returned an unexpected result ({code}).")),
    }
}

// ---------------------------------------------------------------------------
// Linux implementation: sysfs PCI/USB devices + bound kernel module.
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn sysfs_read(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).map_or_else(
        |_| String::new(),
        |s| s.trim().to_string(),
    )
}

#[cfg(any(target_os = "linux", test))]
fn pci_class_name(major: u32) -> &'static str {
    match major {
        0x01 => "Mass storage",
        0x02 => "Network",
        0x03 => "Display",
        0x04 => "Multimedia",
        0x05 => "Memory",
        0x06 => "Bridge",
        0x07 => "Communication",
        0x08 => "System peripheral",
        0x09 => "Input",
        0x0a => "Docking station",
        0x0b => "Processor",
        0x0c => "Serial bus",
        0x0d => "Wireless",
        0x0e => "Intelligent controller",
        0x10 => "Encryption",
        0x11 => "Signal processing",
        0x12 => "Processing accelerators",
        0x13 => "Instrumentation",
        _ => "PCI device",
    }
}

#[cfg(target_os = "linux")]
fn module_version(driver: &str) -> String {
    if driver.is_empty() {
        return String::new();
    }
    sysfs_read(&std::path::Path::new(&format!("/sys/module/{driver}")).join("version"))
}

#[cfg(target_os = "linux")]
fn bound_driver(device_dir: &std::path::Path) -> (String, String) {
    match std::fs::read_link(device_dir.join("driver")) {
        Ok(target) => {
            let name = target
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let status = if name.is_empty() {
                "Unbound".to_string()
            } else {
                "Bound".to_string()
            };
            (name, status)
        }
        Err(_) => (String::new(), "Unbound".to_string()),
    }
}

#[cfg(target_os = "linux")]
fn linux_devices() -> Vec<DriverDevice> {
    use std::path::Path;

    let mut out = Vec::new();

    // PCI devices.
    if let Ok(read) = std::fs::read_dir("/sys/bus/pci/devices") {
        for entry in read.flatten() {
            let dir = entry.path();
            let vendor = sysfs_read(&dir.join("vendor"));
            let device = sysfs_read(&dir.join("device"));
            let class_raw = sysfs_read(&dir.join("class"));
            let major = u32::from_str_radix(class_raw.trim_start_matches("0x"), 16)
                .map(|v| v >> 16)
                .unwrap_or(0);
            let (driver, status) = bound_driver(&dir);
            let name = if vendor.is_empty() || device.is_empty() {
                dir.file_name()
                    .map(|n| format!("PCI device {}", n.to_string_lossy()))
                    .unwrap_or_else(|| "PCI device".to_string())
            } else {
                format!("PCI device {}:{}", vendor.trim_start_matches("0x"), device.trim_start_matches("0x"))
            };
            out.push(DriverDevice {
                id: dir.to_string_lossy().to_string(),
                name,
                class_name: pci_class_name(major).to_string(),
                manufacturer: String::new(),
                status,
                driver_package: driver.clone(),
                driver_version: module_version(&driver),
            });
        }
    }

    // USB devices (skip hubs and interface entries).
    if let Ok(read) = std::fs::read_dir("/sys/bus/usb/devices") {
        for entry in read.flatten() {
            let dir: &Path = &entry.path();
            let product = sysfs_read(&dir.join("product"));
            if product.is_empty() || sysfs_read(&dir.join("bDeviceClass")) == "09" {
                continue;
            }
            let (driver, status) = bound_driver(dir);
            out.push(DriverDevice {
                id: dir.to_string_lossy().to_string(),
                name: product,
                class_name: "USB".to_string(),
                manufacturer: sysfs_read(&dir.join("manufacturer")),
                status,
                driver_package: driver.clone(),
                driver_version: module_version(&driver),
            });
        }
    }

    out.sort_by(|a, b| {
        a.class_name
            .to_lowercase()
            .cmp(&b.class_name.to_lowercase())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_DRIVERS: &str = "Microsoft PnP Utility\n\nPublished Name:     oem48.inf\nOriginal Name:      rzdev.inf\nProvider Name:      Razer Inc\nClass Name:         HIDClass\nDriver Version:     08/14/2024 1.52.831.832\nSigner Name:        Microsoft Windows Hardware Compatibility Publisher\n\nPublished Name:     oem21.inf\nOriginal Name:      heci.inf\nProvider Name:      Intel\nDriver Version:     10/03/2017 11.7.0.1045\n";

    const SAMPLE_DEVICES: &str = "Microsoft PnP Utility\n\nInstance ID:                USB\\VID_1532&PID_0099&MI_02\\6&37dd8375&0&0002\nDevice Description:         Razer Basilisk V3\nClass Name:                 HIDClass\nClass GUID:                 {745a17a0-74d3-11d0-b6fe-00a0c90f57da}\nManufacturer Name:          Razer Inc\nStatus:                     Started\nDriver Name:                oem48.inf\n\nInstance ID:                ACPI\\PNP0C02\\0\nDevice Description:         Motherboard resources\nClass Name:                 System\nManufacturer Name:          (Standard system devices)\nStatus:                     Stopped\nDriver Name:                machine.inf\n";

    #[test]
    fn parses_pnputil_drivers_and_devices() {
        let packages = parse_driver_packages(SAMPLE_DRIVERS);
        assert_eq!(
            packages.get("oem48.inf").map(|s| s.as_str()),
            Some("08/14/2024 1.52.831.832")
        );

        let problems: HashSet<String> = HashSet::new();
        let devices = parse_devices(SAMPLE_DEVICES, &packages, &problems);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].name, "Razer Basilisk V3");
        assert_eq!(devices[0].class_name, "HIDClass");
        assert_eq!(devices[0].manufacturer, "Razer Inc");
        assert_eq!(devices[0].status, "Started");
        assert_eq!(devices[0].driver_package, "oem48.inf");
        assert_eq!(devices[0].driver_version, "08/14/2024 1.52.831.832");
        assert_eq!(devices[1].status, "Stopped");
        assert_eq!(devices[1].driver_version, "");
    }

    #[test]
    fn problem_devices_are_flagged() {
        let packages = HashMap::new();
        let mut problems = HashSet::new();
        problems.insert("usb\\vid_1532&pid_0099&mi_02\\6&37dd8375&0&0002".to_string());
        let devices = parse_devices(SAMPLE_DEVICES, &packages, &problems);
        assert_eq!(devices[0].status, "Problem");
        assert_eq!(devices[1].status, "Stopped");
    }

    #[test]
    fn parses_update_titles() {
        assert_eq!(
            parse_update_title("Intel - System - 4/12/2017 12:00:00 AM - 14.28.47.630"),
            ("4/12/2017".to_string(), "14.28.47.630".to_string())
        );
        assert_eq!(
            parse_update_title("Realtek - LAN - Realtek PCIe GBE Family Controller"),
            (String::new(), String::new())
        );
    }

    #[test]
    fn install_script_contains_targets_and_validates_ids() {
        let script = build_install_script(&[(
            "a226903b-7e47-4e3e-8851-08e0119b768f".to_string(),
            1,
        )]);
        assert!(script.contains("Microsoft.Update.UpdateColl"));
        assert!(script.contains("a226903b-7e47-4e3e-8851-08e0119b768f"));
        assert!(valid_update_id("a226903b-7e47-4e3e-8851-08e0119b768f"));
        assert!(!valid_update_id("not-a-guid'; exit 1; '"));
        assert_eq!(ps_single_quote("a'b"), "a''b");
        let elevated = build_elevated_command(std::path::Path::new("C:\\Temp\\a b\\install.ps1"));
        assert!(elevated.contains("Start-Process powershell -Verb RunAs"));
        assert!(elevated.contains("C:\\Temp\\a b\\install.ps1"));
    }

    #[test]
    fn pci_classes_are_named() {
        assert_eq!(pci_class_name(0x03), "Display");
        assert_eq!(pci_class_name(0x02), "Network");
        assert_eq!(pci_class_name(0xff), "PCI device");
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "live pnputil enumeration of this machine"]
    fn live_windows_devices() {
        let devices = discover_driver_devices().expect("pnputil enumeration");
        assert!(!devices.is_empty());
        println!("first device: {devices:?}", devices = &devices[0]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "live Windows Update search (network)"]
    fn live_online_search() {
        let offers = search_driver_updates().expect("Windows Update search");
        for offer in &offers {
            println!("offer: {} ({})", offer.title, offer.id);
        }
    }
}
