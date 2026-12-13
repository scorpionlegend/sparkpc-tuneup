# Tune Up

Cross-platform device maintenance and optimization suite written in Rust with a Slint GUI.
No Electron, web view, or JavaScript.

**Status: Phase 3 (Scan Center).** Shell, navigation, design system, a Dashboard with live, read-only readings
(processor, memory/swap, storage volumes, battery where detectable, OS details) and a Scan Center.
All other modules show an honest "not implemented yet" page and perform no actions.
Battery detection works on Windows/Linux/macOS; Android/iOS report "not available yet".

## Scan Center and health score

Scans are on demand, read-only, cancellable, and run on a worker thread. Each check is a `Check` in
`tuneup-scanner`: memory use, storage free space (per fixed volume), temporary-file size (bounded walk, never
follows symlinks, nothing deleted), battery capacity health, and uptime. Completed scans are saved to a local
SQLite database (`%LOCALAPPDATA%\TuneUp`, `~/.local/share/tuneup`, or `~/Library/Application Support/TuneUp`).

Score = 100 minus the penalty points of findings (each listed in the UI with its rule). A category removes at
most 30 points. Skipped/failed/cancelled categories are not scored; if nothing can be scored there is no score.
85+ good, 60-84 needs attention, below 60 poor. Rules live in `tuneup-scanner/src/checks.rs` and `tuneup-core/src/scan.rs`.
No cleanup actions exist yet.

## Layout

| Path | Purpose |
|---|---|
| `apps/tuneup-app` | Binary (`tuneup`). Thin entry point. |
| `crates/tuneup-core` | Platform-independent domain types (modules, system snapshot, scan findings, health score). No UI, no OS calls. |
| `crates/tuneup-platform` | OS queries (device info, data directory). Per-OS code goes in `cfg`-gated submodules. |
| `crates/tuneup-scanner` | Scan runner, progress/cancellation, read-only checks, bounded directory walker. |
| `crates/tuneup-storage` | SQLite (bundled) scan history and settings, versioned schema. |
| `crates/tuneup-ui` | Compiles `ui/` with Slint and binds it to core/platform data. |
| `ui/` | Slint sources: `styles/theme.slint` (design tokens), `components/`, `screens/`, `app.slint`. |
| `platforms/` | Reserved for packaging/entry code for Android and iOS. |

Further crates (cleaner, drivers, ...) will be added as their phases begin.

## Build, run, test

Requires a recent stable Rust toolchain.

```
cargo build
cargo run -p tuneup-app
cargo test
cargo build --release
```

## Responsive navigation

- Window >= 900 px: full sidebar
- 600-900 px: compact sidebar
- < 600 px, and always on Android/iOS: touch-sized bottom navigation
