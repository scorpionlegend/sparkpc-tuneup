//! Recent crash discovery per platform.
//!
//! Windows: Reliability Records (Application Error / Hang, Windows Error
//! Reporting, bugchecks) from the last 30 days.
//! Linux: journal errors (priority <= 3) from the last 30 days.
//! macOS: ~/Library/Logs/DiagnosticReports/*.ips crash reports.
//! Details are truncated to the first lines; no full dumps are read.

use tuneup_core::CrashRecord;

/// Lookback window for crash records.
pub const LOOKBACK_DAYS: i64 = 30;

/// Fetch recent crashes/errors, newest first, capped at `limit`.
pub fn recent_crashes(limit: usize) -> Result<Vec<CrashRecord>, String> {
    #[cfg(target_os = "windows")]
    {
        windows_crashes(limit)
    }
    #[cfg(target_os = "linux")]
    {
        linux_crashes(limit)
    }
    #[cfg(target_os = "macos")]
    {
        macos_crashes(limit)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = limit;
        Err("Crash monitoring is not available on this platform.".to_string())
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn run_output(program: &str, args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("Could not run {program}: {e}"))
}

/// Parse "YYYY-MM-DD HH:MM:SS" (naive local wall time as reported by the
/// OS) into Unix seconds by treating the digits as UTC. Round-tripping
/// through the UI formatter reproduces the same digits.
#[cfg(any(target_os = "windows", target_os = "macos", test))]
fn parse_local_datetime(s: &str) -> Option<i64> {
    let mut parts = s.split_whitespace();
    let date = parts.next()?;
    let time = parts.next().unwrap_or("00:00:00");
    let mut ymd = date.split('-');
    let year: i64 = ymd.next()?.parse().ok()?;
    let month: i64 = ymd.next()?.parse().ok()?;
    let day: i64 = ymd.next()?.parse().ok()?;
    let mut hms = time.split(':');
    let hour: i64 = hms.next().unwrap_or("0").parse().unwrap_or(0);
    let min: i64 = hms.next().unwrap_or("0").parse().unwrap_or(0);
    let sec: i64 = hms.next().unwrap_or("0").parse().unwrap_or(0);
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + min * 60 + sec)
}

/// Days-from-civil algorithm (Howard Hinnant).
#[cfg(any(target_os = "windows", target_os = "macos", test))]
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(any(target_os = "linux", test))]
fn first_lines(text: &str, max_chars: usize) -> String {
    let joined = text
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .take(2)
        .collect::<Vec<_>>()
        .join(" | ");
    joined.chars().take(max_chars).collect()
}

// ---------------------------------------------------------------------------
// Windows: Reliability Records via PowerShell/CIM.
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
const RELIABILITY_SCRIPT: &str = r#"
$start = (Get-Date).AddDays(-30)
$src = @('Application Error','Application Hang','Windows Error Reporting','.NET Runtime','Microsoft-Windows-WER-SystemErrorReporting')
$recs = Get-CimInstance Win32_ReliabilityRecords -ErrorAction Stop |
    Where-Object { $_.TimeGenerated -ge $start -and $src -contains $_.SourceName } |
    Sort-Object TimeGenerated -Descending | Select-Object -First 50
$out = @()
foreach ($r in $recs) {
    $lines = @($r.Message -split "`r?`n" | Where-Object { $_.Trim() -ne "" } | Select-Object -First 2)
    $detail = ($lines -join " | ")
    if ($detail.Length -gt 300) { $detail = $detail.Substring(0, 300) }
    $out += [pscustomobject]@{
        Time = $r.TimeGenerated.ToString('yyyy-MM-dd HH:mm:ss')
        Source = [string]$r.SourceName
        Product = [string]$r.ProductName
        EventId = [int]$r.EventIdentifier
        Detail = $detail
    }
}
ConvertTo-Json -InputObject @($out) -Compress
"#;

