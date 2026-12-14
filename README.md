<p align="center">
  <a href="https://github.com/scorpionlegend/sparkpc-tuneup/releases/latest">
    <img src="docs/assets/banner.png" alt="SparkPC Tuneup" width="100%">
  </a>
</p>

<h1 align="center">SparkPC Tuneup</h1>

<p align="center">
  <strong>Frees up space and speeds up your PC.</strong><br>
  Clean junk, tame your startup, update drivers, and keep an eye on your system &mdash; all from one app.
</p>

<p align="center">
  <a href="https://github.com/scorpionlegend/sparkpc-tuneup/releases/latest">
    <img src="https://img.shields.io/badge/Download_for_free-Windows_%7C_macOS_%7C_Linux-e5383b?style=for-the-badge" alt="Download for free">
  </a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Built_with-Rust_%2B_Slint-2a303b" alt="Rust + Slint">
  <img src="https://img.shields.io/badge/Platforms-Windows_%7C_macOS_%7C_Linux-2a303b" alt="Windows, macOS, Linux">
  <img src="https://img.shields.io/badge/License-MIT-2a303b" alt="MIT license">
  <img src="https://img.shields.io/badge/Account-not_required-2a303b" alt="No account required">
</p>

---

## A faster, cleaner PC in one click

![SparkPC Tuneup dashboard](docs/screenshots/00-dashboard.png)

SparkPC Tuneup scans your PC, shows you what is actually slowing it down, and fixes it
&mdash; without hiding anything. Every finding is listed with a reason before anything is
touched, cleaning is always opt-in, and everything runs locally on your machine.

Hit **Quick clean** on the dashboard to clear the easy wins, or **Start scan** for the full
check with a health score.

## What it does

### Clean up your PC

- **Junk Cleaner** &mdash; clears leftover temporary and cache files, browser traces, Recent
  items, and broken shortcuts. Review each category first; nothing is deleted without your say-so.
- **Duplicate Finder** &mdash; finds identical files so you can review and remove the copies you
  don't need.
- **Registry Cleaner** &mdash; repairs only objectively broken references, and backs up every
  change to a `.reg` file first.
- **Privacy Cleaner** &mdash; removes browsing traces and other leftovers from your activity.
- **Data Shredder** &mdash; securely erases the files you choose with your preferred algorithm.

### Speed up your PC

- **Startup Manager** &mdash; reviews everything that starts with your PC from the real OS
  sources (registry and Startup folder on Windows, `.desktop` entries and LaunchAgents on
  Linux and macOS) and lets you disable what you don't need.
- **Performance Monitor** &mdash; live CPU and memory readings, with **Sleep** and **Resume**
  for the processes you don't need running right now.
- **Disk Analyzer** &mdash; shows what is really eating your disk space, folder by folder.

### Keep everything up to date

- **Software Manager** &mdash; uninstall programs you no longer use and update the ones you do.
- **Driver Updater** &mdash; finds signed, hardware-matched driver updates and installs them.

### Know what's going on

- **Network diagnostics** for when things are slow or disconnected.
- **Crash Monitor** &mdash; see which applications and services are failing.
- **Battery health** &mdash; design capacity vs. real maximum capacity, so you know when a
  battery is actually worn out.
- **Maintenance log** &mdash; a record of everything the app has done, so nothing is a mystery.

### Set it and forget it

- **Scheduled maintenance** &mdash; daily or weekly tune-ups, run by the OS scheduler.
- **Auto-Clean** with your own preferences, plus settings for the browser cleaner, shredder,
  and update mode.

### Make it yours

- **Customizable Dashboard** &mdash; the Dashboard starts empty: add widgets from the Widget
  gallery, remove them, resize them (square or rectangle), reorder them, and drag them into a
  new spot. Small widgets tile side by side; rectangles take the full row.

## Take a look

| | |
|---|---|
| ![Junk Cleaner](docs/screenshots/01-clean-junk.png) | ![Manage programs](docs/screenshots/02-manage-programs.png) |
| ![Optimize disks](docs/screenshots/03-optimize-disks.png) | ![Manage data](docs/screenshots/04-manage-data.png) |
| ![Driver updates](docs/screenshots/05-driver-updates.png) | ![System](docs/screenshots/06-system.png) |
| ![Settings](docs/screenshots/07-settings.png) | |

## Download

Grab the installer for your platform from the
[latest release](https://github.com/scorpionlegend/sparkpc-tuneup/releases/latest):

| Platform | Package |
|---|---|
| Windows 10 / 11 (64-bit) | `sparkpc_*_x64-setup.exe` (installer) or `sparkpc_*_x64_en-US.msi` |
| macOS (Apple Silicon) | `SparkPC-Tuneup.pkg` or `SparkPC.-.Tuneup_*_aarch64.dmg` |
| Debian / Ubuntu | `sparkpc_*_amd64.deb` |
| Fedora / RHEL | `sparkpc-*-1.x86_64.rpm` |
| Arch / Manjaro | `sparkpc_*_x86_64.tar.gz` + `PKGBUILD` |
| Any Linux (portable) | `sparkpc_*_x86_64.AppImage` |
| Flatpak | `SparkPC-Tuneup.flatpak` |

## System requirements

- **Windows** 10 or later (64-bit)
- **macOS** 11 or later (Apple Silicon)
- **Linux** 64-bit with glibc (DEB, RPM, AppImage, Pacman or Flatpak)

## Build from source

Requires a recent stable Rust toolchain.

```sh
cd TuneUp
cargo run -p tuneup-app     # build and run
cargo test --workspace     # run the test suite
cargo build --release      # optimized build
```

On Linux, Slint needs the usual font/X11 development packages &mdash; the exact list is in
`.github/workflows/release.yml`. Release installers for every platform are built by GitHub
Actions on `v*` tags.

## Private by design

- No account, no ads, no telemetry &mdash; everything runs on your machine.
- Scans and settings live in a local SQLite database under your user data folder
  (`%LOCALAPPDATA%\TuneUp`, `~/.local/share/tuneup`, or `~/Library/Application Support/TuneUp`).
- Cleaning never happens silently: findings are shown for review first, and registry fixes are
  backed up.

## License

[MIT](LICENSE) &mdash; use it, read it, change it.
