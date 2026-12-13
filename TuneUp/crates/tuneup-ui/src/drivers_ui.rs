//! Drivers tab wiring: scans connected devices/drivers locally, searches
//! Windows Update online for available driver updates (Windows), and
//! installs a selected update through the Windows Update Agent elevated.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_core::{DriverDevice, DriverUpdateOffer};
use tuneup_platform::drivers;

use crate::{DriverDeviceRow, DriverUpdateRow, MainWindow};

fn device_kind(status: &str) -> i32 {
    if status.eq_ignore_ascii_case("Problem") {
        3
    } else if status.eq_ignore_ascii_case("Started")
        || status.eq_ignore_ascii_case("Bound")
    {
        1
    } else {
        0
    }
}

fn to_device_row(d: &DriverDevice) -> DriverDeviceRow {
    let detail = if d.manufacturer.is_empty() {
        d.class_name.clone()
    } else if d.class_name.is_empty() {
        d.manufacturer.clone()
    } else {
        format!("{} · {}", d.class_name, d.manufacturer)
    };
    let mut driver = String::new();
    if !d.driver_package.is_empty() {
        driver.push_str(&d.driver_package);
    }
    if !d.driver_version.is_empty() {
        if !driver.is_empty() {
            driver.push_str(" · ");
        }
        driver.push_str(&d.driver_version);
    }
    if driver.is_empty() {
        driver = "Driver not reported".to_string();
    }
    DriverDeviceRow {
        id: d.id.clone().into(),
        name: d.name.clone().into(),
        detail: detail.into(),
        status: d.status.clone().into(),
        kind: device_kind(&d.status),
        driver: driver.into(),
    }
}

fn version_only(s: &str) -> String {
    // "08/14/2024 1.52.831.832" -> "1.52.831.832"; single token passes through.
    s.split_whitespace().last().unwrap_or("").to_string()
}

fn date_only(s: &str) -> String {
    let first = s.split_whitespace().next().unwrap_or("");
    if first.contains('/') {
        first.to_string()
    } else {
        String::new()
    }
}

/// Match a Windows Update offer to a scanned device by driver model.
/// Exact (case-insensitive) name match, or a long device name contained
/// in the model string. No match means the offer stands alone.
fn matched_device<'a>(
    u: &DriverUpdateOffer,
    devices: &'a [DriverDevice],
) -> Option<&'a DriverDevice> {
    if u.model.is_empty() {
        return None;
    }
    let model = u.model.to_lowercase();
    devices.iter().find(|d| {
        let name = d.name.to_lowercase();
        name == model || (name.len() >= 10 && model.contains(&name))
    })
}

fn to_update_row(
    u: &DriverUpdateOffer,
    devices: &[DriverDevice],
    selected: &std::collections::HashSet<String>,
) -> DriverUpdateRow {
    let matched = matched_device(u, devices);
    let installed_version = matched.map_or_else(String::new, |d| version_only(&d.driver_version));
    let versions = match (!installed_version.is_empty(), !u.version.is_empty()) {
        (true, true) => format!("{installed_version} → {}", u.version),
        (true, false) => format!("Installed {installed_version}"),
        (false, true) => format!("New: {}", u.version),
        (false, false) => "Update available".to_string(),
    };
    let mut detail_parts: Vec<String> = Vec::new();
    if !u.manufacturer.is_empty() {
        detail_parts.push(u.manufacturer.clone());
    }
    if !u.model.is_empty() {
        detail_parts.push(u.model.clone());
    } else if !u.class_name.is_empty() {
        detail_parts.push(u.class_name.clone());
    }
    DriverUpdateRow {
        id: u.id.clone().into(),
        title: u.title.clone().into(),
        detail: detail_parts.join(" · ").into(),
        version: u.version.clone().into(),
        date: u.date.clone().into(),
        device: matched.map_or_else(String::new, |d| d.name.clone()).into(),
        versions: versions.into(),
        selected: selected.contains(&u.id),
        installed_version: installed_version.into(),
        installed_date: matched
            .map_or_else(String::new, |d| date_only(&d.driver_version))
            .into(),
        installed_provider: matched.map_or_else(String::new, |d| d.manufacturer.clone()).into(),
        driver_package: matched.map_or_else(String::new, |d| d.driver_package.clone()).into(),
        available_provider: u.manufacturer.clone().into(),
    }
}

