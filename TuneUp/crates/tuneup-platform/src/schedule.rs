//! Weekly maintenance scheduling via each OS's native scheduler.
//!
//! The scheduled command is this executable with `--maintenance`, which
//! runs headless (clean safe cache/temp categories + save a health scan)
//! and logs the outcome. Schedules are per-user; removal is supported.

/// Local time the weekly run starts.
pub const SCHEDULE_TIME: &str = "03:00";

/// Valid day codes accepted by `set_weekly_schedule`.
pub const SCHEDULE_DAYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

fn valid_day(day: &str) -> bool {
    SCHEDULE_DAYS.contains(&day)
}

fn current_exe_string() -> Result<String, String> {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .map_err(|e| format!("Could not determine the Tune Up executable path: {e}"))
}

/// Whether a weekly Tune Up maintenance schedule is currently registered.
pub fn scheduled_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_enabled()
    }
    #[cfg(target_os = "linux")]
    {
        linux_enabled()
    }
    #[cfg(target_os = "macos")]
    {
        macos_enabled()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

/// Register (or replace) the daily schedule at [`SCHEDULE_TIME`] local time.
pub fn set_daily_schedule() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows_set_daily()
    }
    #[cfg(target_os = "linux")]
    {
        linux_set_calendar(&format!("*-*-* {SCHEDULE_TIME}:00"))
    }
    #[cfg(target_os = "macos")]
    {
        macos_set_internal(None)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        Err("Scheduling is not available on this platform.".to_string())
    }
}

/// Register (or replace) the weekly schedule for the given day code
/// ("MON".."SUN") at [`SCHEDULE_TIME`] local time.
pub fn set_weekly_schedule(day: &str) -> Result<(), String> {
    if !valid_day(day) {
        return Err(format!("Invalid schedule day: {day}"));
    }
    #[cfg(target_os = "windows")]
    {
        windows_set(day)
    }
    #[cfg(target_os = "linux")]
    {
        linux_set(day)
    }
    #[cfg(target_os = "macos")]
    {
        macos_set(day)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = day;
        Err("Scheduling is not available on this platform.".to_string())
    }
}

/// Remove the weekly schedule, if registered.
pub fn remove_schedule() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows_remove()
    }
    #[cfg(target_os = "linux")]
    {
        linux_remove()
    }
    #[cfg(target_os = "macos")]
    {
        macos_remove()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        Err("Scheduling is not available on this platform.".to_string())
    }
}

fn run_output(program: &str, args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("Could not run {program}: {e}"))
}

fn run_checked(program: &str, args: &[&str]) -> Result<String, String> {
    let output = run_output(program, args)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim().lines().next().unwrap_or("unknown error");
        return Err(format!("{program} {} failed: {detail}", args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

// ---------------------------------------------------------------------------
// Windows: Task Scheduler via schtasks.
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
const TASK_NAME: &str = "SparkPC Maintenance";
#[cfg(target_os = "windows")]
const OLD_TASK_NAME: &str = "TuneUp Maintenance";

#[cfg(target_os = "windows")]
fn windows_enabled() -> bool {
    [TASK_NAME, OLD_TASK_NAME].iter().any(|name| {
        run_output("schtasks", &["/Query", "/TN", name]).map_or(false, |o| o.status.success())
    })
}

#[cfg(target_os = "windows")]
fn windows_delete_task(name: &str) {
    let _ = run_output("schtasks", &["/Delete", "/TN", name, "/F"]);
}

#[cfg(target_os = "windows")]
fn windows_set(day: &str) -> Result<(), String> {
    let exe = current_exe_string()?;
    let tr = format!("\"{exe}\" --maintenance");
    run_checked(
        "schtasks",
        &[
            "/Create",
            "/TN",
            TASK_NAME,
            "/TR",
            &tr,
            "/SC",
            "WEEKLY",
            "/D",
            day,
            "/ST",
            SCHEDULE_TIME,
            "/F",
        ],
    )?;
    windows_delete_task(OLD_TASK_NAME);
    Ok(())
}

#[cfg(target_os = "windows")]
fn windows_set_daily() -> Result<(), String> {
    let exe = current_exe_string()?;
    let tr = format!("\"{exe}\" --maintenance");
    run_checked(
        "schtasks",
        &[
            "/Create",
            "/TN",
            TASK_NAME,
            "/TR",
            &tr,
            "/SC",
            "DAILY",
            "/ST",
            SCHEDULE_TIME,
            "/F",
        ],
    )?;
    windows_delete_task(OLD_TASK_NAME);
    Ok(())
}

#[cfg(target_os = "windows")]
fn windows_remove() -> Result<(), String> {
    // Deleting a missing task is fine (already removed).
    windows_delete_task(TASK_NAME);
    windows_delete_task(OLD_TASK_NAME);
    Ok(())
}

// ---------------------------------------------------------------------------
// Linux: systemd user service + timer.
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
const UNIT: &str = "sparkpc-maintenance";
#[cfg(target_os = "linux")]
const OLD_UNIT: &str = "tuneup-maintenance";

#[cfg(target_os = "linux")]
fn linux_unit_dir() -> Result<std::path::PathBuf, String> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| std::path::PathBuf::from(h).join(".config"))
        })
        .ok_or_else(|| "Could not determine the user config directory.".to_string())?;
    Ok(base.join("systemd").join("user"))
}

