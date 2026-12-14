// GUI subsystem in every build: launching the app must never allocate a
// visible console/terminal window (debug builds included).
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use slint::ComponentHandle;

fn main() -> Result<(), slint::PlatformError> {
    // Headless weekly maintenance, invoked by the OS scheduler.
    if std::env::args().skip(1).any(|a| a == "--maintenance") {
        tuneup_ui::run_scheduled_maintenance();
        return Ok(());
    }
    let window = tuneup_ui::create_main_window()?;
    // Development aid: `--page=N` opens a specific page, used to capture
    // documentation screenshots without driving the UI. Not in release builds.
    #[cfg(debug_assertions)]
    if let Some(page) = std::env::args()
        .skip(1)
        .find_map(|a| a.strip_prefix("--page=").and_then(|n| n.parse::<i32>().ok()))
    {
        window.set_current_page(page);
    }
    window.run()?;
    // If an update was downloaded (auto-update, install-on-close or the
    // Update now button), hand it to the OS installer now that the UI is gone.
    tuneup_ui::install_pending_update();
    Ok(())
}
