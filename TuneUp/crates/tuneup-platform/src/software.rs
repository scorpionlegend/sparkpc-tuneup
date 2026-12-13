//! Installed-software discovery per platform. Read-only: values the OS
//! does not report are left empty/`None` instead of being estimated.

use std::collections::HashSet;

use tuneup_core::{ProgramUpgrade, SoftwareEntry};

/// Discover installed applications on this platform, sorted by name.
pub fn discover_installed_software() -> Vec<SoftwareEntry> {
    let mut entries = Vec::new();
    #[cfg(target_os = "windows")]
    entries.extend(windows_entries());
    #[cfg(target_os = "linux")]
    entries.extend(linux_entries());
    #[cfg(target_os = "macos")]
    entries.extend(macos_entries());
    dedupe_and_sort(&mut entries);
    entries
}

/// Case-insensitive dedupe by name+version+publisher (first win), then
/// sort by name (then version, then publisher).
fn dedupe_and_sort(entries: &mut Vec<SoftwareEntry>) {
    let mut seen: HashSet<String> = HashSet::new();
    entries.retain(|e| {
        let key = format!(
            "{}|{}|{}",
            e.name.to_lowercase(),
            e.version.to_lowercase(),
            e.publisher.to_lowercase()
        );
        seen.insert(key)
    });
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.version.cmp(&b.version))
            .then_with(|| a.publisher.cmp(&b.publisher))
    });
}

