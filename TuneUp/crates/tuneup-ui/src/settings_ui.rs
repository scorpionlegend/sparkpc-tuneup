//! Settings tab wiring. Every preference is stored in the shared SQLite
//! database (settings table) and restored on launch. The Auto-Clean tab is
//! backed by the same OS scheduler as the Maintenance tab, and the Software
//! Updater mode mirrors the existing `software_auto_update` setting.

use std::path::PathBuf;
use std::sync::Mutex;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use tuneup_platform::{schedule, updater};
use tuneup_storage::Storage;

use crate::{MainWindow, SettingCheck, SettingOption};

const SETTING_ALLOWLIST: &str = "browser_cookie_allowlist";
const SETTING_UPDATE_MODE: &str = "software_update_mode";
const SETTING_SOFTWARE_AUTO_UPDATE: &str = "software_auto_update";
const SETTING_APP_UPDATE_MODE: &str = "app_update_mode";

// Pending app update shared between the callbacks and the post-UI install.
static PENDING_INFO: Mutex<Option<updater::UpdateInfo>> = Mutex::new(None);
static PENDING_INSTALLER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Called by `main` after the UI loop ends: runs a downloaded installer.
pub fn install_pending_update() {
    let path = PENDING_INSTALLER.lock().ok().and_then(|mut p| p.take());
    if let Some(path) = path {
        let _ = updater::install(&path);
    }
}

struct CheckSpec {
    key: &'static str,
    title: &'static str,
    detail: &'static str,
    default: &'static str,
}

struct OptionSpec {
    group: &'static str,
    value: &'static str,
    label: &'static str,
    default: &'static str,
}

const GENERAL_CHECKS: &[CheckSpec] = &[
    CheckSpec {
        key: "ui_notifications",
        title: "Desktop notifications",
        detail: "Allow SparkPC to show desktop notifications (for example when scheduled maintenance finishes).",
        default: "1",
    },
    CheckSpec {
        key: "ui_developer",
        title: "Developer settings",
        detail: "Show technical details such as database notes and raw identifiers.",
        default: "0",
    },
];

const AUTO_CLEAN_CHECKS: &[CheckSpec] = &[
    CheckSpec {
        key: "auto_clean_enabled",
        title: "Automatic Cleaning",
        detail: "Clean selected items on the schedule below.",
        default: "0",
    },
    CheckSpec {
        key: "auto_clean_junk",
        title: "Clean junk",
        detail: "Temporary files, app caches and thumbnail caches.",
        default: "1",
    },
    CheckSpec {
        key: "auto_clean_browser_cache",
        title: "Browser cache",
        detail: "Cached browser files (never passwords or bookmarks).",
        default: "1",
    },
    CheckSpec {
        key: "auto_clean_cookies",
        title: "Cookies",
        detail: "May sign you out of websites. Sites on the Browser Cleaner allowlist are kept.",
        default: "0",
    },
    CheckSpec {
        key: "auto_clean_history",
        title: "Browsing and download history",
        detail: "Browser history rows (bookmarks and downloaded files are never touched).",
        default: "0",
    },
];

const BROWSER_CHECKS: &[CheckSpec] = &[
    CheckSpec {
        key: "auto_clean_browser_chrome",
        title: "Google Chrome",
        detail: "",
        default: "1",
    },
    CheckSpec {
        key: "auto_clean_browser_firefox",
        title: "Mozilla Firefox",
        detail: "",
        default: "1",
    },
    CheckSpec {
        key: "auto_clean_browser_edge",
        title: "Microsoft Edge",
        detail: "",
        default: "1",
    },
    CheckSpec {
        key: "auto_clean_browser_opera",
        title: "Opera",
        detail: "",
        default: "1",
    },
];

const OVERVIEW_QUICK: &[CheckSpec] = &[
    CheckSpec {
        key: "overview_quick_auto_clean",
        title: "Auto-clean",
        detail: "Turn automatic cleaning on or off and set its schedule.",
        default: "1",
    },
    CheckSpec {
        key: "overview_quick_junk",
        title: "Junk cleaner",
        detail: "Free up your storage space.",
        default: "1",
    },
    CheckSpec {
        key: "overview_quick_privacy",
        title: "Browser cleaner",
        detail: "History, cookies, sessions and cache you choose to clear.",
        default: "1",
    },
];

