//! Self-update against GitHub Releases.
//!
//! Checks the latest published release of the project, downloads the
//! installer that matches this platform, and hands it to the OS installer.
//! Nothing is downloaded or installed unless the caller asks for it.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const REPO: &str = "scorpionlegend/sparkpc-tuneup";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const USER_AGENT: &str = "SparkPC-Tuneup-Updater";

/// A newer release found on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    /// Version without the leading "v", e.g. "0.1.7".
    pub version: String,
    /// Release tag, e.g. "v0.1.7".
    pub tag: String,
    pub notes: String,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
}

/// Compare dotted numeric versions: `is_newer("0.1.7", "0.1.6")` is true.
/// A leading "v" and non-numeric suffixes are ignored.
pub fn is_newer(remote: &str, local: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.trim()
            .trim_start_matches('v')
            .split('.')
            .map(|part| {
                part.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
            })
            .map(|digits| digits.parse().unwrap_or(0))
            .collect()
    };
    let (remote, local) = (parse(remote), parse(local));
    for i in 0..remote.len().max(local.len()) {
        let a = remote.get(i).copied().unwrap_or(0);
        let b = local.get(i).copied().unwrap_or(0);
        if a != b {
            return a > b;
        }
    }
    false
}

/// Installer file suffixes this platform prefers, best first.
fn wanted_suffixes() -> &'static [&'static str] {
    if cfg!(target_os = "windows") {
        &["-setup.exe", ".msi"]
    } else if cfg!(target_os = "macos") {
        &[".pkg", ".dmg"]
    } else {
        &[".AppImage", ".deb", ".rpm", ".flatpak"]
    }
}

fn pick_asset(assets: &[(String, String, u64)]) -> Option<(String, String, u64)> {
    for suffix in wanted_suffixes() {
        if let Some(asset) = assets.iter().find(|(name, _, _)| name.ends_with(suffix)) {
            return Some(asset.clone());
        }
    }
    None
}

/// Ask GitHub for the latest release. `Ok(None)` means this build is current.
pub fn check() -> Result<Option<UpdateInfo>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let response = ureq::get(&url)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    let body: serde_json::Value = response
        .into_json()
        .map_err(|e| format!("Unreadable update response: {e}"))?;

    let tag = body
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let version = tag.trim_start_matches('v').to_string();
    if version.is_empty() || !is_newer(&version, CURRENT_VERSION) {
        return Ok(None);
    }
    let notes = body
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let assets: Vec<(String, String, u64)> = body
        .get("assets")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|a| {
                    Some((
                        a.get("name")?.as_str()?.to_string(),
                        a.get("browser_download_url")?.as_str()?.to_string(),
                        a.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    match pick_asset(&assets) {
        Some((asset_name, asset_url, asset_size)) => Ok(Some(UpdateInfo {
            version,
            tag,
            notes,
            asset_name,
            asset_url,
            asset_size,
        })),
        None => Err(format!(
            "Version {version} is available but has no installer for this platform."
        )),
    }
}

/// Download the installer into `dir`, reporting `(done, total)` bytes.
pub fn download(
    info: &UpdateInfo,
    dir: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let dest = dir.join(&info.asset_name);
    let response = ureq::get(&info.asset_url)
        .set("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(60))
        .call()
        .map_err(|e| format!("Download failed: {e}"))?;
    let total = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(info.asset_size);
    let mut reader = response.into_reader();
    let mut file =
        std::fs::File::create(&dest).map_err(|e| format!("Cannot write {}: {e}", dest.display()))?;
    let mut buf = [0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("Cannot write {}: {e}", dest.display()))?;
        done += n as u64;
        progress(done, total);
    }
    file.flush()
        .map_err(|e| format!("Cannot write {}: {e}", dest.display()))?;
    Ok(dest)
}

/// Hand the downloaded installer to the OS. The caller is expected to exit
/// right after this returns (the installer replaces this executable).
pub fn install(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("The downloaded installer is missing.".to_string());
    }
    install_platform(path)
}

#[cfg(target_os = "windows")]
fn install_platform(path: &Path) -> Result<(), String> {
    let path_str = path.to_string_lossy().to_string();
    let is_msi = path
        .extension()
        .map(|e| e.eq_ignore_ascii_case("msi"))
        .unwrap_or(false);
    let mut command = if is_msi {
        let mut c = std::process::Command::new("msiexec");
        c.args(["/i", &path_str, "/qn", "/norestart"]);
        c
    } else {
        // NSIS: /S is silent. `start /B` detaches so the installer keeps
        // running after this process exits and releases the exe file.
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", "/B", &path_str, "/S"]);
        c
    };
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not start the installer: {e}"))
}

#[cfg(target_os = "macos")]
fn install_platform(path: &Path) -> Result<(), String> {
    // `open` launches Installer.app for .pkg or mounts the .dmg; the system
    // installer handles privileges and the final replacement.
    std::process::Command::new("open")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open the installer: {e}"))
}

#[cfg(target_os = "linux")]
fn install_platform(path: &Path) -> Result<(), String> {
    let name = path.to_string_lossy().to_string();
    // An AppImage can simply replace itself.
    if let Ok(appimage) = std::env::var("APPIMAGE") {
        if name.ends_with(".AppImage") {
            std::fs::copy(path, &appimage)
                .map_err(|e| format!("Could not replace {appimage}: {e}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &appimage,
                    std::fs::Permissions::from_mode(0o755),
                );
            }
            return Ok(());
        }
    }
    // Packages need root: use pkexec when available, otherwise show the file.
    let mut command = if name.ends_with(".deb") {
        let mut c = std::process::Command::new("pkexec");
        c.args(["apt-get", "install", "-y", &name]);
        c
    } else if name.ends_with(".rpm") {
        let mut c = std::process::Command::new("pkexec");
        c.args(["rpm", "-U", &name]);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(&name);
        c
    };
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not start the installer: {e}"))
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn install_platform(_path: &Path) -> Result<(), String> {
    Err("Automatic updates are not supported on this platform.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        assert!(is_newer("0.1.7", "0.1.6"));
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("0.1.6", "0.1.6"));
        assert!(!is_newer("v0.1.6", "0.1.7"));
        assert!(!is_newer("0.1.6-beta", "0.1.6"));
    }

    #[test]
    fn picks_the_best_asset_for_this_platform() {
        let assets = vec![
            ("notes.txt".to_string(), "u1".to_string(), 1),
            ("sparkpc_0.1.7_amd64.deb".to_string(), "u2".to_string(), 2),
            ("sparkpc_0.1.7_x64-setup.exe".to_string(), "u3".to_string(), 3),
            ("sparkpc_0.1.7_x86_64.AppImage".to_string(), "u4".to_string(), 4),
            ("sparkpc_0.1.7_x64_en-US.msi".to_string(), "u5".to_string(), 5),
            ("SparkPC-Tuneup.pkg".to_string(), "u6".to_string(), 6),
            ("SparkPC-Tuneup.dmg".to_string(), "u7".to_string(), 7),
            ("SparkPC-Tuneup.flatpak".to_string(), "u8".to_string(), 8),
        ];
        let picked = pick_asset(&assets).unwrap();
        if cfg!(target_os = "windows") {
            assert_eq!(picked.1, "u3");
        } else if cfg!(target_os = "macos") {
            assert_eq!(picked.1, "u6");
        } else {
            assert_eq!(picked.1, "u4");
        }
    }
}
