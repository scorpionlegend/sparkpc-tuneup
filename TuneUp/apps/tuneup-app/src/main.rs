#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

use slint::ComponentHandle;

fn main() -> Result<(), slint::PlatformError> {
    // Headless weekly maintenance, invoked by the OS scheduler.
    if std::env::args().skip(1).any(|a| a == "--maintenance") {
        tuneup_ui::run_scheduled_maintenance();
        return Ok(());
    }
    let window = tuneup_ui::create_main_window()?;
    window.run()
}