const OVERVIEW_PROGRAMS: &[CheckSpec] = &[
    CheckSpec {
        key: "overview_programs_software",
        title: "Software updater",
        detail: "Update installed programs, or uninstall ones you no longer need.",
        default: "1",
    },
    CheckSpec {
        key: "overview_programs_drivers",
        title: "Driver updates",
        detail: "Signed drivers from Windows Update, matched to your hardware.",
        default: "1",
    },
];

const OVERVIEW_PROCESSES: &[CheckSpec] = &[CheckSpec {
    key: "overview_processes_startup",
    title: "Startup manager",
    detail: "Speed up sign-in by disabling apps you don't need at startup.",
    default: "1",
}];

const OVERVIEW_DISKS: &[CheckSpec] = &[CheckSpec {
    key: "overview_disks_registry",
    title: "Registry cleaner",
    detail: "Remove broken registry references, with a .reg backup first.",
    default: "1",
}];

const SHREDDER_CHECKS: &[CheckSpec] = &[CheckSpec {
    key: "shredder_enabled",
    title: "Shred files before deleting them",
    detail: "Overwrite file contents so deleted files cannot be recovered.",
    default: "0",
}];

const LANGUAGE_OPTIONS: &[OptionSpec] = &[OptionSpec {
    group: "ui_language",
    value: "EN",
    label: "English",
    default: "EN",
}];

const FREQUENCY_OPTIONS: &[OptionSpec] = &[
    OptionSpec {
        group: "auto_clean_frequency",
        value: "DAILY",
        label: "Daily",
        default: "WEEKLY",
    },
    OptionSpec {
        group: "auto_clean_frequency",
        value: "WEEKLY",
        label: "Weekly",
        default: "WEEKLY",
    },
];

const DAY_OPTIONS: &[OptionSpec] = &[
    OptionSpec { group: "auto_clean_day", value: "MON", label: "Mon", default: "SUN" },
    OptionSpec { group: "auto_clean_day", value: "TUE", label: "Tue", default: "SUN" },
    OptionSpec { group: "auto_clean_day", value: "WED", label: "Wed", default: "SUN" },
    OptionSpec { group: "auto_clean_day", value: "THU", label: "Thu", default: "SUN" },
    OptionSpec { group: "auto_clean_day", value: "FRI", label: "Fri", default: "SUN" },
    OptionSpec { group: "auto_clean_day", value: "SAT", label: "Sat", default: "SUN" },
    OptionSpec { group: "auto_clean_day", value: "SUN", label: "Sun", default: "SUN" },
];

const UNINSTALL_AFTER_OPTIONS: &[OptionSpec] = &[
    OptionSpec { group: "uninstall_simulator_after", value: "NEVER", label: "Never", default: "NEVER" },
    OptionSpec { group: "uninstall_simulator_after", value: "1D", label: "After 1 day", default: "NEVER" },
    OptionSpec { group: "uninstall_simulator_after", value: "1W", label: "After 1 week", default: "NEVER" },
    OptionSpec { group: "uninstall_simulator_after", value: "1M", label: "After 1 month", default: "NEVER" },
];

const UNUSED_AFTER_OPTIONS: &[OptionSpec] = &[
    OptionSpec { group: "app_uninstaller_unused", value: "1M", label: "After 1 month", default: "1M" },
    OptionSpec { group: "app_uninstaller_unused", value: "3M", label: "After 3 months", default: "1M" },
    OptionSpec { group: "app_uninstaller_unused", value: "6M", label: "After 6 months", default: "1M" },
];

const UPDATE_MODE_OPTIONS: &[OptionSpec] = &[
    OptionSpec {
        group: "software_update_mode",
        value: "AUTO",
        label: "Update automatically in the background",
        default: "MANUAL",
    },
    OptionSpec {
        group: "software_update_mode",
        value: "NOTIFY",
        label: "Pre-download updates",
        default: "MANUAL",
    },
    OptionSpec {
        group: "software_update_mode",
        value: "MANUAL",
        label: "I'll update manually",
        default: "MANUAL",
    },
];

const COOKIE_DELAY_OPTIONS: &[OptionSpec] = &[
    OptionSpec { group: "browser_cookies_delay", value: "ALWAYS", label: "Always clean", default: "ALWAYS" },
    OptionSpec { group: "browser_cookies_delay", value: "1D", label: "After 1 day", default: "ALWAYS" },
    OptionSpec { group: "browser_cookies_delay", value: "1W", label: "After 1 week", default: "ALWAYS" },
    OptionSpec { group: "browser_cookies_delay", value: "1M", label: "After 1 month", default: "ALWAYS" },
];