#[cfg(target_os = "windows")]
fn windows_crashes(limit: usize) -> Result<Vec<CrashRecord>, String> {
    let output = run_output(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            RELIABILITY_SCRIPT,
        ],
    )?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim().lines().next().unwrap_or("unknown error");
        return Err(format!("Could not read reliability records: {detail}"));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut records = parse_windows_reliability_json(&stdout);
    records.truncate(limit);
    Ok(records)
}

#[cfg(any(target_os = "windows", test))]
fn parse_windows_reliability_json(stdout: &str) -> Vec<CrashRecord> {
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
            let source = get("Source");
            let product = get("Product");
            let detail = get("Detail");
            CrashRecord {
                when_unix: parse_local_datetime(&get("Time")).unwrap_or(0),
                app: if product.is_empty() { source.clone() } else { product },
                kind: windows_kind(&source, &detail).to_string(),
                detail,
                source,
            }
        })
        .filter(|r| r.when_unix > 0)
        .collect()
}

#[cfg(any(target_os = "windows", test))]
fn windows_kind(source: &str, detail: &str) -> &'static str {
    if source.contains("WER-SystemErrorReporting") || detail.to_lowercase().contains("bugcheck") {
        "System crash"
    } else if source == "Application Hang" {
        "App hang"
    } else if source == "Windows Error Reporting" {
        "Error report"
    } else {
        "App crash"
    }
}

// ---------------------------------------------------------------------------
// Linux: journal errors (priority <= 3), last 30 days, JSON output.
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn linux_crashes(limit: usize) -> Result<Vec<CrashRecord>, String> {
    let output = run_output(
        "journalctl",
        &[
            "-p", "0..3",
            "--since", "-30 days",
            "--no-pager",
            "-o", "json",
            "-n", &format!("{}", limit * 2),
        ],
    )?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim().lines().next().unwrap_or("unknown error");
        return Err(format!("Could not read the system journal: {detail}"));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut records = parse_journal_json(&stdout);
    records.truncate(limit);
    Ok(records)
}

#[cfg(any(target_os = "linux", test))]
fn parse_journal_json(stdout: &str) -> Vec<CrashRecord> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let get = |k: &str| {
            value
                .get(k)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let micros: i64 = value
            .get("__REALTIME_TIMESTAMP")
            .and_then(|v| v.as_str().unwrap_or("").parse().ok())
            .unwrap_or(0);
        let message = get("MESSAGE");
        if message.is_empty() {
            continue;
        }
        let mut app = get("SYSLOG_IDENTIFIER");
        if app.is_empty() {
            app = get("_SYSTEMD_UNIT");
        }
        if app.is_empty() {
            app = "System".to_string();
        }
        let lower = message.to_lowercase();
        let kind = if lower.contains("segfault") || lower.contains("core dumped") || lower.contains("crashed") {
            "App crash"
        } else {
            "System error"
        };
        out.push(CrashRecord {
            when_unix: micros / 1_000_000,
            app,
            kind: kind.to_string(),
            detail: first_lines(&message, 300),
            source: "journal".to_string(),
        });
    }
    // Journal emits oldest first; newest first for display.
    out.reverse();
    out
}

// ---------------------------------------------------------------------------
// macOS: DiagnosticReports .ips files.
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn macos_crashes(limit: usize) -> Result<Vec<CrashRecord>, String> {
    use std::time::{Duration, SystemTime};
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "Could not determine the home directory.".to_string())?;
    let dir = std::path::PathBuf::from(home)
        .join("Library")
        .join("Logs")
        .join("DiagnosticReports");
    let cutoff = SystemTime::now() - Duration::from_secs(LOOKBACK_DAYS as u64 * 86_400);

    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(read) = std::fs::read_dir(&dir) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().map_or(false, |e| e == "ips") {
                let fresh = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .map_or(false, |t| t >= cutoff);
                if fresh {
                    paths.push(path);
                }
            }
        }
    }
    paths.sort_by_key(|p| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH)
    });
    paths.reverse();

    let mut records = Vec::new();
    for path in paths.iter().take(limit) {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        if let Some(record) = parse_ips_report(&text, path) {
            records.push(record);
        }
    }
    Ok(records)
}

