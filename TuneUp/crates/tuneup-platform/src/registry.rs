//! Windows registry cleaning: scan for objectively broken references,
//! back up affected keys with `reg export`, then delete only the
//! selected issues. HKLM changes run elevated through one UAC prompt.
//! Windows-only; other platforms report unsupported.

#[cfg(target_os = "windows")]
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[cfg(target_os = "windows")]
use tuneup_core::RegistryOp;
use tuneup_core::{RegistryCleanResult, RegistryIssue};

/// Directory .reg backups are written to (under the app data dir).
pub fn default_backup_dir() -> Option<PathBuf> {
    crate::data_dir().map(|d| d.join("backups"))
}

/// Scan for broken registry references and registry traces.
pub fn scan_registry_issues() -> Result<Vec<RegistryIssue>, String> {
    #[cfg(target_os = "windows")]
    {
        Ok(windows_scan())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Registry cleaning is only available on Windows.".to_string())
    }
}

/// Back up every affected key, then delete the selected issues.
/// HKLM operations are batched into one elevated script.
pub fn clean_registry_issues(
    issues: &[RegistryIssue],
    backup_dir: &Path,
) -> RegistryCleanResult {
    #[cfg(target_os = "windows")]
    {
        windows_clean(issues, backup_dir)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (issues, backup_dir);
        RegistryCleanResult {
            cleaned: 0,
            failed: issues.len() as u64,
            backup_files: Vec::new(),
            errors: vec!["Registry cleaning is only available on Windows.".to_string()],
            failed_ids: issues.iter().map(|i| i.id.clone()).collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// Small pure helpers (unit-tested on every platform).
// ---------------------------------------------------------------------------

/// Expand %VAR% tokens using process environment; unknown variables are
/// left as-is.
#[cfg(any(target_os = "windows", test))]
fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        let mut name = String::new();
        let mut closed = false;
        for next in chars.by_ref() {
            if next == '%' {
                closed = true;
                break;
            }
            name.push(next);
        }
        if closed && !name.is_empty() {
            match std::env::var_os(&name) {
                Some(value) => out.push_str(&value.to_string_lossy()),
                None => {
                    out.push('%');
                    out.push_str(&name);
                    out.push('%');
                }
            }
        } else {
            out.push('%');
            out.push_str(&name);
            if !closed {
                break;
            }
        }
    }
    out
}

/// Extract the program path from a command line (quoted path, or up to
/// and including the first `.exe`).
#[cfg(any(target_os = "windows", test))]
fn command_program(cmd: &str) -> Option<String> {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return None;
    }
    if let Some(rest) = cmd.strip_prefix('"') {
        let end = rest.find('"')?;
        let program = rest[..end].trim().to_string();
        return if program.is_empty() { None } else { Some(program) };
    }
    let lower = cmd.to_lowercase();
    if let Some(pos) = lower.find(".exe") {
        let program = cmd[..pos + 4].trim().to_string();
        return if program.is_empty() { None } else { Some(program) };
    }
    let first = cmd.split_whitespace().next().unwrap_or("").to_string();
    if first.is_empty() {
        None
    } else {
        Some(first)
    }
}

/// The exe path embedded in a MUIcache value name
/// ("C:\...\app.exe.FriendlyName" -> "C:\...\app.exe").
#[cfg(any(target_os = "windows", test))]
fn mui_exe_from_value_name(name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    let pos = lower.find(".exe")?;
    Some(name[..pos + 4].to_string())
}