const HISTORY_DELAY_OPTIONS: &[OptionSpec] = &[
    OptionSpec { group: "browser_history_delay", value: "ALWAYS", label: "Always clean", default: "ALWAYS" },
    OptionSpec { group: "browser_history_delay", value: "1D", label: "After 1 day", default: "ALWAYS" },
    OptionSpec { group: "browser_history_delay", value: "1W", label: "After 1 week", default: "ALWAYS" },
    OptionSpec { group: "browser_history_delay", value: "1M", label: "After 1 month", default: "ALWAYS" },
];

const APP_UPDATE_MODE_OPTIONS: &[OptionSpec] = &[
    OptionSpec {
        group: SETTING_APP_UPDATE_MODE,
        value: "AUTO",
        label: "Update automatically",
        default: "MANUAL",
    },
    OptionSpec {
        group: SETTING_APP_UPDATE_MODE,
        value: "ON_CLOSE",
        label: "Check for updates when I open SparkPC and update when closed",
        default: "MANUAL",
    },
    OptionSpec {
        group: SETTING_APP_UPDATE_MODE,
        value: "MANUAL",
        label: "I'll update manually",
        default: "MANUAL",
    },
];

const SHRED_ALGORITHM_OPTIONS: &[OptionSpec] = &[
    OptionSpec { group: "shredder_algorithm", value: "RANDOM", label: "Random", default: "RANDOM" },
    OptionSpec { group: "shredder_algorithm", value: "ZERO", label: "Zeroes", default: "RANDOM" },
];

/// Every checkbox spec, for default lookup when a key is toggled.
fn check_spec(key: &str) -> Option<&'static CheckSpec> {
    GENERAL_CHECKS
        .iter()
        .chain(OVERVIEW_QUICK)
        .chain(OVERVIEW_PROGRAMS)
        .chain(OVERVIEW_PROCESSES)
        .chain(OVERVIEW_DISKS)
        .chain(AUTO_CLEAN_CHECKS)
        .chain(BROWSER_CHECKS)
        .chain(SHREDDER_CHECKS)
        .find(|s| s.key == key)
}

fn open_storage() -> Option<Storage> {
    let dir = tuneup_platform::data_dir()?;
    Storage::open(&dir.join("tuneup.sqlite3")).ok()
}

fn read(storage: &Storage, key: &str, default: &str) -> String {
    storage
        .setting(key)
        .ok()
        .flatten()
        .unwrap_or_else(|| default.to_string())
}