// ---------------------------------------------------------------------------
// Windows: Uninstall registry keys.
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
fn windows_entries() -> Vec<SoftwareEntry> {
    use winreg::enums::*;
    use winreg::HKEY;
    use winreg::RegKey;

    let hives: Vec<(HKEY, &'static str, &'static str)> = vec![
        (
            HKEY_LOCAL_MACHINE,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            "Registry (all users)",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            "Registry (all users, 32-bit)",
        ),
        (
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            "Registry (current user)",
        ),
    ];

    let mut out = Vec::new();
    for (hkey, path, source) in hives {
        let Ok(key) = RegKey::predef(hkey).open_subkey(path) else {
            continue;
        };
        for item in key.enum_keys().flatten() {
            let Ok(sub) = key.open_subkey(&item) else {
                continue;
            };
            // Hidden components and update/patch entries are not apps.
            if sub.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1 {
                continue;
            }
            if sub
                .get_value::<String, _>("ParentKeyName")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
            {
                continue;
            }
            let Ok(name) = sub.get_value::<String, _>("DisplayName") else {
                continue;
            };
            let name = name.trim().to_string();
            if name.is_empty() {
                continue;
            }
            // EstimatedSize is in kilobytes.
            let size_bytes = sub
                .get_value::<u32, _>("EstimatedSize")
                .ok()
                .filter(|kb| *kb > 0)
                .map(|kb| kb as u64 * 1024);
            let quiet = sub
                .get_value::<String, _>("QuietUninstallString")
                .map(|v| v.trim().to_string())
                .unwrap_or_default();
            let uninstall_command = if !quiet.is_empty() {
                quiet
            } else {
                sub.get_value::<String, _>("UninstallString")
                    .map(|v| v.trim().to_string())
                    .unwrap_or_default()
            };
            let install_date = parse_install_date(
                &sub.get_value::<String, _>("InstallDate")
                    .unwrap_or_default(),
            );
            out.push(SoftwareEntry {
                id: format!("winuninstall:{path}:{item}"),
                name,
                publisher: sub
                    .get_value::<String, _>("Publisher")
                    .map(|v| v.trim().to_string())
                    .unwrap_or_default(),
                version: sub
                    .get_value::<String, _>("DisplayVersion")
                    .map(|v| v.trim().to_string())
                    .unwrap_or_default(),
                install_location: sub
                    .get_value::<String, _>("InstallLocation")
                    .map(|v| v.trim().to_string())
                    .unwrap_or_default(),
                source: source.to_string(),
                size_bytes,
                uninstall_command,
                install_date,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Linux: .desktop application entries.
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn linux_entries() -> Vec<SoftwareEntry> {
    use std::path::PathBuf;

    // Precedence order: first definition of a desktop id wins.
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(x).join("applications"));
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    if data_dirs.is_empty() {
        dirs.push(PathBuf::from("/usr/local/share/applications"));
        dirs.push(PathBuf::from("/usr/share/applications"));
    } else {
        for d in data_dirs.split(':').filter(|s| !s.is_empty()) {
            dirs.push(PathBuf::from(d).join("applications"));
        }
    }

    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().map_or(true, |e| e != "desktop") {
                continue;
            }
            let Some(file_name) = path.file_name().map(|n| n.to_string_lossy().to_string())
            else {
                continue;
            };
            if !seen_ids.insert(file_name) {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Some(parsed) = parse_desktop_entry(&content) else {
                continue;
            };
            out.push(SoftwareEntry {
                id: path.to_string_lossy().to_string(),
                name: parsed.name,
                publisher: String::new(),
                version: parsed.version,
                install_location: path.to_string_lossy().to_string(),
                source: "Applications (.desktop)".to_string(),
                size_bytes: None,
                uninstall_command: String::new(),
                install_date: String::new(),
            });
        }
    }
    out
}

#[cfg(any(target_os = "linux", test))]
struct DesktopEntry {
    name: String,
    version: String,
}

/// Parse the `[Desktop Entry]` section of a .desktop file. Returns `None`
/// for hidden/non-menu entries or entries without a `Name`.
#[cfg(any(target_os = "linux", test))]
fn parse_desktop_entry(content: &str) -> Option<DesktopEntry> {
    let mut name = String::new();
    let mut version = String::new();
    let mut in_entry = false;
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "Name" => name = value.to_string(),
            "Version" => version = value.to_string(),
            "Hidden" | "NoDisplay" => {
                if value.eq_ignore_ascii_case("true") {
                    return None;
                }
            }
            _ => {}
        }
    }
    if name.is_empty() {
        return None;
    }
    Some(DesktopEntry { name, version })
}

// ---------------------------------------------------------------------------
// macOS: .app bundles in /Applications and ~/Applications.
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn macos_entries() -> Vec<SoftwareEntry> {
    use std::path::PathBuf;

    let mut dirs = vec![PathBuf::from("/Applications")];
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(home).join("Applications"));
    }

    let mut out = Vec::new();
    for dir in dirs {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().map_or(true, |e| e != "app") {
                continue;
            }
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            out.push(SoftwareEntry {
                id: path.to_string_lossy().to_string(),
                name,
                publisher: String::new(),
                version: macos_bundle_version(&path),
                install_location: path.to_string_lossy().to_string(),
                source: "Applications folder".to_string(),
                size_bytes: bundle_size(&path),
                uninstall_command: String::new(),
                install_date: String::new(),
            });
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn macos_bundle_version(bundle: &std::path::Path) -> String {
    let plist_path = bundle.join("Contents").join("Info.plist");
    let Ok(value) = plist::Value::from_file(&plist_path) else {
        return String::new();
    };
    let Some(dict) = value.as_dictionary() else {
        return String::new();
    };
    for key in ["CFBundleShortVersionString", "CFBundleVersion"] {
        if let Some(v) = dict.get(key).and_then(|v| v.as_string()) {
            let v = v.trim();
            if !v.is_empty() {
                return v.to_string();
            }
        }
    }
    String::new()
}

/// Total size of regular files in the bundle. `None` when the walk exceeds
/// the entry cap (size unknown rather than a truncated sum).
#[cfg(target_os = "macos")]
fn bundle_size(bundle: &std::path::Path) -> Option<u64> {
    const MAX_ENTRIES: u64 = 200_000;
    let mut total: u64 = 0;
    let mut entries: u64 = 0;
    let mut stack = vec![bundle.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            entries += 1;
            if entries > MAX_ENTRIES {
                return None;
            }
            let path = entry.path();
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.is_dir() => stack.push(path),
                Ok(m) if m.is_file() => total += m.len(),
                _ => {}
            }
        }
    }
    Some(total)
}

// ---------------------------------------------------------------------------
// Uninstall + winget program updates (Windows).
// ---------------------------------------------------------------------------