#[cfg(target_os = "linux")]
fn linux_enabled() -> bool {
    [UNIT, OLD_UNIT].iter().any(|unit| {
        run_output(
            "systemctl",
            &["--user", "is-enabled", &format!("{unit}.timer")],
        )
        .map_or(false, |o| {
            o.status.success()
                && String::from_utf8_lossy(&o.stdout).trim() == "enabled"
        })
    })
}

#[cfg(target_os = "linux")]
fn linux_delete_unit(unit: &str) {
    let _ = run_output(
        "systemctl",
        &["--user", "disable", "--now", &format!("{unit}.timer")],
    );
    if let Ok(dir) = linux_unit_dir() {
        let _ = std::fs::remove_file(dir.join(format!("{unit}.timer")));
        let _ = std::fs::remove_file(dir.join(format!("{unit}.service")));
    }
}

#[cfg(target_os = "linux")]
fn linux_set(day: &str) -> Result<(), String> {
    linux_set_calendar(&format!("{} *-*-* {SCHEDULE_TIME}:00", systemd_day(day)))
}

#[cfg(target_os = "linux")]
fn linux_set_calendar(calendar: &str) -> Result<(), String> {
    let exe = current_exe_string()?;
    let dir = linux_unit_dir()?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Could not create the systemd user directory: {e}"))?;
    let service = format!(
        "[Unit]\nDescription=SparkPC scheduled maintenance\n\n[Service]\nType=oneshot\nExecStart={exe} --maintenance\n"
    );
    let timer = format!(
        "[Unit]\nDescription=Run SparkPC maintenance on schedule\n\n[Timer]\nOnCalendar={calendar}\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n"
    );
    std::fs::write(dir.join(format!("{UNIT}.service")), service)
        .map_err(|e| format!("Could not write the service unit: {e}"))?;
    std::fs::write(dir.join(format!("{UNIT}.timer")), timer)
        .map_err(|e| format!("Could not write the timer unit: {e}"))?;
    run_checked("systemctl", &["--user", "daemon-reload"])?;
    run_checked(
        "systemctl",
        &["--user", "enable", "--now", &format!("{UNIT}.timer")],
    )?;
    // Migrate away from the pre-rename unit name, if present.
    linux_delete_unit(OLD_UNIT);
    let _ = run_output("systemctl", &["--user", "daemon-reload"]);
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn systemd_day(day: &str) -> &'static str {
    match day {
        "MON" => "Mon",
        "TUE" => "Tue",
        "WED" => "Wed",
        "THU" => "Thu",
        "FRI" => "Fri",
        "SAT" => "Sat",
        _ => "Sun",
    }
}

#[cfg(target_os = "linux")]
fn linux_remove() -> Result<(), String> {
    linux_delete_unit(UNIT);
    linux_delete_unit(OLD_UNIT);
    let _ = run_output("systemctl", &["--user", "daemon-reload"]);
    Ok(())
}

