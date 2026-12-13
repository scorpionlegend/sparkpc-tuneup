//! Broken-shortcut discovery.
//!
//! Windows: resolves .lnk targets in Desktop/Start Menu/Startup folders
//! via WScript.Shell COM (PowerShell) and reports targets that no longer
//! exist. Linux: checks .desktop Exec programs against the filesystem
//! and PATH. Read-only.

#[cfg(target_os = "linux")]
use std::collections::HashSet;
#[cfg(any(target_os = "windows", target_os = "linux"))]
use std::path::PathBuf;

use tuneup_core::BrokenShortcut;

/// Find shortcuts whose targets are missing.
pub fn scan_broken_shortcuts() -> Result<Vec<BrokenShortcut>, String> {
    #[cfg(target_os = "windows")]
    {
        windows_shortcuts()
    }
    #[cfg(target_os = "linux")]
    {
        Ok(linux_shortcuts())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Err("Broken-shortcut scanning is not available on this platform.".to_string())
    }
}

#[cfg(target_os = "windows")]
fn run_output(program: &str, args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("Could not run {program}: {e}"))
}

// ---------------------------------------------------------------------------
// Windows via WScript.Shell.
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
const SHORTCUT_SCRIPT: &str = r#"
$shell = New-Object -ComObject WScript.Shell
$folders = @(
    [Environment]::GetFolderPath('Desktop'),
    [Environment]::GetFolderPath('CommonDesktopDirectory'),
    [Environment]::GetFolderPath('StartMenu'),
    [Environment]::GetFolderPath('CommonStartMenu'),
    [Environment]::GetFolderPath('Startup'),
    [Environment]::GetFolderPath('CommonStartup')
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -Unique
$seen = @{}
$out = @()
foreach ($folder in $folders) {
    Get-ChildItem -LiteralPath $folder -Recurse -Filter *.lnk -ErrorAction SilentlyContinue | ForEach-Object {
        if ($seen.ContainsKey($_.FullName)) { return }
        $seen[$_.FullName] = $true
        try {
            $sc = $shell.CreateShortcut($_.FullName)
            $target = [Environment]::ExpandEnvironmentVariables([string]$sc.TargetPath)
            if ($target -and !(Test-Path -LiteralPath $target)) {
                $out += [pscustomobject]@{
                    Name = [string]$_.BaseName
                    Shortcut = [string]$_.FullName
                    Target = $target
                }
            }
        } catch { }
    }
}
ConvertTo-Json -InputObject @($out) -Compress
"#;

#[cfg(target_os = "windows")]
fn windows_shortcuts() -> Result<Vec<BrokenShortcut>, String> {
    let output = run_output(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            SHORTCUT_SCRIPT,
        ],
    )?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim().lines().next().unwrap_or("unknown error");
        return Err(format!("Shortcut scan failed: {detail}"));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_windows_shortcuts_json(&stdout))
}

#[cfg(target_os = "windows")]
fn parse_windows_shortcuts_json(stdout: &str) -> Vec<BrokenShortcut> {
    let Some(start) = stdout.find(|c| c == '[' || c == '{') else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&stdout[start..]) else {
        return Vec::new();
    };
    let items: Vec<serde_json::Value> = match value {
        serde_json::Value::Array(arr) => arr,
        single @ serde_json::Value::Object(_) => vec![single],
        _ => Vec::new(),
    };
    items
        .iter()
        .map(|item| {
            let get = |k: &str| {
                item.get(k)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string()
            };
            BrokenShortcut {
                name: get("Name"),
                shortcut_path: PathBuf::from(get("Shortcut")),
                target: get("Target"),
            }
        })
        .filter(|s| !s.shortcut_path.as_os_str().is_empty())
        .collect()
}

// ---------------------------------------------------------------------------
// Linux via .desktop Exec checks.
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn linux_shortcuts() -> Vec<BrokenShortcut> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local/share/applications"));
        dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
    }
    dirs.push(PathBuf::from("/usr/local/share/applications"));
    dirs.push(PathBuf::from("/usr/share/applications"));
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));

    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().map_or(true, |e| e != "desktop") || !seen.insert(path.clone()) {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Some((name, program)) = parse_desktop_exec(&content) else {
                continue;
            };
            if program_missing(&program) {
                out.push(BrokenShortcut {
                    name,
                    shortcut_path: path,
                    target: program,
                });
            }
        }
    }
    out
}

/// Extract (Name, first Exec token) from a .desktop file's main section.
#[cfg(any(target_os = "linux", test))]
fn parse_desktop_exec(content: &str) -> Option<(String, String)> {
    let mut name = String::new();
    let mut exec = String::new();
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
        match key.trim() {
            "Name" if name.is_empty() => name = value.trim().to_string(),
            "Exec" if exec.is_empty() => exec = value.trim().to_string(),
            _ => {}
        }
    }
    if name.is_empty() || exec.is_empty() {
        return None;
    }
    let program = exec_program_token(&exec)?;
    Some((name, program))
}

/// First meaningful Exec token (skips env assignments and field codes).
#[cfg(any(target_os = "linux", test))]
fn exec_program_token(exec: &str) -> Option<String> {
    for token in exec.split_whitespace() {
        if token == "env" {
            continue; // env wrapper: assignments follow, then the program
        }
        if token.contains('=') && !token.starts_with('/') && !token.starts_with('.') {
            continue; // VAR=value assignment before the command
        }
        if token.starts_with('%') {
            continue;
        }
        return Some(token.trim_matches('"').to_string());
    }
    None
}

#[cfg(target_os = "linux")]
fn program_missing(program: &str) -> bool {
    let expanded = program.replace('~', &std::env::var("HOME").unwrap_or_default());
    let path = std::path::Path::new(&expanded);
    if expanded.contains('/') {
        return path.is_absolute() && !path.exists();
    }
    // Bare command name: search PATH.
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            if dir.join(&expanded).is_file() {
                return false;
            }
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_token_extraction() {
        assert_eq!(
            exec_program_token("env FOO=1 /usr/bin/myapp %U"),
            Some("/usr/bin/myapp".to_string())
        );
        assert_eq!(exec_program_token("myapp --flag"), Some("myapp".to_string()));
        assert_eq!(exec_program_token(""), None);
    }

    #[test]
    fn desktop_exec_parsing() {
        let content = "[Desktop Entry]\nName=Widget\nExec=/opt/widget/run.sh %f\n";
        assert_eq!(
            parse_desktop_exec(content),
            Some(("Widget".to_string(), "/opt/widget/run.sh".to_string()))
        );
        assert_eq!(parse_desktop_exec("[Other]\nName=X\nExec=y\n"), None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_json_parsing() {
        let json = "[{\"Name\":\"Old App\",\"Shortcut\":\"C:\\\\Users\\\\x\\\\Desktop\\\\Old App.lnk\",\"Target\":\"C:\\\\Gone\\\\app.exe\"}]";
        let items = parse_windows_shortcuts_json(json);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "Old App");
        assert_eq!(items[0].target, r"C:\Gone\app.exe");
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "live broken-shortcut scan of this machine (read-only)"]
    fn live_scan() {
        let items = scan_broken_shortcuts().expect("scan");
        for item in &items {
            println!("{} -> {} ({})", item.shortcut_path.display(), item.target, item.name);
        }
        println!("broken shortcuts: {}", items.len());
    }
}
