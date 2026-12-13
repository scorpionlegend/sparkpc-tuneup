//! Platform-specific startup entry discovery and enable/disable operations.

use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::path::Path;

use tuneup_core::{
    StartupChange, StartupEntry, StartupImpact, StartupLocation,
};

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
fn change(entry_id: &str, error: Option<String>) -> StartupChange {
    StartupChange {
        entry_id: entry_id.to_string(),
        success: error.is_none(),
        error,
    }
}

#[cfg(target_os = "windows")]
use winreg::HKEY;
#[cfg(target_os = "windows")]
use winreg::RegKey;
#[cfg(target_os = "windows")]
use winreg::enums::*;

/// Discover all startup entries on this platform.
pub fn discover_startup_entries() -> Vec<StartupEntry> {
    let mut entries = Vec::new();
    #[cfg(target_os = "windows")]
    entries.extend(windows_entries());
    #[cfg(target_os = "linux")]
    entries.extend(linux_entries());
    #[cfg(target_os = "macos")]
    entries.extend(macos_entries());
    entries
}

/// Enable or disable a startup entry. Returns per-entry results.
pub fn set_startup_enabled(entry_id: &str, enabled: bool) -> Vec<StartupChange> {
    let mut changes = Vec::new();
    #[cfg(target_os = "windows")]
    {
        changes.extend(windows_set_enabled(entry_id, enabled));
    }
    #[cfg(target_os = "linux")]
    {
        changes.extend(linux_set_enabled(entry_id, enabled));
    }
    #[cfg(target_os = "macos")]
    {
        changes.extend(macos_set_enabled(entry_id, enabled));
    }
    if changes.is_empty() {
        changes.push(StartupChange {
            entry_id: entry_id.to_string(),
            success: false,
            error: Some("Startup management is not implemented on this platform.".into()),
        });
    }
    changes
}