/// If `program` is an absolute path that definitely does not exist,
/// return the expanded missing path. Relative/PATH-resolved programs
/// are never judged missing.
#[cfg(any(target_os = "windows", test))]
fn missing_absolute_program(program: &str) -> Option<String> {
    let expanded = expand_env_vars(program.trim().trim_matches('"'));
    if expanded.is_empty() || expanded.contains("://") {
        return None;
    }
    let path = Path::new(&expanded);
    if path.is_absolute() && !path.exists() {
        Some(expanded)
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn ps_single_quote(value: &str) -> String {
    value.replace('\'', "''")
}

// ---------------------------------------------------------------------------
// Windows scan.
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
const HKLM: &str = "HKEY_LOCAL_MACHINE";
#[cfg(target_os = "windows")]
const HKCU: &str = "HKEY_CURRENT_USER";

#[cfg(target_os = "windows")]
fn split_hive(full: &str) -> Option<(winreg::HKEY, String)> {
    use winreg::enums::*;
    for (prefix, hkey) in [
        ("HKEY_LOCAL_MACHINE\\", HKEY_LOCAL_MACHINE),
        ("HKEY_CURRENT_USER\\", HKEY_CURRENT_USER),
    ] {
        if let Some(rest) = full.strip_prefix(prefix) {
            return Some((hkey, rest.to_string()));
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn open_full_key(full: &str) -> Option<winreg::RegKey> {
    let (hkey, sub) = split_hive(full)?;
    winreg::RegKey::predef(hkey).open_subkey(sub).ok()
}

#[cfg(target_os = "windows")]
fn full_key_exists(full: &str) -> bool {
    open_full_key(full).is_some()
}

#[cfg(target_os = "windows")]
fn value_exists(full_key: &str, name: &str) -> bool {
    let Some(key) = open_full_key(full_key) else {
        return false;
    };
    key.enum_values()
        .flatten()
        .any(|(n, _)| n.eq_ignore_ascii_case(name))
}

#[cfg(target_os = "windows")]
fn get_string(key: &winreg::RegKey, name: &str) -> String {
    key.get_value::<String, _>(name)
        .map(|v| v.trim().to_string())
        .unwrap_or_default()
}

#[cfg(target_os = "windows")]
fn windows_scan() -> Vec<RegistryIssue> {
    let mut out = Vec::new();
    out.extend(scan_uninstall_orphans());
    out.extend(scan_run_entries());
    out.extend(scan_app_paths());
    out.extend(scan_muicache());
    out.extend(scan_registry_traces());
    out
}

#[cfg(target_os = "windows")]
fn scan_uninstall_orphans() -> Vec<RegistryIssue> {
    let roots = [
        (HKLM, r"Software\Microsoft\Windows\CurrentVersion\Uninstall"),
        (
            HKLM,
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKCU,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ];
    let mut out = Vec::new();
    for (hive, root_path) in roots {
        let full_root = format!("{hive}\\{root_path}");
        let Some(root_key) = open_full_key(&full_root) else {
            continue;
        };
        for sub_name in root_key.enum_keys().flatten() {
            let Ok(sub) = root_key.open_subkey(&sub_name) else {
                continue;
            };
            if sub.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1 {
                continue;
            }
            let mut missing: Option<String> = None;
            let mut any_command = false;
            let mut any_existing = false;
            for value_name in ["UninstallString", "QuietUninstallString"] {
                let cmd = get_string(&sub, value_name);
                if cmd.is_empty() {
                    continue;
                }
                any_command = true;
                if let Some(program) = command_program(&cmd) {
                    match missing_absolute_program(&program) {
                        Some(path) => {
                            if missing.is_none() {
                                missing = Some(path);
                            }
                        }
                        None => any_existing = true,
                    }
                }
            }
            let Some(missing_path) = missing.filter(|_| any_command && !any_existing) else {
                continue;
            };
            let display = get_string(&sub, "DisplayName");
            let full_key = format!("{full_root}\\{sub_name}");
            out.push(RegistryIssue {
                id: format!("uninstall|{full_key}"),
                category: "Broken uninstall entries".to_string(),
                title: if display.is_empty() { sub_name.clone() } else { display },
                detail: format!("{full_key} — uninstaller missing: {missing_path}"),
                ops: vec![RegistryOp::DeleteKey(full_key)],
            });
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn scan_run_entries() -> Vec<RegistryIssue> {
    let roots = [
        (HKCU, r"Software\Microsoft\Windows\CurrentVersion\Run"),
        (HKLM, r"Software\Microsoft\Windows\CurrentVersion\Run"),
    ];
    let mut out = Vec::new();
    for (hive, root_path) in roots {
        let full_root = format!("{hive}\\{root_path}");
        let Some(key) = open_full_key(&full_root) else {
            continue;
        };
        for (name, _) in key.enum_values().flatten() {
            let cmd = get_string(&key, &name);
            if cmd.is_empty() {
                continue;
            }
            let Some(program) = command_program(&cmd) else {
                continue;
            };
            let Some(missing_path) = missing_absolute_program(&program) else {
                continue;
            };
            out.push(RegistryIssue {
                id: format!("run|{full_root}|{name}"),
                category: "Broken startup entries".to_string(),
                title: name.clone(),
                detail: format!("{full_root} — target missing: {missing_path}"),
                ops: vec![RegistryOp::DeleteValue {
                    key: full_root.clone(),
                    name: name.clone(),
                }],
            });
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn scan_app_paths() -> Vec<RegistryIssue> {
    let roots = [
        (HKLM, r"Software\Microsoft\Windows\CurrentVersion\App Paths"),
        (HKCU, r"Software\Microsoft\Windows\CurrentVersion\App Paths"),
    ];
    let mut out = Vec::new();
    for (hive, root_path) in roots {
        let full_root = format!("{hive}\\{root_path}");
        let Some(root_key) = open_full_key(&full_root) else {
            continue;
        };
        for sub_name in root_key.enum_keys().flatten() {
            let Ok(sub) = root_key.open_subkey(&sub_name) else {
                continue;
            };
            let default_value = get_string(&sub, "");
            if default_value.is_empty() {
                continue;
            }
            let expanded = expand_env_vars(default_value.trim().trim_matches('"'));
            let path = Path::new(&expanded);
            if path.is_absolute() && !path.exists() {
                let full_key = format!("{full_root}\\{sub_name}");
                out.push(RegistryIssue {
                    id: format!("app-paths|{full_key}"),
                    category: "Broken App Paths".to_string(),
                    title: sub_name.clone(),
                    detail: format!("{full_key} — target missing: {expanded}"),
                    ops: vec![RegistryOp::DeleteKey(full_key)],
                });
            }
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn scan_muicache() -> Vec<RegistryIssue> {
    let full_key = format!(
        "{HKCU}\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache"
    );
    let Some(key) = open_full_key(&full_key) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, _) in key.enum_values().flatten() {
        let Some(exe) = mui_exe_from_value_name(&name) else {
            continue;
        };
        let Some(missing_path) = missing_absolute_program(&exe) else {
            continue;
        };
        let title = Path::new(&exe)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| name.clone());
        out.push(RegistryIssue {
            id: format!("muicache|{name}"),
            category: "Stale MUIcache entries".to_string(),
            title,
            detail: format!("{full_key} — cached app missing: {missing_path}"),
            ops: vec![RegistryOp::DeleteValue {
                key: full_key.clone(),
                name: name.clone(),
            }],
        });
    }
    out
}

#[cfg(target_os = "windows")]
fn scan_registry_traces() -> Vec<RegistryIssue> {
    let specs: Vec<(&str, String)> = vec![
        (
            "Recent documents history",
            format!("{HKCU}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\RecentDocs"),
        ),
        (
            "Run dialog history",
            format!("{HKCU}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\RunMRU"),
        ),
        (
            "File dialog history (last visited)",
            format!("{HKCU}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\ComDlg32\\LastVisitedPidsMRU"),
        ),
        (
            "File dialog history (open/save)",
            format!("{HKCU}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\ComDlg32\\OpenSavePidlMRU"),
        ),
        (
            "App compatibility run history",
            format!("{HKCU}\\Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Compatibility Assistant\\Store"),
        ),
    ];
    let mut out = Vec::new();
    for (title, key_path) in specs {
        let Some(key) = open_full_key(&key_path) else {
            continue;
        };
        let names: Vec<String> = key
            .enum_values()
            .flatten()
            .map(|(n, _)| n)
            .filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case("MRUListEx"))
            .collect();
        if names.is_empty() {
            continue;
        }
        let count = names.len();
        out.push(RegistryIssue {
            id: format!("traces|{key_path}"),
            category: "Registry traces".to_string(),
            title: title.to_string(),
            detail: format!("{key_path} ({count} value(s))"),
            ops: names
                .into_iter()
                .map(|name| RegistryOp::DeleteValue {
                    key: key_path.clone(),
                    name,
                })
                .collect(),
        });
    }
    out
}

// ---------------------------------------------------------------------------
// Windows clean: backup first, then delete, then verify.
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
fn run_capture(program: &str, args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("Could not run {program}: {e}"))
}

#[cfg(target_os = "windows")]
fn op_export_root(op: &RegistryOp) -> String {
    match op {
        RegistryOp::DeleteKey(path) => path.clone(),
        RegistryOp::DeleteValue { key, .. } => key.clone(),
    }
}

#[cfg(target_os = "windows")]
fn windows_clean(issues: &[RegistryIssue], backup_dir: &Path) -> RegistryCleanResult {
    let mut result = RegistryCleanResult::default();
    if issues.is_empty() {
        return result;
    }
    if let Err(e) = std::fs::create_dir_all(backup_dir) {
        result.failed = issues.len() as u64;
        result.failed_ids = issues.iter().map(|i| i.id.clone()).collect();
        result.errors.push(format!("Could not create the backup folder: {e}"));
        return result;
    }

    // 1) Back up every affected key root before deleting anything.
    let mut roots: Vec<String> = Vec::new();
    for issue in issues {
        for op in &issue.ops {
            let root = op_export_root(op);
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut blocked_roots: BTreeSet<String> = BTreeSet::new();
    for (i, root) in roots.iter().enumerate() {
        let file = backup_dir.join(format!("registry-backup-{stamp}-{i}.reg"));
        let exported = run_capture("reg", &["export", root, &file.to_string_lossy(), "/y"]);
        match exported {
            Ok(out) if out.status.success() && file.is_file() => {
                result.backup_files.push(file);
            }
            _ => {
                blocked_roots.insert(root.clone());
            }
        }
    }

    // 2) Delete: HKCU directly, HKLM in one elevated batch.
    let mut hklm_lines: Vec<String> = Vec::new();
    for issue in issues {
        for op in &issue.ops {
            if blocked_roots.contains(&op_export_root(op)) {
                continue;
            }
            match op {
                RegistryOp::DeleteKey(path) if path.starts_with("HKEY_LOCAL_MACHINE") => {
                    hklm_lines.push(format!("reg delete '{}' /f", ps_single_quote(path)));
                }
                RegistryOp::DeleteValue { key, name } if key.starts_with("HKEY_LOCAL_MACHINE") => {
                    hklm_lines.push(format!(
                        "reg delete '{}' /v '{}' /f",
                        ps_single_quote(key),
                        ps_single_quote(name)
                    ));
                }
                RegistryOp::DeleteKey(path) => {
                    let _ = run_capture("reg", &["delete", path, "/f"]);
                }
                RegistryOp::DeleteValue { key, name } => {
                    let _ = run_capture("reg", &["delete", key, "/v", name, "/f"]);
                }
            }
        }
    }
    if !hklm_lines.is_empty() {
        let _ = run_elevated_batch(&hklm_lines);
    }

    // 3) Verify per issue by post-state.
    for issue in issues {
        let blocked = issue
            .ops
            .iter()
            .any(|op| blocked_roots.contains(&op_export_root(op)));
        let verified = !blocked
            && issue.ops.iter().all(|op| match op {
                RegistryOp::DeleteKey(path) => !full_key_exists(path),
                RegistryOp::DeleteValue { key, name } => !value_exists(key, name),
            });
        if verified {
            result.cleaned += 1;
        } else {
            result.failed += 1;
            result.failed_ids.push(issue.id.clone());
            let reason = if blocked {
                "backup failed, so nothing was deleted for this issue".to_string()
            } else {
                "still present after deletion (access denied? declining the security prompt?)"
                    .to_string()
            };
            result
                .errors
                .push(format!("{}: {reason}", issue.title));
        }
    }
    result
}

#[cfg(target_os = "windows")]
fn run_elevated_batch(lines: &[String]) -> Result<(), String> {
    let script_path = std::env::temp_dir().join(format!(
        "tuneup-registry-clean-{}.ps1",
        std::process::id()
    ));
    let script = lines.join("\n");
    std::fs::write(&script_path, script)
        .map_err(|e| format!("Could not prepare the cleanup script: {e}"))?;
    let outer = format!(
        "try {{ $p = Start-Process powershell -Verb RunAs -Wait -PassThru -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','{}'; exit $p.ExitCode }} catch {{ exit 20 }}",
        ps_single_quote(&script_path.to_string_lossy())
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
    );
    let _ = std::fs::remove_file(&script_path);
    output.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_expansion_works() {
        std::env::set_var("TUNEUP_TEST_DIR_XYZ", r"C:\Tools");
        assert_eq!(expand_env_vars(r"%TUNEUP_TEST_DIR_XYZ%\app\run.exe"), r"C:\Tools\app\run.exe");
        assert_eq!(expand_env_vars(r"%TUNEUP_NO_SUCH_VAR_XYZ%\x"), r"%TUNEUP_NO_SUCH_VAR_XYZ%\x");
    }

    #[test]
    fn command_program_parsing() {
        assert_eq!(
            command_program("\"C:\\Program Files\\App\\unins000.exe\" /VERYSILENT"),
            Some("C:\\Program Files\\App\\unins000.exe".to_string())
        );
        assert_eq!(
            command_program("MsiExec.exe /X{2537C599-32A1-4B4A-AF27-4A1BC1C3156E}"),
            Some("MsiExec.exe".to_string())
        );
        assert_eq!(command_program(""), None);
    }

    #[test]
    fn mui_exe_extraction() {
        assert_eq!(
            mui_exe_from_value_name("C:\\Apps\\Widget.exe.FriendlyAppName"),
            Some("C:\\Apps\\Widget.exe".to_string())
        );
        assert_eq!(mui_exe_from_value_name("no-exe-here"), None);
    }

    #[test]
    fn missing_program_only_for_absolute_paths() {
        assert!(missing_absolute_program(r"C:\NoSuchDir\missing.exe").is_some());
        assert!(missing_absolute_program("relative.exe").is_none());
        assert!(missing_absolute_program("C:\\Windows\\System32\\notepad.exe").is_none());
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "live registry scan of this machine (read-only)"]
    fn live_scan() {
        let issues = scan_registry_issues().expect("scan");
        for issue in &issues {
            println!("[{}] {} — {}", issue.category, issue.title, issue.detail);
        }
        println!("total issues: {}", issues.len());
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "creates/deletes its own HKCU test key and backup file"]
    fn live_clean_round_trip() {
        use winreg::enums::*;
        use winreg::RegKey;

        let stamp = std::process::id();
        let base = format!(r"Software\TuneUpTest{stamp}");
        let full = format!("HKEY_CURRENT_USER\\{base}\\Broken");
        let root = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(&format!(r"{base}\Broken"))
            .expect("create test key")
            .0;
        root.set_value("App", &"missing").expect("set value");

        let backup_dir = std::env::temp_dir().join(format!("tuneup-registry-backup-test-{stamp}"));
        std::fs::create_dir_all(&backup_dir).unwrap();
        let issue = RegistryIssue {
            id: format!("test|{full}"),
            category: "Broken uninstall entries".to_string(),
            title: "Test entry".to_string(),
            detail: full.clone(),
            ops: vec![RegistryOp::DeleteKey(full.clone())],
        };
        let result = clean_registry_issues(std::slice::from_ref(&issue), &backup_dir);
        let gone = !full_key_exists(&full);
        let backups = result.backup_files.len();
        for f in &result.backup_files {
            let _ = std::fs::remove_file(f);
        }
        let _ = std::fs::remove_dir_all(&backup_dir);
        assert_eq!(result.cleaned, 1, "errors: {:?}", result.errors);
        assert!(gone, "test key must be deleted");
        assert_eq!(backups, 1, "a .reg backup must have been written");
    }
}