/// Run an app's own uninstall command elevated (UAC prompt). Windows-only.
pub fn uninstall_software(command: &str) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        windows_uninstall(command)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = command;
        Err("Uninstalling from Tune Up is only available on Windows in this version. Use your system software center.".to_string())
    }
}

/// List program upgrades available via winget. Windows-only.
pub fn list_program_upgrades() -> Result<Vec<ProgramUpgrade>, String> {
    #[cfg(target_os = "windows")]
    {
        windows_list_upgrades()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Program updates via winget are only available on Windows.".to_string())
    }
}

/// Upgrade one program by winget id. Windows-only.
pub fn upgrade_program(id: &str) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        if !valid_winget_id(id) {
            return Err(format!("Invalid program id: {id}"));
        }
        windows_winget_upgrade(&[
            "upgrade",
            "-e",
            "--id",
            id,
            "--accept-package-agreements",
            "--accept-source-agreements",
            "--disable-interactivity",
        ])
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = id;
        Err("Program updates via winget are only available on Windows.".to_string())
    }
}

/// Upgrade all programs that have winget upgrades available. Windows-only.
pub fn upgrade_all_programs() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        windows_winget_upgrade(&[
            "upgrade",
            "--all",
            "--accept-package-agreements",
            "--accept-source-agreements",
            "--disable-interactivity",
        ])
    }
    #[cfg(not(target_os = "windows"))]
    Err("Program updates via winget are only available on Windows.".to_string())
}

#[cfg(target_os = "windows")]
fn ps_single_quote(value: &str) -> String {
    value.replace('\'', "''")
}

/// Split an uninstall command line into (program, args), handling quoted
/// paths and typical "...\unins000.exe" / "MsiExec.exe /X{...}" forms.
#[cfg(any(target_os = "windows", test))]
fn split_command_line(cmd: &str) -> Option<(String, String)> {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return None;
    }
    if let Some(rest) = cmd.strip_prefix('"') {
        let end = rest.find('"')?;
        let program = rest[..end].trim().to_string();
        if program.is_empty() {
            return None;
        }
        return Some((program, rest[end + 1..].trim().to_string()));
    }
    let lower = cmd.to_lowercase();
    if let Some(pos) = lower.find(".exe") {
        let cut = pos + 4;
        let program = cmd[..cut].trim().to_string();
        if program.is_empty() {
            return None;
        }
        return Some((program, cmd[cut..].trim().to_string()));
    }
    let mut parts = cmd.splitn(2, char::is_whitespace);
    let program = parts.next().unwrap_or("").trim().to_string();
    if program.is_empty() {
        return None;
    }
    Some((program, parts.next().unwrap_or("").trim().to_string()))
}

/// Normalize a registry InstallDate ("YYYYMMDD" or "YYYY-MM-DD...") to
/// "YYYY-MM-DD"; empty when unrecognised.
#[cfg(any(target_os = "windows", test))]
fn parse_install_date(raw: &str) -> String {
    let raw = raw.trim();
    let digits: String = raw.chars().take(8).collect();
    if digits.len() == 8
        && digits.chars().all(|c| c.is_ascii_digit())
    {
        let month: u32 = digits[4..6].parse().unwrap_or(0);
        let day: u32 = digits[6..8].parse().unwrap_or(0);
        if (1..=12).contains(&month) && (1..=31).contains(&day) {
            return format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..8]);
        }
        return String::new();
    }
    let head: String = raw.chars().take(10).collect();
    let chars: Vec<char> = head.chars().collect();
    if chars.len() == 10 && chars[4] == '-' && chars[7] == '-' {
        return head;
    }
    String::new()
}

#[cfg(any(target_os = "windows", test))]
fn valid_winget_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('-')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

#[cfg(target_os = "windows")]
fn run_capture(program: &str, args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("Could not run {program}: {e}"))
}