#[cfg(any(target_os = "macos", test))]
fn parse_ips_report(text: &str, path: &std::path::Path) -> Option<CrashRecord> {
    // The .ips header is a JSON object on the first line, followed by the
    // payload JSON. Extract string fields without a full JSON parse of
    // the (large) payload.
    let header = text.lines().next().unwrap_or("");
    let mut app = json_string_field(header, "app_name")
        .or_else(|| json_string_field(text, "app_name"))
        .unwrap_or_default();
    if app.is_empty() {
        app = path
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Unknown app".to_string());
    }
    let timestamp_raw = json_string_field(header, "timestamp")
        .unwrap_or_else(|| json_string_field(text, "timestamp").unwrap_or_default());
    let when_unix = parse_local_datetime(&timestamp_raw.replace('T', " ")).unwrap_or(0);
    let exception_type = json_string_field(text, "type").unwrap_or_default();
    let detail = if exception_type.is_empty() {
        "macOS crash report".to_string()
    } else {
        format!("Exception: {exception_type}")
    };
    Some(CrashRecord {
        when_unix,
        app,
        kind: "App crash".to_string(),
        detail,
        source: "DiagnosticReports".to_string(),
    })
}

#[cfg(any(target_os = "macos", test))]
fn json_string_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let after = after.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = after.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            _ => out.push(ch),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_datetime_round_trip_values() {
        assert_eq!(parse_local_datetime("2023-11-14 22:13:20"), Some(1_700_000_000));
        assert_eq!(parse_local_datetime("1970-01-01 00:00:00"), Some(0));
        assert_eq!(parse_local_datetime("2024-02-29 12:00:00"), Some(1_709_208_000));
        assert_eq!(parse_local_datetime("garbage"), None);
    }

    #[test]
    fn reliability_json_parses_and_classifies() {
        let json = "[{\"Time\":\"2026-11-26 09:56:28\",\"Source\":\"Application Error\",\"Product\":\"crashpad_handler.exe\",\"EventId\":1000,\"Detail\":\"Faulting application name: crashpad_handler.exe\"},{\"Time\":\"2026-11-20 11:16:07\",\"Source\":\"Microsoft-Windows-WER-SystemErrorReporting\",\"Product\":\"Windows\",\"EventId\":1001,\"Detail\":\"The computer has rebooted from a bugcheck.\"}]";
        let records = parse_windows_reliability_json(json);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].app, "crashpad_handler.exe");
        assert_eq!(records[0].kind, "App crash");
        assert_eq!(records[1].kind, "System crash");
        assert!(records[0].when_unix > 0);
    }

    #[test]
    fn journal_json_parses_newest_first() {
        let text = "{\"__REALTIME_TIMESTAMP\":\"1700000000000000\",\"MESSAGE\":\"segfault at 0\",\"SYSLOG_IDENTIFIER\":\"myapp\"}\n{\"__REALTIME_TIMESTAMP\":\"1700000100000000\",\"MESSAGE\":\"disk error\",\"_SYSTEMD_UNIT\":\"sshd.service\"}\n";
        let records = parse_journal_json(text);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].app, "sshd.service");
        assert_eq!(records[1].kind, "App crash");
        assert_eq!(records[1].when_unix, 1_700_000_000);
    }

    #[test]
    fn ips_header_fields_extract() {
        let text = "{\"app_name\":\"Widget\",\"timestamp\":\"2026-11-20 11:16:07 +0000\",\"app_version\":\"1.2\"}\n{\"exception\":{\"type\":\"EXC_CRASH (SIGABRT)\"}}\n";
        let record = parse_ips_report(text, std::path::Path::new("Widget-2026.ips")).expect("record");
        assert_eq!(record.app, "Widget");
        assert_eq!(record.kind, "App crash");
        assert!(record.detail.contains("EXC_CRASH"));
        assert!(record.when_unix > 0);
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "live reliability-records query on this machine"]
    fn live_crashes() {
        let records = recent_crashes(50).expect("reliability records");
        for r in &records {
            println!("{} [{}] {} — {}", r.when_unix, r.kind, r.app, r.detail);
        }
    }
}