// ---------------------------------------------------------------------------
// macOS: launchd LaunchAgent plist.
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
const LABEL: &str = "com.sparkpc.maintenance";
#[cfg(target_os = "macos")]
const OLD_LABEL: &str = "com.tuneup.maintenance";

#[cfg(any(target_os = "macos", test))]
fn launchd_weekday(day: &str) -> i64 {
    match day {
        "SUN" => 0,
        "MON" => 1,
        "TUE" => 2,
        "WED" => 3,
        "THU" => 4,
        "FRI" => 5,
        _ => 6,
    }
}

#[cfg(target_os = "macos")]
fn macos_plist_path_for(label: &str) -> Result<std::path::PathBuf, String> {
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "Could not determine the home directory.".to_string())?;
    Ok(std::path::PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{label}.plist")))
}

#[cfg(target_os = "macos")]
fn macos_plist_path() -> Result<std::path::PathBuf, String> {
    macos_plist_path_for(LABEL)
}

#[cfg(target_os = "macos")]
fn macos_enabled() -> bool {
    [LABEL, OLD_LABEL]
        .iter()
        .any(|label| macos_plist_path_for(label).map_or(false, |p| p.is_file()))
}

#[cfg(target_os = "macos")]
fn macos_set(day: &str) -> Result<(), String> {
    macos_set_internal(Some(day))
}

#[cfg(target_os = "macos")]
fn macos_set_internal(day: Option<&str>) -> Result<(), String> {
    let exe = current_exe_string()?;
    let path = macos_plist_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create the LaunchAgents directory: {e}"))?;
    }
    let _ = run_output("launchctl", &["unload", &path.to_string_lossy()]);
    // Migrate away from the pre-rename label, if present.
    if let Ok(old_path) = macos_plist_path_for(OLD_LABEL) {
        let _ = run_output("launchctl", &["unload", &old_path.to_string_lossy()]);
        let _ = std::fs::remove_file(&old_path);
    }
    let value = match day {
        Some(day) => plist::plist!({
            "Label": LABEL,
            "ProgramArguments": [exe, "--maintenance".to_string()],
            "StartCalendarInterval": {
                "Weekday": launchd_weekday(day),
                "Hour": 3,
                "Minute": 0,
            },
            "RunAtLoad": false,
        }),
        None => plist::plist!({
            "Label": LABEL,
            "ProgramArguments": [exe, "--maintenance".to_string()],
            "StartCalendarInterval": {
                "Hour": 3,
                "Minute": 0,
            },
            "RunAtLoad": false,
        }),
    };
    plist::to_file_xml(&path, &value)
        .map_err(|e| format!("Could not write the launchd plist: {e}"))?;
    run_checked("launchctl", &["load", &path.to_string_lossy()])?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_remove() -> Result<(), String> {
    for label in [LABEL, OLD_LABEL] {
        if let Ok(path) = macos_plist_path_for(label) {
            let _ = run_output("launchctl", &["unload", &path.to_string_lossy()]);
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "live Task Scheduler registration on this machine (cleaned up after)"]
    fn live_schedule_round_trip() {
        let _ = remove_schedule();
        set_weekly_schedule("MON").expect("register weekly schedule");
        assert!(scheduled_enabled(), "schedule should be registered");
        remove_schedule().expect("remove schedule");
        assert!(!scheduled_enabled(), "schedule should be removed");
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "live Task Scheduler daily registration on this machine (cleaned up after)"]
    fn live_daily_schedule_round_trip() {
        let _ = remove_schedule();
        set_daily_schedule().expect("register daily schedule");
        assert!(scheduled_enabled(), "daily schedule should be registered");
        remove_schedule().expect("remove schedule");
        assert!(!scheduled_enabled(), "daily schedule should be removed");
    }

    #[test]
    fn day_validation_and_mappings() {
        assert!(valid_day("MON"));
        assert!(valid_day("SUN"));
        assert!(!valid_day("FUNDAY"));
        assert_eq!(systemd_day("WED"), "Wed");
        assert_eq!(systemd_day("SUN"), "Sun");
        assert_eq!(launchd_weekday("SUN"), 0);
        assert_eq!(launchd_weekday("MON"), 1);
        assert_eq!(launchd_weekday("SAT"), 6);
    }
}