/// Restore a previously managed entry to its prior enabled state.
pub fn restore_startup(entry_id: &str) -> Vec<StartupChange> {
    // Tune Up does not persist previous states across sessions in this phase;
    // restore is offered only within the current session via `previous_enabled`.
    vec![StartupChange {
        entry_id: entry_id.to_string(),
        success: false,
        error: Some(
            "Cross-session restore is not yet implemented. Disable/re-enable manually."
                .into(),
        ),
    }]
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
fn windows_entries() -> Vec<StartupEntry> {
    use winreg::RegKey;

    let mut out = Vec::new();
    let hives: Vec<(HKEY, &'static str, StartupLocation)> = vec![
        (HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Run", StartupLocation::RegistryRun),
        (HKEY_LOCAL_MACHINE, r"Software\Microsoft\Windows\CurrentVersion\Run", StartupLocation::RegistryRunAllUsers),
        (HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\RunOnce", StartupLocation::RegistryRun),
    ];
    for (hkey, path, location) in hives {
        if let Ok(key) = RegKey::predef(hkey).open_subkey(path) {
            for item in key.enum_keys().flatten() {
                if let Ok(value) = key.get_value::<String, _>(&item) {
                    out.push(StartupEntry {
                        id: format!("winreg:{path}:{item}"),
                        name: item.clone(),
                        command: parse_command(&value),
                        args: parse_args(&value),
                        location,
                        enabled: true,
                        impact: StartupImpact::Low,
                        managed_by_tuneup: false,
                        previous_enabled: None,
                    });
                }
            }
        }
    }
    // Startup folder shortcuts.
    if let Ok(appdata) = std::env::var("APPDATA") {
        let folder = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup");
        if let Ok(entries) = std::fs::read_dir(&folder) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().map_or(false, |e| e == "lnk") {
                    out.push(StartupEntry {
                        id: format!("startup-folder:{}", path.display()),
                        name: path.file_stem().map_or_else(
                            || "Startup item".into(),
                            |s| s.to_string_lossy().to_string(),
                        ),
                        command: path.to_string_lossy().to_string(),
                        args: String::new(),
                        location: StartupLocation::StartupFolder,
                        enabled: true,
                        impact: StartupImpact::Low,
                        managed_by_tuneup: false,
                        previous_enabled: None,
                    });
                }
            }
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn windows_set_enabled(entry_id: &str, enabled: bool) -> Vec<StartupChange> {
    // Startup folder entries point at a .lnk file; only disabling is supported.
    if let Some(path) = entry_id.strip_prefix("startup-folder:") {
        let path = PathBuf::from(path);
        if enabled {
            return vec![change(entry_id, Some("Creating startup shortcuts is not supported.".to_string()))];
        }
        return match std::fs::remove_file(&path) {
            Ok(()) => vec![change(entry_id, None)],
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![change(entry_id, None)],
            Err(e) => vec![change(entry_id, Some(e.to_string()))],
        };
    }

    // Registry entries: id is "winreg:{path}:{item}".
    let (path, item) = match entry_id.strip_prefix("winreg:").and_then(|r| r.rsplit_once(':')) {
        Some((p, i)) => (p.to_string(), i.to_string()),
        None => return vec![change(entry_id, Some("Unsupported entry id".to_string()))],
    };
    let Some(entry) = discover_startup_entries().into_iter().find(|e| e.id == entry_id) else {
        return vec![change(entry_id, Some("Entry not found".to_string()))];
    };
    let hkey = if entry.location == StartupLocation::RegistryRunAllUsers {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    };
    let Ok(key) = RegKey::predef(hkey).open_subkey(&path) else {
        return vec![change(entry_id, Some("Registry key not found".to_string()))];
    };
    if enabled {
        let value = if entry.args.is_empty() {
            entry.command.clone()
        } else {
            format!("{} {}", entry.command, entry.args)
        };
        return match key.set_value(&item, &value) {
            Ok(()) => vec![change(entry_id, None)],
            Err(e) => vec![change(entry_id, Some(e.to_string()))],
        };
    }
    match key.delete_value(&item) {
        Ok(()) => vec![change(entry_id, None)],
        Err(e) => vec![change(entry_id, Some(e.to_string()))],
    }
}

#[cfg(target_os = "windows")]
fn parse_command(value: &str) -> String {
    // Strip surrounding quotes and take the first token as the command.
    let v = value.trim();
    let v = v.strip_prefix('"').unwrap_or(v);
    let v = v.strip_suffix('"').unwrap_or(v);
    v.split_whitespace().next().unwrap_or(v).to_string()
}

#[cfg(target_os = "windows")]
fn parse_args(value: &str) -> String {
    let v = value.trim();
    let v = v.strip_prefix('"').unwrap_or(v);
    let rest = v.splitn(2, char::is_whitespace).nth(1).unwrap_or("");
    rest.trim().to_string()
}

// ---------------------------------------------------------------------------
// Linux
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn linux_entries() -> Vec<StartupEntry> {
    let mut out = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dirs: Vec<PathBuf> = home
        .iter()
        .cloned()
        .map(|h| h.join(".config").join("autostart"))
        .chain(Some(PathBuf::from("/etc/xdg/autostart")))
        .collect();
    for dir in dirs {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().map_or(false, |e| e == "desktop") {
                    if let Some((name, command)) = parse_desktop(&path) {
                        out.push(StartupEntry {
                            id: format!("autostart:{}", path.display()),
                            name,
                            command,
                            args: String::new(),
                            location: StartupLocation::AutostartDesktop,
                            enabled: !is_hidden(&path),
                            impact: StartupImpact::Low,
                            managed_by_tuneup: false,
                            previous_enabled: None,
                        });
                    }
                }
            }
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn linux_set_enabled(entry_id: &str, enabled: bool) -> Vec<StartupChange> {
    let Some(path) = entry_id.strip_prefix("autostart:").map(|s| PathBuf::from(s)) else {
        return vec![change(entry_id, Some("Unsupported entry id".to_string()))];
    };
    let entry = discover_startup_entries().into_iter().find(|e| e.id == entry_id);
    match set_desktop_enabled(&path, enabled, entry.as_ref()) {
        Ok(()) => vec![change(entry_id, None)],
        Err(msg) => vec![change(entry_id, Some(msg.to_string()))],
    }
}

/// Enable or disable a .desktop autostart file.
///
/// `enabled == false` adds `Hidden=true` (the desktop environment ignores the
/// file); `enabled == true` removes any `Hidden=` line. When the file does not
/// exist yet, enabling creates it from the discovered entry.
#[cfg(target_os = "linux")]
fn set_desktop_enabled(
    path: &Path,
    enabled: bool,
    entry: Option<&StartupEntry>,
) -> std::io::Result<()> {
    if path.exists() {
        let content = std::fs::read_to_string(path)?;
        let mut lines: Vec<String> = content
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.starts_with("Hidden="))
            .collect();
        if !enabled {
            lines.push("Hidden=true".to_string());
        }
        let mut out = lines.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        std::fs::write(path, out)?;
        Ok(())
    } else if enabled {
        let (name, command) = match entry {
            Some(e) if !e.name.is_empty() && !e.command.is_empty() => {
                (e.name.as_str(), e.command.as_str())
            }
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "entry has no command",
                ))
            }
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = format!("[Desktop Entry]\nType=Application\nName={}\nExec={}\n", name, command);
        std::fs::write(path, content)?;
        Ok(())
    } else {
        // Disabling a file that does not exist is a no-op.
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn parse_desktop(path: &Path) -> Option<(String, String)> {
    let content = std::fs::read_to_string(path).ok()?;
    let mut name = None;
    let mut exec = None;
    for line in content.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Name=") {
            name = Some(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("Exec=") {
            exec = Some(rest.to_string());
        }
    }
    let name = name?;
    let command = exec.map(|e| strip_exec_field(&e)).unwrap_or_default();
    Some((name, command))
}

#[cfg(target_os = "linux")]
fn strip_exec_field(exec: &str) -> String {
    // Remove %F, %f, %U, %u, %c, %k and quoting.
    let mut out = String::new();
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            if let Some(&next) = chars.peek() {
                match next {
                    'F' | 'f' | 'U' | 'u' | 'c' | 'k' | 'N' | 'n' | 'i' | 'v' | 'm' => {
                        chars.next();
                        continue;
                    }
                    _ => {}
                }
            }
        }
        out.push(c);
    }
    out.trim().to_string()
}

#[cfg(target_os = "linux")]
fn is_hidden(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|c| {
            c.lines()
                .find(|l| l.trim_start().starts_with("Hidden=true"))
                .map(|_| ())
        })
        .is_some()
}

// ---------------------------------------------------------------------------
// macOS
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn macos_entries() -> Vec<StartupEntry> {
    let mut out = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dirs = [
        home.map(|h| h.join("Library").join("LaunchAgents")),
        Some(PathBuf::from("/Library/LaunchAgents")),
    ];
    for dir in dirs.into_iter().flatten() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().map_or(false, |e| e == "plist") {
                    if let Some(name) = path.file_stem().map(|s| s.to_string_lossy().to_string()) {
                        out.push(StartupEntry {
                            id: format!("launchagent:{}", path.display()),
                            name,
                            command: path.to_string_lossy().to_string(),
                            args: String::new(),
                            location: StartupLocation::LaunchAgent,
                            enabled: true,
                            impact: StartupImpact::Low,
                            managed_by_tuneup: false,
                            previous_enabled: None,
                        });
                    }
                }
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn macos_set_enabled(entry_id: &str, enabled: bool) -> Vec<StartupChange> {
    let Some(path) = entry_id.strip_prefix("launchagent:").map(|s| PathBuf::from(s)) else {
        return vec![change(entry_id, Some("Unsupported entry id".to_string()))];
    };
    if !enabled {
        return match std::fs::remove_file(&path) {
            Ok(()) => vec![change(entry_id, None)],
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![change(entry_id, None)],
            Err(e) => vec![change(entry_id, Some(e.to_string()))],
        };
    }
    // Enable: create the LaunchAgent plist.
    let entry = discover_startup_entries().into_iter().find(|e| e.id == entry_id);
    let Some(entry) = entry else {
        return vec![change(entry_id, Some("Entry not found".to_string()))];
    };
    if entry.command.is_empty() {
        return vec![change(entry_id, Some("Entry has no command".to_string()))];
    }
    let label = format!(
        "com.sparkpc.{}",
        path.file_name()
            .map_or("launchagent".to_string(), |n| n.to_string_lossy().to_string())
    );
    let value = plist::plist!({
        "Label": label,
        "Program": entry.command,
    });
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            return vec![change(entry_id, Some(e.to_string()))];
        }
    }
    match plist::to_file_xml(&path, &value) {
        Ok(()) => vec![change(entry_id, None)],
        Err(e) => vec![change(entry_id, Some(e.to_string()))],
    }
}