fn check_model(storage: &Storage, specs: &[CheckSpec]) -> ModelRc<SettingCheck> {
    let rows: Vec<SettingCheck> = specs
        .iter()
        .map(|s| SettingCheck {
            key: s.key.into(),
            title: s.title.into(),
            detail: s.detail.into(),
            checked: read(storage, s.key, s.default) == "1",
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn option_model(storage: &Storage, specs: &[OptionSpec]) -> ModelRc<SettingOption> {
    let rows: Vec<SettingOption> = specs
        .iter()
        .map(|o| {
            let current = read(storage, o.group, o.default);
            SettingOption {
                key: format!("{}|{}", o.group, o.value).into(),
                label: o.label.into(),
                active: current == o.value,
            }
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn allowlist(storage: &Storage) -> Vec<SharedString> {
    read(storage, SETTING_ALLOWLIST, "")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(SharedString::from)
        .collect()
}

fn apply_state(w: &MainWindow, storage: Option<&Storage>) {
    let Some(s) = storage else { return };    w.set_settings_general_rows(check_model(s, GENERAL_CHECKS));
    w.set_settings_language_options(option_model(s, LANGUAGE_OPTIONS));
    w.set_settings_undo_count(s.recent_actions(10_000).map_or(0, |v| v.len() as i32));
    w.set_settings_overview_quick(check_model(s, OVERVIEW_QUICK));
    w.set_settings_overview_programs(check_model(s, OVERVIEW_PROGRAMS));
    w.set_settings_overview_processes(check_model(s, OVERVIEW_PROCESSES));
    w.set_settings_overview_disks(check_model(s, OVERVIEW_DISKS));
    // Overview settings drive which quick actions the Dashboard shows.
    w.set_dashboard_show_junk(read(s, "overview_quick_junk", "1") == "1");
    w.set_dashboard_show_privacy(read(s, "overview_quick_privacy", "1") == "1");
    w.set_dashboard_show_software(read(s, "overview_programs_software", "1") == "1");
    w.set_dashboard_show_drivers(read(s, "overview_programs_drivers", "1") == "1");
    w.set_dashboard_show_startup(read(s, "overview_processes_startup", "1") == "1");
    w.set_dashboard_show_registry(read(s, "overview_disks_registry", "1") == "1");
    w.set_dashboard_show_auto_clean(read(s, "overview_quick_auto_clean", "1") == "1");
    w.set_settings_auto_clean_rows(check_model(s, AUTO_CLEAN_CHECKS));
    w.set_settings_auto_clean_browsers(check_model(s, BROWSER_CHECKS));
    w.set_settings_frequency_options(option_model(s, FREQUENCY_OPTIONS));
    w.set_settings_day_options(option_model(s, DAY_OPTIONS));
    w.set_settings_uninstall_after_options(option_model(s, UNINSTALL_AFTER_OPTIONS));
    w.set_settings_unused_after_options(option_model(s, UNUSED_AFTER_OPTIONS));
    w.set_settings_update_mode_options(option_model(s, UPDATE_MODE_OPTIONS));
    w.set_settings_cookie_delay_options(option_model(s, COOKIE_DELAY_OPTIONS));
    w.set_settings_history_delay_options(option_model(s, HISTORY_DELAY_OPTIONS));
    w.set_settings_shredder_rows(check_model(s, SHREDDER_CHECKS));
    w.set_settings_shred_algorithm_options(option_model(s, SHRED_ALGORITHM_OPTIONS));
    w.set_settings_allowlist(ModelRc::new(VecModel::from(allowlist(s))));
    // Auto-clean state is shared with the Dashboard widget.
    crate::dashboard_ui::refresh_auto_clean(w, s);
    w.set_settings_app_update_mode_options(option_model(s, APP_UPDATE_MODE_OPTIONS));
}

/// Re-read every persisted setting into the window. Used after changes made
/// outside the Settings page (for example the Dashboard Auto-clean widget).
pub(crate) fn refresh_all(w: &MainWindow) {
    if let Some(s) = open_storage() {
        apply_state(w, Some(&s));
    }
}

/// What to do after a successful update check.
#[derive(Clone, Copy, PartialEq)]
enum AfterCheck {
    Nothing,
    Download,
    Install,
}

fn start_check(w: &MainWindow, after: AfterCheck) {
    if w.get_settings_update_busy() {
        return;
    }
    w.set_settings_update_busy(true);
    w.set_settings_update_error(false);
    w.set_settings_update_status("Checking for updates…".into());
    let weak = w.as_weak();
    std::thread::spawn(move || {
        let result = updater::check();
        let _ = weak.upgrade_in_event_loop(move |w| {
            w.set_settings_update_busy(false);
            w.set_settings_update_checked(true);
            match result {
                Ok(Some(info)) => {
                    w.set_settings_update_available(true);
                    w.set_settings_update_status(
                        format!("Version {} is available.", info.version).into(),
                    );
                    if let Ok(mut pending) = PENDING_INFO.lock() {
                        *pending = Some(info);
                    }
                    match after {
                        AfterCheck::Download => start_download(&w, false),
                        AfterCheck::Install => start_download(&w, true),
                        AfterCheck::Nothing => {}
                    }
                }
                Ok(None) => {
                    w.set_settings_update_available(false);
                    w.set_settings_update_status("You're up to date!".into());
                }
                Err(e) => {
                    w.set_settings_update_available(false);
                    w.set_settings_update_error(true);
                    w.set_settings_update_status(e.into());
                }
            }
        });
    });
}

fn start_download(w: &MainWindow, install_when_done: bool) {
    let info = PENDING_INFO.lock().ok().and_then(|p| p.clone());
    let Some(info) = info else { return };
    if w.get_settings_update_busy() {
        return;
    }
    w.set_settings_update_busy(true);
    w.set_settings_update_error(false);
    w.set_settings_update_status("Downloading update…".into());
    let weak = w.as_weak();
    std::thread::spawn(move || {
        let dir = std::env::temp_dir().join("sparkpc-update");
        let progress_weak = weak.clone();
        let mut last_pct: i32 = -1;
        let result = updater::download(&info, &dir, move |done, total| {
            if total == 0 {
                return;
            }
            let pct = (done.saturating_mul(100) / total) as i32;
            if pct == last_pct {
                return;
            }
            last_pct = pct;
            let _ = progress_weak.upgrade_in_event_loop(move |w| {
                w.set_settings_update_status(format!("Downloading update… {pct}%").into());
            });
        });
        if let Ok(path) = &result {
            if let Ok(mut pending) = PENDING_INSTALLER.lock() {
                *pending = Some(path.clone());
            }
        }
        let _ = weak.upgrade_in_event_loop(move |w| {
            w.set_settings_update_busy(false);
            match result {
                Ok(_) if install_when_done && !cfg!(debug_assertions) => {
                    w.set_settings_update_status("Installing update…".into());
                    // Hiding the window ends the UI loop; main() then runs the
                    // installer once this process is done with the exe.
                    let _ = w.hide();
                }
                Ok(_) if install_when_done => {
                    w.set_settings_update_status(
                        "Update downloaded (development build: installation skipped).".into(),
                    );
                }
                Ok(_) => {
                    w.set_settings_update_status(
                        "Update downloaded. It will be installed when SparkPC is closed, or click Update now."
                            .into(),
                    );
                }
                Err(e) => {
                    w.set_settings_update_error(true);
                    w.set_settings_update_status(e.into());
                }
            }
        });
    });
}

/// Wires the Settings screen. Call once from `create_main_window`.
pub fn init_settings(window: &MainWindow) {
    {
        let storage = open_storage();
        apply_state(window, storage.as_ref());
    }

    // App update mode: act on launch the way AVG TuneUp does.
    {
        let mode = open_storage()
            .and_then(|s| s.setting(SETTING_APP_UPDATE_MODE).ok().flatten())
            .unwrap_or_else(|| "MANUAL".to_string());
        match mode.as_str() {
            "AUTO" => start_check(window, AfterCheck::Install),
            "ON_CLOSE" => start_check(window, AfterCheck::Download),
            _ => {}
        }
    }

    {
        let weak = window.as_weak();
        window.on_settings_toggle_check(move || {
            let Some(w) = weak.upgrade() else { return };
            let key = w.get_settings_toggle_key().to_string();
            if key.is_empty() {
                return;
            }
            if let Some(s) = open_storage() {
                let default = check_spec(&key).map_or("0", |spec| spec.default);
                let current = read(&s, &key, default);
                let next = if current == "1" { "0" } else { "1" };
                let _ = s.set_setting(&key, next);
                apply_state(&w, Some(&s));
            }
        });
    }

    {
        let weak = window.as_weak();
        window.on_settings_choose_option(move || {
            let Some(w) = weak.upgrade() else { return };
            let key = w.get_settings_option_key().to_string();
            let Some((group, value)) = key.split_once('|') else { return };
            if let Some(s) = open_storage() {
                let _ = s.set_setting(group, value);
                // Keep the Software page's auto-update toggle in sync.
                if group == SETTING_UPDATE_MODE {
                    let _ = s.set_setting(
                        SETTING_SOFTWARE_AUTO_UPDATE,
                        if value == "AUTO" { "1" } else { "0" },
                    );
                }
                apply_state(&w, Some(&s));
            }
            // Apply the newly chosen app update mode right away.
            if let Some((group, value)) = key.split_once('|') {
                if group == SETTING_APP_UPDATE_MODE {
                    match value {
                        "AUTO" => start_check(&w, AfterCheck::Install),
                        "ON_CLOSE" => start_check(&w, AfterCheck::Download),
                        _ => {}
                    }
                }
            }
        });
    }

    {
        let weak = window.as_weak();
        window.on_settings_allowlist_add(move || {
            let Some(w) = weak.upgrade() else { return };
            let site = w.get_settings_allowlist_input().trim().to_string();
            if site.is_empty() {
                return;
            }
            if let Some(s) = open_storage() {
                let mut sites = allowlist(&s);
                if !sites.iter().any(|existing| existing.as_str() == site) {
                    sites.push(SharedString::from(site));
                }
                let joined = sites
                    .iter()
                    .map(SharedString::as_str)
                    .collect::<Vec<_>>()
                    .join(",");
                let _ = s.set_setting(SETTING_ALLOWLIST, &joined);
                w.set_settings_allowlist_input("".into());
                apply_state(&w, Some(&s));
            }
        });
    }

    {
        let weak = window.as_weak();
        window.on_settings_allowlist_remove(move || {
            let Some(w) = weak.upgrade() else { return };
            let site = w.get_settings_allowlist_site().to_string();
            if site.is_empty() {
                return;
            }
            if let Some(s) = open_storage() {
                let joined = allowlist(&s)
                    .iter()
                    .map(SharedString::as_str)
                    .filter(|existing| *existing != site)
                    .collect::<Vec<_>>()
                    .join(",");
                let _ = s.set_setting(SETTING_ALLOWLIST, &joined);
                apply_state(&w, Some(&s));
            }
        });
    }

    {
        let weak = window.as_weak();
        window.on_settings_auto_clean_apply(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_settings_busy() {
                return;
            }
            w.set_settings_status("".into());
            w.set_settings_busy(true);

            let weak = weak.clone();
            std::thread::spawn(move || {
                let (enabled, frequency, day) = match open_storage() {
                    Some(s) => (
                        read(&s, "auto_clean_enabled", "0") == "1",
                        read(&s, "auto_clean_frequency", "WEEKLY"),
                        read(&s, "auto_clean_day", "SUN"),
                    ),
                    None => (false, "WEEKLY".to_string(), "SUN".to_string()),
                };
                let daily = frequency == "DAILY";
                let result = if enabled {
                    if daily {
                        schedule::set_daily_schedule()
                    } else {
                        schedule::set_weekly_schedule(&day)
                    }
                } else {
                    schedule::remove_schedule()
                };
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_settings_busy(false);
                    match result {
                        Ok(()) => {
                            if let Some(s) = open_storage() {
                                let _ = s.set_setting("auto_clean_frequency", &frequency);
                                let _ = s.set_setting("auto_clean_day", &day);
                            }
                            // Keep the Dashboard Auto-clean widget in sync.
                            refresh_all(&w);
                            let status = if enabled && daily {
                                format!(
                                    "Done — automatic cleaning scheduled daily at {} local time.",
                                    schedule::SCHEDULE_TIME
                                )
                            } else if enabled {
                                format!(
                                    "Done — automatic cleaning scheduled for {} at {} local time.",
                                    day,
                                    schedule::SCHEDULE_TIME
                                )
                            } else {
                                "Done — automatic cleaning schedule removed.".to_string()
                            };
                            w.set_settings_status(status.into());
                        }
                        Err(e) => w.set_settings_status(format!("Could not update the schedule: {e}").into()),
                    }
                });
            });
        });
    }

    {
        let weak = window.as_weak();
        window.on_settings_check_updates(move || {
            let Some(w) = weak.upgrade() else { return };
            start_check(&w, AfterCheck::Nothing);
        });
    }

    {
        let weak = window.as_weak();
        window.on_settings_install_update(move || {
            let Some(w) = weak.upgrade() else { return };
            let downloaded = PENDING_INSTALLER.lock().map(|p| p.is_some()).unwrap_or(false);
            if downloaded {
                if cfg!(debug_assertions) {
                    w.set_settings_update_status(
                        "Update downloaded (development build: installation skipped).".into(),
                    );
                } else {
                    let _ = w.hide();
                }
                return;
            }
            if w.get_settings_update_available() {
                start_download(&w, true);
            } else {
                start_check(&w, AfterCheck::Install);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    #[test]
    fn every_check_key_has_a_default() {
        for spec in GENERAL_CHECKS
            .iter()
            .chain(OVERVIEW_QUICK)
            .chain(OVERVIEW_PROGRAMS)
            .chain(OVERVIEW_PROCESSES)
            .chain(OVERVIEW_DISKS)
            .chain(AUTO_CLEAN_CHECKS)
            .chain(BROWSER_CHECKS)
            .chain(SHREDDER_CHECKS)
        {
            assert!(check_spec(spec.key).is_some(), "missing spec for {}", spec.key);
            assert!(spec.default == "0" || spec.default == "1");
        }
    }

    #[test]
    fn option_models_mark_exactly_one_active() {
        let s = Storage::open_in_memory().unwrap();
        let model = option_model(&s, DAY_OPTIONS);
        assert_eq!(model.row_count(), 7);
        assert_eq!(model.iter().filter(|o| o.active).count(), 1);
        // Default day is Sunday.
        assert_eq!(model.iter().find(|o| o.active).unwrap().label, "Sun");
    }
}