fn empty_update_row() -> DriverUpdateRow {
    DriverUpdateRow {
        id: "".into(),
        title: "".into(),
        detail: "".into(),
        version: "".into(),
        date: "".into(),
        device: "".into(),
        versions: "".into(),
        selected: false,
        installed_version: "".into(),
        installed_date: "".into(),
        installed_provider: "".into(),
        driver_package: "".into(),
        available_provider: "".into(),
    }
}

fn update_rows(
    offers: &[DriverUpdateOffer],
    devices: &[DriverDevice],
    selected: &std::collections::HashSet<String>,
) -> Vec<DriverUpdateRow> {
    offers.iter().map(|u| to_update_row(u, devices, selected)).collect()
}

/// Re-render the offers list + selection counters + selected detail from
/// the current state. `keep_selected_id` picks the detail row (falls back
/// to the first offer).
fn refresh_offer_rows(
    w: &MainWindow,
    offers: &[DriverUpdateOffer],
    devices: &[DriverDevice],
    selected: &std::collections::HashSet<String>,
    keep_selected_id: &str,
) {
    w.set_drivers_updates(ModelRc::new(VecModel::from(update_rows(
        offers, devices, selected,
    ))));
    w.set_drivers_offers_total(offers.len() as i32);
    let selected_count = offers.iter().filter(|o| selected.contains(&o.id)).count();
    w.set_drivers_selected_count(selected_count as i32);
    w.set_drivers_select_all_offers(
        !offers.is_empty() && selected_count == offers.len(),
    );
    let detail = offers
        .iter()
        .find(|o| o.id == keep_selected_id)
        .or_else(|| offers.first())
        .map(|u| to_update_row(u, devices, selected));
    w.set_drivers_selected_update(detail.unwrap_or_else(empty_update_row));
}

fn device_rows(devices: &[DriverDevice]) -> Vec<DriverDeviceRow> {
    devices.iter().map(to_device_row).collect()
}

fn wait_min_visible(started: Instant, min: Duration) {
    let elapsed = started.elapsed();
    if elapsed < min {
        std::thread::sleep(min - elapsed);
    }
}

/// Run an installation on a worker thread, then refresh the offers list
/// from Windows Update and re-render. Callers set the busy flags first.
fn spawn_install(
    weak: slint::Weak<MainWindow>,
    offers: Arc<Mutex<Vec<DriverUpdateOffer>>>,
    devices: Arc<Mutex<Vec<DriverDevice>>>,
    selected: Arc<Mutex<HashSet<String>>>,
    targets: Vec<(String, i64)>,
) {
    std::thread::spawn(move || {
        let target_count = targets.len();
        let install_result = drivers::install_driver_updates(&targets);
        let (detail_text, success) = match &install_result {
            Ok(msg) => (msg.clone(), true),
            Err(e) => (e.clone(), false),
        };
        crate::append_action_log(
            "driver-install",
            "Driver update install",
            &format!("{detail_text} ({target_count} update(s) requested)"),
            success,
        );
        // Refresh the offers list so installed updates disappear from it.
        let refreshed = match &install_result {
            Ok(_) => Some(drivers::search_driver_updates()),
            Err(_) => None,
        };
        let _ = weak.upgrade_in_event_loop(move |w| {
            w.set_drivers_installing(false);
            match refreshed {
                Some(Ok(list)) => {
                    let remaining = list.len();
                    let keep = w.get_drivers_selected_update().id.to_string();
                    {
                        let ids: HashSet<String> =
                            list.iter().map(|o| o.id.clone()).collect();
                        selected.lock().unwrap().retain(|id| ids.contains(id));
                    }
                    let devices_now = devices.lock().unwrap().clone();
                    let selected_now = selected.lock().unwrap().clone();
                    *offers.lock().unwrap() = list.clone();
                    refresh_offer_rows(&w, &list, &devices_now, &selected_now, &keep);
                    w.set_drivers_searched_online(true);
                    let base = install_result.clone().unwrap_or_default();
                    let status = if remaining == 1 {
                        format!("{base} 1 driver update still available.")
                    } else {
                        format!("{base} {remaining} driver updates still available.")
                    };
                    w.set_drivers_status(status.into());
                }
                Some(Err(e)) => {
                    if let Ok(msg) = &install_result {
                        w.set_drivers_status(msg.clone().into());
                    }
                    w.set_drivers_storage_note(
                        format!("Could not refresh available updates: {e}").into(),
                    );
                }
                None => {
                    if let Err(e) = &install_result {
                        w.set_drivers_storage_note(e.clone().into());
                    }
                }
            }
        });
    });
}