// ---------------------------------------------------------------------------
// Unsupported platforms
// ---------------------------------------------------------------------------

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn windows_entries() -> Vec<StartupEntry> {
    Vec::new()
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn linux_entries() -> Vec<StartupEntry> {
    Vec::new()
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn macos_entries() -> Vec<StartupEntry> {
    Vec::new()
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn windows_set_enabled(_: &str, _: bool) -> Vec<StartupChange> {
    Vec::new()
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn linux_set_enabled(_: &str, _: bool) -> Vec<StartupChange> {
    Vec::new()
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn macos_set_enabled(_: &str, _: bool) -> Vec<StartupChange> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// Tests (run on all platforms; platform fns are cfg-gated)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_impact_known_heavy_apps() {
        let entry = StartupEntry {
            name: "Google Chrome".into(),
            ..Default::default()
        };
        assert_eq!(entry.estimate_impact(), StartupImpact::Medium);

        let entry = StartupEntry {
            name: "Notepad".into(),
            ..Default::default()
        };
        assert_eq!(entry.estimate_impact(), StartupImpact::Low);
    }

    #[test]
    fn startup_location_ids_are_stable() {
        for loc in [
            StartupLocation::RegistryRun,
            StartupLocation::RegistryRunAllUsers,
            StartupLocation::StartupFolder,
            StartupLocation::AutostartDesktop,
            StartupLocation::LaunchAgent,
            StartupLocation::Other,
        ] {
            let _ = loc.id();
            let _ = loc.title();
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_set_tests {
    use super::*;

    #[test]
    fn set_desktop_enabled_toggles_hidden() {
        let dir = std::env::temp_dir()
            .join(format!("tuneup-desktop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.desktop");
        std::fs::write(&path, "[Desktop Entry]\nType=Application\nName=App\nExec=foo\n").unwrap();

        // Disable: adds Hidden=true.
        set_desktop_enabled(&path, false, None).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("Hidden=true"), "content: {content}");

        // Enable: removes the Hidden= line.
        set_desktop_enabled(&path, true, None).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(!content.contains("Hidden="), "content: {content}");

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
