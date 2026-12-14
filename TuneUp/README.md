# SparkPC Tuneup

Cross-platform device maintenance and optimization suite written in Rust with a Slint GUI.
No Electron, web view, or JavaScript.

The product overview, screenshots, and downloads live in the
[root README](../README.md). This file covers the workspace itself.

## Layout

| Path | Purpose |
|---|---|
| `apps/tuneup-app` | Binary (`sparkpc`). Thin entry point. |
| `crates/tuneup-core` | Platform-independent domain types (modules, system snapshot, scan findings, health score). No UI, no OS calls. |
| `crates/tuneup-platform` | OS queries and actions (system info, drivers, registry, startup, scheduling, updates, ...). Per-OS code lives in `cfg`-gated submodules; every child process goes through `hidden_command()` so no console window ever flashes. |
| `crates/tuneup-scanner` | Scan runner, progress/cancellation, read-only checks, bounded directory walker. |
| `crates/tuneup-storage` | SQLite (bundled) history and settings, versioned schema. |
| `crates/tuneup-cleaner` | Junk, browser, registry, duplicate and shredder logic. |
| `crates/tuneup-performance` | Process sleep/resume and performance helpers. |
| `crates/tuneup-ui` | Compiles `ui/` with Slint and binds it to core/platform data. |
| `ui/` | Slint sources: `styles/theme.slint` (design tokens), `components/`, `screens/`, `app.slint`. |
| `packaging/` | Flatpak manifest and other packaging files. |

## Build, run, test

Requires a recent stable Rust toolchain.

```
cargo build
cargo run -p tuneup-app
cargo test --workspace
cargo build --release
```

Note: on Windows the app is a GUI-subsystem binary in every build, so `cargo run`
does not show console output (debug builds included) -- this is deliberate so
launching the app never opens a terminal window.

## Window and navigation

- Fixed 1010x680 frameless window with custom minimize/close controls and a
  hover-expand sidebar (icons only when collapsed).
- Hubs: Dashboard, Clean junk, Manage programs, Optimize disks, Manage data,
  Driver updates, System, plus Settings pinned at the bottom.
- Narrow/mobile layouts use a touch-sized bottom navigation instead of the sidebar.

## Data

Settings, scan history, and the maintenance log are stored in `tuneup.sqlite3`
under the per-user data directory (`%LOCALAPPDATA%\TuneUp`,
`~/.local/share/tuneup`, or `~/Library/Application Support/TuneUp`).