/// Wires the Drivers screen. Call once from `create_main_window`.
pub fn init_drivers(window: &MainWindow) {
    let devices: Arc<Mutex<Vec<DriverDevice>>> = Arc::new(Mutex::new(Vec::new()));
    let offers: Arc<Mutex<Vec<DriverUpdateOffer>>> = Arc::new(Mutex::new(Vec::new()));
    let selected: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));

    // ----- Local device scan -----
    {
        let weak = window.as_weak();
        let devices = devices.clone();
        let offers = offers.clone();
        let selected = selected.clone();
        window.on_refresh_drivers(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_drivers_refreshing() || w.get_drivers_searching() || w.get_drivers_installing() {
                return;
            }
            w.set_drivers_status("".into());
            w.set_drivers_storage_note("".into());
            w.set_drivers_refreshing(true);
            let started = Instant::now();

            let weak = weak.clone();
            let devices = devices.clone();
            let offers = offers.clone();
            let selected = selected.clone();
            std::thread::spawn(move || {
                let result = drivers::discover_driver_devices();
                wait_min_visible(started, Duration::from_millis(900));
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_drivers_refreshing(false);
                    match result {
                        Ok(list) => {
                            let problems = list
                                .iter()
                                .filter(|d| d.status.eq_ignore_ascii_case("Problem"))
                                .count();
                            let status = if problems > 0 {
                                format!(
                                    "Done — scanned {} devices. {problems} need attention.",
                                    list.len()
                                )
                            } else {
                                format!("Done — scanned {} devices.", list.len())
                            };
                            let rows = device_rows(&list);
                            w.set_drivers_total_devices(list.len() as i32);
                            w.set_drivers_problem_count(problems as i32);
                            *devices.lock().unwrap() = list;
                            w.set_drivers_status(status.into());
                            // Re-match any already-fetched offers against
                            // the fresh device list.
                            let offers_now = offers.lock().unwrap().clone();
                            if !offers_now.is_empty() {
                                let devices_now = devices.lock().unwrap().clone();
                                let selected_now = selected.lock().unwrap().clone();
                                let keep =
                                    w.get_drivers_selected_update().id.to_string();
                                refresh_offer_rows(
                                    &w,
                                    &offers_now,
                                    &devices_now,
                                    &selected_now,
                                    &keep,
                                );
                            }
                            w.set_drivers_devices(ModelRc::new(VecModel::from(rows)));
                        }
                        Err(e) => {
                            w.set_drivers_storage_note(e.into());
                        }
                    }
                });
            });
        });
    }

    // ----- Filter devices and available updates by the search box -----
    {
        let weak = window.as_weak();
        let devices = devices.clone();
        let offers = offers.clone();
        let selected = selected.clone();
        window.on_search_drivers(move || {
            let Some(w) = weak.upgrade() else { return };
            let query = w.get_drivers_search_query().to_lowercase();
            let device_list = devices.lock().unwrap().clone();
            let rows: Vec<DriverDeviceRow> = device_list
                .iter()
                .filter(|d| {
                    query.is_empty()
                        || d.name.to_lowercase().contains(&query)
                        || d.class_name.to_lowercase().contains(&query)
                        || d.manufacturer.to_lowercase().contains(&query)
                        || d.driver_package.to_lowercase().contains(&query)
                        || d.driver_version.to_lowercase().contains(&query)
                        || d.status.to_lowercase().contains(&query)
                })
                .map(to_device_row)
                .collect();
            w.set_drivers_devices(ModelRc::new(VecModel::from(rows)));

            let selected_now = selected.lock().unwrap().clone();
            let offer_rows: Vec<DriverUpdateRow> = offers
                .lock()
                .unwrap()
                .iter()
                .filter(|o| {
                    if query.is_empty() {
                        return true;
                    }
                    let matched = matched_device(o, &device_list);
                    o.title.to_lowercase().contains(&query)
                        || o.manufacturer.to_lowercase().contains(&query)
                        || o.model.to_lowercase().contains(&query)
                        || o.version.to_lowercase().contains(&query)
                        || matched.map_or(false, |d| {
                            d.name.to_lowercase().contains(&query)
                        })
                })
                .map(|o| to_update_row(o, &device_list, &selected_now))
                .collect();
            w.set_drivers_updates(ModelRc::new(VecModel::from(offer_rows)));
        });
    }

    // ----- Online check via Windows Update -----
    {
        let weak = window.as_weak();
        let offers = offers.clone();
        let devices = devices.clone();
        let selected = selected.clone();
        window.on_check_drivers_online(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_drivers_refreshing() || w.get_drivers_searching() || w.get_drivers_installing() {
                return;
            }
            w.set_drivers_status("".into());
            w.set_drivers_storage_note("".into());
            w.set_drivers_searched_online(false);
            w.set_drivers_searching(true);

            let weak = weak.clone();
            let offers = offers.clone();
            let devices = devices.clone();
            let selected = selected.clone();
            std::thread::spawn(move || {
                let result = drivers::search_driver_updates();
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_drivers_searching(false);
                    match result {
                        Ok(list) => {
                            let status = if list.len() == 1 {
                                "Done — Windows Update offers 1 driver update.".to_string()
                            } else {
                                format!(
                                    "Done — Windows Update offers {} driver updates.",
                                    list.len()
                                )
                            };
                            selected.lock().unwrap().clear();
                            let devices_now = devices.lock().unwrap().clone();
                            let selected_now = selected.lock().unwrap().clone();
                            *offers.lock().unwrap() = list.clone();
                            refresh_offer_rows(&w, &list, &devices_now, &selected_now, "");
                            w.set_drivers_searched_online(true);
                            w.set_drivers_status(status.into());
                        }
                        Err(e) => {
                            w.set_drivers_storage_note(e.into());
                        }
                    }
                });
            });
        });
    }

    // ----- Install one selected update (elevated) -----
    {
        let weak = window.as_weak();
        let offers = offers.clone();
        let devices = devices.clone();
        let selected = selected.clone();
        window.on_install_driver(move || {
            let Some(w) = weak.upgrade() else { return };
            let target_id = w.get_drivers_install_id().to_string();
            w.set_drivers_install_id("".into());
            if target_id.is_empty()
                || w.get_drivers_refreshing()
                || w.get_drivers_searching()
                || w.get_drivers_installing()
            {
                return;
            }
            let Some((id, revision)) = offers
                .lock()
                .unwrap()
                .iter()
                .find(|o| o.id == target_id)
                .map(|o| (o.id.clone(), o.revision))
            else {
                w.set_drivers_storage_note(
                    "That driver update is no longer available. Check online again.".into(),
                );
                return;
            };

            w.set_drivers_status("".into());
            w.set_drivers_storage_note("".into());
            w.set_drivers_installing(true);
            spawn_install(
                weak.clone(),
                offers.clone(),
                devices.clone(),
                selected.clone(),
                vec![(id, revision)],
            );
        });
    }

    // ----- Toggle one offer's checkbox -----
    {
        let weak = window.as_weak();
        let offers = offers.clone();
        let devices = devices.clone();
        let selected = selected.clone();
        window.on_toggle_driver_offer(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_drivers_toggle_id().to_string();
            w.set_drivers_toggle_id("".into());
            if id.is_empty() {
                return;
            }
            {
                let mut sel = selected.lock().unwrap();
                if sel.contains(&id) {
                    sel.remove(&id);
                } else {
                    sel.insert(id);
                }
            }
            let offers_now = offers.lock().unwrap().clone();
            let devices_now = devices.lock().unwrap().clone();
            let selected_now = selected.lock().unwrap().clone();
            let keep = w.get_drivers_selected_update().id.to_string();
            refresh_offer_rows(&w, &offers_now, &devices_now, &selected_now, &keep);
        });
    }

    // ----- Select one offer for the detail panel -----
    {
        let weak = window.as_weak();
        let offers = offers.clone();
        let devices = devices.clone();
        let selected = selected.clone();
        window.on_select_driver_offer(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_drivers_select_id().to_string();
            w.set_drivers_select_id("".into());
            let offers_now = offers.lock().unwrap().clone();
            let devices_now = devices.lock().unwrap().clone();
            let selected_now = selected.lock().unwrap().clone();
            refresh_offer_rows(&w, &offers_now, &devices_now, &selected_now, &id);
        });
    }

    // ----- Select-all / clear-all checkboxes -----
    {
        let weak = window.as_weak();
        let offers = offers.clone();
        let devices = devices.clone();
        let selected = selected.clone();
        window.on_select_all_driver_offers(move || {
            let Some(w) = weak.upgrade() else { return };
            let all = w.get_drivers_select_all_offers();
            let offers_now = offers.lock().unwrap().clone();
            {
                let mut sel = selected.lock().unwrap();
                if all {
                    for o in &offers_now {
                        sel.insert(o.id.clone());
                    }
                } else {
                    sel.clear();
                }
            }
            let devices_now = devices.lock().unwrap().clone();
            let selected_now = selected.lock().unwrap().clone();
            let keep = w.get_drivers_selected_update().id.to_string();
            refresh_offer_rows(&w, &offers_now, &devices_now, &selected_now, &keep);
        });
    }

    // ----- Install selected updates -----
    {
        let weak = window.as_weak();
        let offers = offers.clone();
        let devices = devices.clone();
        let selected = selected.clone();
        window.on_install_selected_drivers(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_drivers_refreshing() || w.get_drivers_searching() || w.get_drivers_installing() {
                return;
            }
            let selected_now = selected.lock().unwrap().clone();
            let targets: Vec<(String, i64)> = offers
                .lock()
                .unwrap()
                .iter()
                .filter(|o| selected_now.contains(&o.id))
                .map(|o| (o.id.clone(), o.revision))
                .collect();
            if targets.is_empty() {
                w.set_drivers_storage_note("Select at least one driver update first.".into());
                return;
            }
            w.set_drivers_status("".into());
            w.set_drivers_storage_note("".into());
            w.set_drivers_installing(true);
            spawn_install(
                weak.clone(),
                offers.clone(),
                devices.clone(),
                selected.clone(),
                targets,
            );
        });
    }

    // ----- Install all available updates -----
    {
        let weak = window.as_weak();
        let offers = offers.clone();
        let devices = devices.clone();
        let selected = selected.clone();
        window.on_install_all_drivers(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_drivers_refreshing() || w.get_drivers_searching() || w.get_drivers_installing() {
                return;
            }
            let targets: Vec<(String, i64)> = offers
                .lock()
                .unwrap()
                .iter()
                .map(|o| (o.id.clone(), o.revision))
                .collect();
            if targets.is_empty() {
                w.set_drivers_storage_note(
                    "No driver updates are available. Scan for drivers online first.".into(),
                );
                return;
            }
            w.set_drivers_status("".into());
            w.set_drivers_storage_note("".into());
            w.set_drivers_installing(true);
            spawn_install(
                weak.clone(),
                offers.clone(),
                devices.clone(),
                selected.clone(),
                targets,
            );
        });
    }
}
