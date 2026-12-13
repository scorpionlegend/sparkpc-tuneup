# SparkPC - Tuneup

Cross-platform PC optimization and tune-up tool built with Rust + Slint:

- Junk and privacy cleaning (temp/cache files, browser traces, Recent items)
- Startup Manager with real OS integration (registry, .desktop, LaunchAgents)
- Performance Monitor with process Sleep/Resume
- Disk Analyzer and Duplicate Finder with review-before-delete
- Software manager with uninstall and winget program updates
- Driver updates through Windows Update (signed, hardware-matched)
- Network diagnostics, Crash Monitor, Battery health & maximum capacity
- Registry cleanup of objectively broken references, with .reg backups
- Maintenance action log and optional daily/weekly scheduled maintenance

The application lives in [`TuneUp/`](TuneUp/). Installers are built by
GitHub Actions on `v*` tags: Windows (NSIS + MSI), macOS (DMG + PKG),
Linux (DEB, RPM, AppImage, Pacman), and a Flatpak bundle.