#[cfg(target_os = "windows")]
fn windows_uninstall(command: &str) -> Result<String, String> {
    let (program, cmd_args) =
        split_command_line(command).ok_or_else(|| "Invalid uninstall command.".to_string())?;
    let arg_part = if cmd_args.is_empty() {
        String::new()
    } else {
        format!(" -ArgumentList '{}'", ps_single_quote(&cmd_args))
    };
    let outer = format!(
        "try {{ $p = Start-Process -FilePath '{}'{arg_part} -Verb RunAs -Wait -PassThru; $code = $p.ExitCode; if ($null -eq $code) {{ exit 21 }}; exit $code }} catch {{ exit 20 }}",
        ps_single_quote(&program)
    );
    let output = run_capture(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &outer,
        ],
    )?;
    match output.status.code() {
        Some(0) => Ok("Uninstaller finished successfully.".to_string()),
        Some(3010) => Ok(
            "Uninstalled successfully. A restart may be required to finish.".to_string(),
        ),
        Some(20) | Some(21) => Err(
            "The uninstaller did not start. If Windows showed a security prompt, it may have been declined."
                .to_string(),
        ),
        Some(1605) => Err(
            "Windows reports this program is not installed (error 1605). It may already have been removed."
                .to_string(),
        ),
        Some(code) => Err(format!(
            "The uninstaller exited with code {code}. Try removing the program from Windows Settings instead."
        )),
        None => Err("The uninstaller was terminated unexpectedly.".to_string()),
    }
}

