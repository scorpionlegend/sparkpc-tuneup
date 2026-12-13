//! Process sleep (suspend/resume), AVG Sleep Mode style.
//!
//! Windows: NtSuspendProcess/NtResumeProcess via a PowerShell P/Invoke
//! script. Processes with a main window (foreground/UI apps) are refused
//! so an accidental click cannot freeze the desktop or the app itself.
//! Linux/macOS: SIGSTOP/SIGCONT via `kill`.

fn validate(pid: u32) -> Result<(), String> {
    if pid <= 4 {
        return Err("Refusing to suspend a system process.".to_string());
    }
    if pid == std::process::id() {
        return Err("Refusing to suspend Tune Up itself.".to_string());
    }
    Ok(())
}

/// Suspend (freeze) a background process by pid.
pub fn suspend_process(pid: u32) -> Result<String, String> {
    validate(pid)?;
    #[cfg(target_os = "windows")]
    {
        windows_suspend(pid, true)
    }
    #[cfg(target_os = "linux")]
    {
        kill_signal(pid, "-STOP")
    }
    #[cfg(target_os = "macos")]
    {
        kill_signal(pid, "-STOP")
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        Err("Process sleep is not available on this platform.".to_string())
    }
}

/// Resume a previously suspended process.
pub fn resume_process(pid: u32) -> Result<String, String> {
    validate(pid)?;
    #[cfg(target_os = "windows")]
    {
        windows_suspend(pid, false)
    }
    #[cfg(target_os = "linux")]
    {
        kill_signal(pid, "-CONT")
    }
    #[cfg(target_os = "macos")]
    {
        kill_signal(pid, "-CONT")
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        Err("Process sleep is not available on this platform.".to_string())
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn kill_signal(pid: u32, signal: &str) -> Result<String, String> {
    let output = std::process::Command::new("kill")
        .args([signal, &pid.to_string()])
        .output()
        .map_err(|e| format!("Could not run kill: {e}"))?;
    if output.status.success() {
        Ok(format!("Process {pid} signalled ({signal})."))
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim().lines().next().unwrap_or("unknown error");
        Err(format!("kill {signal} {pid} failed: {detail}"))
    }
}

#[cfg(target_os = "windows")]
fn windows_suspend(pid: u32, suspend: bool) -> Result<String, String> {
    let action = if suspend { "NtSuspendProcess" } else { "NtResumeProcess" };
    let window_check = if suspend {
        "if ($p.MainWindowHandle -ne 0) { exit 40 }\n"
    } else {
        ""
    };
    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
try {{ $p = Get-Process -Id {pid} -ErrorAction Stop }} catch {{ exit 43 }}
{window_check}$src = 'using System; using System.Runtime.InteropServices; public static class SleepNative {{ [DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr h); [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr h); [DllImport("kernel32.dll", SetLastError=true)] public static extern IntPtr OpenProcess(uint access, bool inherit, int pid); [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h); }}'
try {{ Add-Type -TypeDefinition $src -ErrorAction Stop }} catch {{ exit 44 }}
$h = [SleepNative]::OpenProcess(0x0800, $false, {pid})
if ($h -eq [IntPtr]::Zero) {{ exit 41 }}
$r = [SleepNative]::{action}($h)
[void][SleepNative]::CloseHandle($h)
if ($r -ne 0) {{ exit 42 }}
exit 0
"#
    );
    let output = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .output()
        .map_err(|e| format!("Could not run the sleep script: {e}"))?;
    match output.status.code() {
        Some(0) => Ok(format!(
            "Process {pid} {}",
            if suspend { "suspended (sleeping)." } else { "resumed." }
        )),
        Some(40) => Err(
            "That process has a window (it is a foreground app). Minimize/close it first, or use End task in Task Manager."
                .to_string(),
        ),
        Some(41) => Err(format!(
            "Access was denied for process {pid} (it may run as administrator or as the system). Only your own background apps can sleep."
        )),
        Some(43) => Err(format!("Process {pid} no longer exists.")),
        Some(code) => Err(format!(
            "Sleep/resume failed (code {code}) for process {pid}."
        )),
        None => Err(format!("Sleep/resume of process {pid} was terminated unexpectedly.")),
    }
}

#[cfg(target_os = "windows")]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_system_and_own_pids() {
        assert!(validate(0).is_err());
        assert!(validate(4).is_err());
        assert!(validate(std::process::id()).is_err());
    }

    #[test]
    #[ignore = "live suspend/resume of a spawned sleeper process"]
    fn live_suspend_resume_round_trip() {
        let mut child = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 60"])
            .spawn()
            .expect("spawn sleeper");
        let pid = child.id();
        std::thread::sleep(std::time::Duration::from_millis(800));
        let suspended = suspend_process(pid);
        let resumed = resume_process(pid);
        let _ = child.kill();
        let _ = child.wait();
        suspended.expect("suspend sleeper");
        resumed.expect("resume sleeper");
    }
}