#[cfg(target_os = "windows")]
fn windows_list_upgrades() -> Result<Vec<ProgramUpgrade>, String> {
    let output = run_capture(
        "winget",
        &[
            "upgrade",
            "--accept-source-agreements",
            "--disable-interactivity",
        ],
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.status.success() && !stdout.contains("Available") {
        let detail = String::from_utf8_lossy(&output.stderr)
            .trim()
            .lines()
            .next()
            .unwrap_or("unknown error")
            .to_string();
        return Err(format!("winget upgrade check failed: {detail}"));
    }
    Ok(parse_winget_upgrade_table(&stdout))
}

#[cfg(target_os = "windows")]
fn windows_winget_upgrade(args: &[&str]) -> Result<String, String> {
    let output = run_capture("winget", args)?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if output.status.success() {
        Ok("winget finished successfully.".to_string())
    } else {
        let tail: Vec<&str> = stdout
            .lines()
            .chain(stderr.lines())
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();
        let detail = tail.iter().rev().take(3).cloned().collect::<Vec<_>>().join(" ");
        Err(format!(
            "winget failed (exit {}): {}",
            output.status.code().unwrap_or(-1),
            if detail.is_empty() { "no details reported".to_string() } else { detail }
        ))
    }
}

/// Parse `winget upgrade` table output by header column positions.
#[cfg(any(target_os = "windows", test))]
fn parse_winget_upgrade_table(text: &str) -> Vec<ProgramUpgrade> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(header_pos) = lines
        .iter()
        .position(|l| l.trim_start().starts_with("Name") && l.contains("Available"))
    else {
        return Vec::new();
    };
    let header: Vec<char> = lines[header_pos].chars().collect();
    let find = |label: &str, from: usize| -> Option<usize> {
        let label_chars: Vec<char> = label.chars().collect();
        (from..=header.len().saturating_sub(label_chars.len())).find(|&i| {
            header[i..].starts_with(&label_chars[..])
        })
    };
    let (Some(id_at), Some(ver_at), Some(avail_at), Some(src_at)) = (
        find("Id", 0),
        find("Version", 0),
        find("Available", 0),
        find("Source", 0),
    ) else {
        return Vec::new();
    };

    let slice = |line: &[char], from: usize, to: usize| -> String {
        if from >= line.len() {
            return String::new();
        }
        line[from..to.min(line.len())].iter().collect::<String>().trim().to_string()
    };

    let mut out = Vec::new();
    for line in lines.iter().skip(header_pos + 1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('-') {
            continue;
        }
        if trimmed.ends_with("upgrades available.") || trimmed == "No upgrades found." {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let id = slice(&chars, id_at, ver_at);
        if id.is_empty() || !valid_winget_id(&id) {
            continue;
        }
        out.push(ProgramUpgrade {
            name: slice(&chars, 0, id_at),
            id,
            current_version: slice(&chars, ver_at, avail_at),
            available_version: slice(&chars, avail_at, src_at),
            source: slice(&chars, src_at, usize::MAX),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, version: &str, publisher: &str) -> SoftwareEntry {
        SoftwareEntry {
            id: name.to_string(),
            name: name.to_string(),
            publisher: publisher.to_string(),
            version: version.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn dedupe_is_case_insensitive_and_sorts_by_name() {
        let mut entries = vec![
            entry("beta", "1.0", "Acme"),
            entry("Alpha", "2.0", "Acme"),
            entry("alpha", "2.0", "acme"),
            entry("Beta", "1.1", "Acme"),
        ];
        dedupe_and_sort(&mut entries);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta", "Beta"]);
    }

    #[test]
    fn desktop_entry_parsing() {
        let content = "[Desktop Entry]\nType=Application\nName=Firefox\nVersion=128.0\nExec=firefox\n";
        let parsed = parse_desktop_entry(content).expect("valid entry");
        assert_eq!(parsed.name, "Firefox");
        assert_eq!(parsed.version, "128.0");
    }

    #[test]
    fn desktop_entry_rejects_hidden_and_nameless() {
        assert!(parse_desktop_entry("[Desktop Entry]\nName=X\nHidden=true\n").is_none());
        assert!(parse_desktop_entry("[Desktop Entry]\nName=X\nNoDisplay=true\n").is_none());
        assert!(parse_desktop_entry("[Desktop Entry]\nExec=x\n").is_none());
        // Keys outside [Desktop Entry] are ignored.
        assert!(parse_desktop_entry("[Other]\nName=X\n").is_none());
    }

    #[test]
    fn uninstall_command_splitting() {
        assert_eq!(
            split_command_line("\"C:\\Program Files\\App\\unins000.exe\" /S"),
            Some(("C:\\Program Files\\App\\unins000.exe".to_string(), "/S".to_string()))
        );
        assert_eq!(
            split_command_line("MsiExec.exe /X{2537C599-32A1-4B4A-AF27-4A1BC1C3156E}"),
            Some((
                "MsiExec.exe".to_string(),
                "/X{2537C599-32A1-4B4A-AF27-4A1BC1C3156E}".to_string()
            ))
        );
        assert_eq!(split_command_line(""), None);
        assert_eq!(
            split_command_line("C:\\Tools\\uninstall.exe"),
            Some(("C:\\Tools\\uninstall.exe".to_string(), String::new()))
        );
    }

    #[test]
    fn winget_table_parsing() {
        let text = format!(
            "{:<25}{:<16}{:<9}{:<10}{}\n{}\n{:<25}{:<16}{:<9}{:<10}{}\n{:<25}{:<16}{:<9}{:<10}{}\n2 upgrades available.\n",
            "Name", "Id", "Version", "Available", "Source",
            "-".repeat(70),
            "Git", "Git.Git", "2.56.0.3", "2.56.1.2", "winget",
            "Node.js", "OpenJS.NodeJS.24", "24.20.0", "24.22.3", "winget",
        );
        let upgrades = parse_winget_upgrade_table(&text);
        assert_eq!(upgrades.len(), 2);
        assert_eq!(upgrades[0].id, "Git.Git");
        assert_eq!(upgrades[0].name, "Git");
        assert_eq!(upgrades[0].current_version, "2.56.0.3");
        assert_eq!(upgrades[0].available_version, "2.56.1.2");
        assert_eq!(upgrades[0].source, "winget");
        assert_eq!(upgrades[1].id, "OpenJS.NodeJS.24");
        assert!(valid_winget_id("Git.Git"));
        assert!(!valid_winget_id("--all"));
        assert!(!valid_winget_id("bad id"));
    }

    #[test]
    fn install_date_parsing() {
        assert_eq!(parse_install_date("20260123"), "2026-01-23");
        assert_eq!(parse_install_date("2026-01-23"), "2026-01-23");
        assert_eq!(parse_install_date("garbage"), "");
        assert_eq!(parse_install_date("20261340"), "");
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "live winget upgrade listing on this machine (read-only)"]
    fn live_winget_upgrades() {
        let upgrades = list_program_upgrades().expect("winget upgrade list");
        for u in &upgrades {
            println!("{} {} -> {} ({})", u.name, u.current_version, u.available_version, u.id);
        }
    }
}
