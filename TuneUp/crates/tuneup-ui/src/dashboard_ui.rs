//! Dashboard wiring: the customizable widget canvas (widgets are freely
//! placed, persisted in the settings table and arranged from the Widget
//! gallery) and the Auto-clean widget, which can be turned on/off and
//! rescheduled right from the Dashboard. The software and driver update
//! widgets reuse the callbacks owned by their modules, so their actions
//! also run in place instead of navigating to the tool's page.

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_platform::schedule;
use tuneup_storage::Storage;

use crate::{DashboardWidgetEntry, DashboardWidgetInfo, MainWindow, SettingOption};

/// Day keys in the order the dashboard pills show them (Mon..Sun).
pub(crate) const DAY_KEYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

const WIDGETS_KEY: &str = "dashboard_widgets";
/// Widget size ids: 0 = square (one column), 1 = rectangle (full row),
/// 2 = portrait (one column, twice as tall).
const SIZE_SQUARE: i32 = 0;
const SIZE_RECTANGLE: i32 = 1;
const SIZE_PORTRAIT: i32 = 2;

pub(crate) struct WidgetSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub icon: &'static str,
    pub default_size: i32,
}

/// Everything that can be placed on the Dashboard. The Dashboard starts
/// empty; the user adds widgets from this catalog.
pub(crate) const WIDGET_CATALOG: &[WidgetSpec] = &[
    WidgetSpec { id: "quick-clean", title: "Quick clean", description: "Clean all safe junk in one click, or start a full scan.", icon: "junk-cleaner", default_size: SIZE_RECTANGLE },
    WidgetSpec { id: "health", title: "Health score", description: "Your latest scan score and what it was based on.", icon: "dashboard", default_size: SIZE_SQUARE },
    WidgetSpec { id: "auto-clean", title: "Auto-clean", description: "Turn automatic cleaning on and set its schedule.", icon: "maintenance", default_size: SIZE_RECTANGLE },
    WidgetSpec { id: "software", title: "Software Updater", description: "Check for and install program updates.", icon: "software", default_size: SIZE_RECTANGLE },
    WidgetSpec { id: "drivers", title: "Driver Updater", description: "Find and install signed driver updates.", icon: "drivers", default_size: SIZE_RECTANGLE },
    WidgetSpec { id: "junk", title: "Junk Cleaner", description: "Review and clean temporary files, caches and thumbnails.", icon: "junk-cleaner", default_size: SIZE_SQUARE },
    WidgetSpec { id: "privacy", title: "Privacy", description: "Review browser traces before clearing them.", icon: "privacy", default_size: SIZE_SQUARE },
    WidgetSpec { id: "startup", title: "Startup Manager", description: "Disable apps you don't need at sign-in.", icon: "startup-manager", default_size: SIZE_SQUARE },
    WidgetSpec { id: "registry", title: "Registry", description: "Repair broken registry references, with a backup first.", icon: "registry", default_size: SIZE_SQUARE },
    WidgetSpec { id: "stats", title: "Statistics", description: "Space regained, items removed and scans run.", icon: "maintenance", default_size: SIZE_SQUARE },
    WidgetSpec { id: "help", title: "Help center", description: "What the numbers mean and where your actions are logged.", icon: "settings", default_size: SIZE_SQUARE },
    WidgetSpec { id: "processor", title: "Processor", description: "Live CPU usage with the details reported by the OS.", icon: "performance", default_size: SIZE_SQUARE },
    WidgetSpec { id: "memory", title: "Memory", description: "Live RAM and swap usage.", icon: "dashboard", default_size: SIZE_SQUARE },
    WidgetSpec { id: "storage", title: "Storage", description: "Space used on each of your volumes.", icon: "disk-analyzer", default_size: SIZE_RECTANGLE },
    WidgetSpec { id: "battery", title: "Battery", description: "Charge level and battery details, where a battery exists.", icon: "battery-power", default_size: SIZE_SQUARE },
    WidgetSpec { id: "system", title: "System", description: "Operating system, device and hardware details.", icon: "network", default_size: SIZE_RECTANGLE },
];

/// One widget placed on the Dashboard canvas.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct PlacedWidget {
    pub id: String,
    pub size: i32,
    pub x: f32,
    pub y: f32,
}

fn read(storage: &Storage, key: &str, default: &str) -> String {
    storage
        .setting(key)
        .ok()
        .flatten()
        .unwrap_or_else(|| default.to_string())
}

fn open_storage() -> Option<Storage> {
    let dir = tuneup_platform::data_dir()?;
    Storage::open(&dir.join("tuneup.sqlite3")).ok()
}

// ----- Widget canvas (pure helpers, unit-tested) -----

fn known(id: &str) -> bool {
    WIDGET_CATALOG.iter().any(|w| w.id == id)
}

fn default_size(id: &str) -> i32 {
    WIDGET_CATALOG
        .iter()
        .find(|w| w.id == id)
        .map_or(SIZE_SQUARE, |w| w.default_size)
}

fn size_tag(size: i32) -> &'static str {
    match size {
        SIZE_RECTANGLE => "r",
        SIZE_PORTRAIT => "p",
        _ => "s",
    }
}

/// Parse the persisted widget list ("id:size:x:y,..."). Unknown ids and
/// duplicates are dropped; positions default to the top-left.
pub(crate) fn parse_widgets(value: &str) -> Vec<PlacedWidget> {
    let mut out: Vec<PlacedWidget> = Vec::new();
    for part in value.split(',') {
        let mut pieces = part.trim().split(':');
        let id = pieces.next().unwrap_or("").trim();
        if id.is_empty() || !known(id) || out.iter().any(|w| w.id == id) {
            continue;
        }
        let size = match pieces.next().map(str::trim) {
            Some("r") => SIZE_RECTANGLE,
            Some("p") => SIZE_PORTRAIT,
            Some("s") => SIZE_SQUARE,
            _ => default_size(id),
        };
        let x = pieces
            .next()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .unwrap_or(0.0)
            .max(0.0);
        let y = pieces
            .next()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .unwrap_or(0.0)
            .max(0.0);
        out.push(PlacedWidget { id: id.to_string(), size, x, y });
    }
    out
}

pub(crate) fn serialize_widgets(list: &[PlacedWidget]) -> String {
    list.iter()
        .map(|w| {
            format!(
                "{}:{}:{}:{}",
                w.id,
                size_tag(w.size),
                w.x.round() as i32,
                w.y.round() as i32
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Add a widget in the nearest empty space where it fits.
pub(crate) fn add_widget(list: &mut Vec<PlacedWidget>, id: &str, step: f32) -> bool {
    if !known(id) || list.iter().any(|w| w.id == id) {
        return false;
    }
    let size = default_size(id);
    let (x, y) = next_free_position(list, size, step);
    list.push(PlacedWidget {
        id: id.to_string(),
        size,
        x,
        y,
    });
    true
}

const GRID_COLUMNS: i32 = 3;
/// Horizontal gap between widget columns (matches the Slint spacing).
const GRID_GAP: f32 = 24.0;

fn widget_span(size: i32) -> i32 {
    if size == SIZE_RECTANGLE {
        GRID_COLUMNS
    } else {
        1
    }
}

/// Conservative rendered height per widget size, used for placement and the
/// canvas height.
fn widget_height(size: i32) -> f32 {
    match size {
        SIZE_PORTRAIT => 640.0,
        SIZE_RECTANGLE => 460.0,
        _ => 360.0,
    }
}

/// First free spot (top-left to bottom-right) where a widget of `size` fits
/// without overlapping the ones already placed. `step` is one column plus the
/// gap between columns, as measured by the UI.
pub(crate) fn next_free_position(list: &[PlacedWidget], size: i32, step: f32) -> (f32, f32) {
    if list.is_empty() {
        return (0.0, 0.0);
    }
    if step <= 0.0 {
        let y = list
            .iter()
            .map(|w| w.y + widget_height(w.size))
            .fold(0.0_f32, f32::max);
        return (0.0, y);
    }
    let span = widget_span(size);
    let height = widget_height(size);
    let mut y = 0.0_f32;
    while y < 20_000.0 {
        for col in 0..=(GRID_COLUMNS - span) {
            let x = col as f32 * step;
            let (x1, y1) = (x + span as f32 * step - GRID_GAP, y + height);
            let free = list.iter().all(|w| {
                let wx1 = w.x + widget_span(w.size) as f32 * step - GRID_GAP;
                let wy1 = w.y + widget_height(w.size);
                x1 <= w.x || x >= wx1 || y1 <= w.y || y >= wy1
            });
            if free {
                return (x, y);
            }
        }
        y += 20.0;
    }
    (0.0, y)
}

pub(crate) fn remove_widget(list: &mut Vec<PlacedWidget>, id: &str) -> bool {
    let before = list.len();
    list.retain(|w| w.id != id);
    list.len() != before
}

/// Move a widget by `delta` positions in the list, clamped; false when the
/// position does not change.
pub(crate) fn move_widget(list: &mut Vec<PlacedWidget>, id: &str, delta: i32) -> bool {
    let Some(from) = list.iter().position(|w| w.id == id) else {
        return false;
    };
    let to = (from as i32 + delta).clamp(0, list.len() as i32 - 1) as usize;
    if to == from {
        return false;
    }
    let item = list.remove(from);
    list.insert(to, item);
    true
}

pub(crate) fn set_widget_size(list: &mut [PlacedWidget], id: &str, size: i32) -> bool {
    let Some(entry) = list.iter_mut().find(|w| w.id == id) else {
        return false;
    };
    if entry.size == size {
        return false;
    }
    entry.size = size;
    true
}

/// Place a widget at a new position (from a drag).
pub(crate) fn drop_widget(list: &mut [PlacedWidget], id: &str, x: f32, y: f32) -> bool {
    let Some(entry) = list.iter_mut().find(|w| w.id == id) else {
        return false;
    };
    let (x, y) = (x.max(0.0), y.max(0.0));
    if entry.x == x && entry.y == y {
        return false;
    }
    entry.x = x;
    entry.y = y;
    true
}

/// Height of the widget canvas: room for the lowest widget plus a card.
pub(crate) fn canvas_height(list: &[PlacedWidget]) -> f32 {
    let bottom = list
        .iter()
        .map(|w| {
            w.y + match w.size {
                SIZE_PORTRAIT => 640.0,
                SIZE_RECTANGLE => 420.0,
                _ => 340.0,
            }
        })
        .fold(0.0_f32, f32::max);
    (bottom + 40.0).max(600.0)
}

fn load_widgets(storage: &Storage) -> Vec<PlacedWidget> {
    parse_widgets(&read(storage, WIDGETS_KEY, ""))
}

fn save_widgets(storage: &Storage, list: &[PlacedWidget]) -> Result<(), String> {
    storage
        .set_setting(WIDGETS_KEY, &serialize_widgets(list))
        .map_err(|e| format!("Could not save the widget layout: {e}"))
}

fn push_widgets(w: &MainWindow, list: &[PlacedWidget]) {
    let entries: Vec<DashboardWidgetEntry> = list
        .iter()
        .map(|widget| DashboardWidgetEntry {
            id: widget.id.as_str().into(),
            size: widget.size,
            span: if widget.size == SIZE_RECTANGLE { 3 } else { 1 },
            x: widget.x,
            y: widget.y,
        })
        .collect();
    w.set_dashboard_widgets(ModelRc::new(VecModel::from(entries)));
    w.set_dashboard_canvas_height(canvas_height(list));
    push_gallery(w, list);
}

fn push_gallery(w: &MainWindow, list: &[PlacedWidget]) {
    let query = w.get_dashboard_gallery_query().to_lowercase();
    let matches: Vec<&WidgetSpec> = WIDGET_CATALOG
        .iter()
        .filter(|spec| {
            query.is_empty()
                || spec.title.to_lowercase().contains(&query)
                || spec.description.to_lowercase().contains(&query)
        })
        .collect();
    let ids: Vec<&str> = matches.iter().map(|s| s.id).collect();
    let selected = gallery_selection(&ids, &w.get_dashboard_gallery_selected());
    w.set_dashboard_gallery_selected(selected.as_str().into());

    // Left pane: every widget, marked when it is already on the Dashboard.
    let items: Vec<SettingOption> = matches
        .iter()
        .map(|spec| {
            let present = list.iter().any(|w| w.id == spec.id);
            SettingOption {
                key: spec.id.into(),
                label: if present {
                    format!("{}  ✓", spec.title)
                } else {
                    spec.title.to_string()
                }
                .into(),
                active: spec.id == selected,
            }
        })
        .collect();
    w.set_dashboard_gallery_list(ModelRc::new(VecModel::from(items)));

    // Right pane: the selected widget's size choices.
    let tiles: Vec<DashboardWidgetInfo> = match WIDGET_CATALOG.iter().find(|s| s.id == selected) {
        Some(spec) => (0..3)
            .map(|size| {
                let present = list.iter().find(|w| w.id == spec.id);
                DashboardWidgetInfo {
                    id: spec.id.into(),
                    title: spec.title.into(),
                    description: spec.description.into(),
                    icon: spec.icon.into(),
                    added: present.is_some_and(|w| w.size == size),
                    present: present.is_some(),
                    size,
                    row: 0,
                    col: size,
                }
            })
            .collect(),
        None => Vec::new(),
    };
    w.set_dashboard_widget_gallery(ModelRc::new(VecModel::from(tiles)));
}

/// Which widget stays selected after the list is filtered: the current one
/// if it still matches, otherwise the first match.
pub(crate) fn gallery_selection(matches: &[&str], selected: &str) -> String {
    if matches.contains(&selected) {
        selected.to_string()
    } else {
        matches.first().map(|s| s.to_string()).unwrap_or_default()
    }
}

// ----- Auto-clean -----

/// Push the persisted Auto-clean state into the window. The dashboard
/// widget and the settings page read the same properties, so both stay
/// in sync.
pub(crate) fn refresh_auto_clean(w: &MainWindow, storage: &Storage) {
    w.set_settings_auto_clean_enabled(read(storage, "auto_clean_enabled", "0") == "1");
    w.set_settings_schedule_enabled(schedule::scheduled_enabled());
    w.set_auto_clean_frequency(
        if read(storage, "auto_clean_frequency", "WEEKLY") == "DAILY" {
            1
        } else {
            0
        },
    );
    let day = read(storage, "auto_clean_day", "SUN");
    w.set_auto_clean_day_index(DAY_KEYS.iter().position(|d| *d == day).unwrap_or(6) as i32);
}

/// Persist the Auto-clean preferences. Kept free of OS-scheduler calls so it
/// can be tested against a temporary database; the callbacks apply the
/// schedule after this succeeds.
pub(crate) fn save_auto_clean_settings(
    storage: &Storage,
    enable: bool,
    daily: bool,
    day: &str,
) -> Result<(), String> {
    storage
        .set_setting("auto_clean_enabled", if enable { "1" } else { "0" })
        .map_err(|e| format!("Could not save the setting: {e}"))?;
    storage
        .set_setting("auto_clean_frequency", if daily { "DAILY" } else { "WEEKLY" })
        .map_err(|e| format!("Could not save the setting: {e}"))?;
    storage
        .set_setting("auto_clean_day", day)
        .map_err(|e| format!("Could not save the setting: {e}"))
}

fn schedule_text(daily: bool, day: &str) -> String {
    if daily {
        format!("every day at {}", schedule::SCHEDULE_TIME)
    } else {
        format!("every {day} at {}", schedule::SCHEDULE_TIME)
    }
}

/// Register or remove the OS schedule to match the given preferences.
fn apply_schedule(enable: bool, daily: bool, day: &str) -> Result<(), String> {
    if enable {
        if daily {
            schedule::set_daily_schedule()
        } else {
            schedule::set_weekly_schedule(day)
        }
    } else {
        schedule::remove_schedule()
    }
    .map_err(|e| format!("Could not update the schedule: {e}"))
}

/// Wires the Dashboard. Call once from `create_main_window`.
pub fn init_dashboard(window: &MainWindow) {
    // Restore the saved widget arrangement (empty on first run).
    if let Some(storage) = open_storage() {
        push_widgets(window, &load_widgets(&storage));
    } else {
        push_widgets(window, &[]);
    }

    // ----- Add a widget (or switch its size) from the gallery -----
    {
        let weak = window.as_weak();
        window.on_dashboard_add_widget(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_dashboard_widget_action_id().to_string();
            let size = w.get_dashboard_widget_size();
            w.set_dashboard_widget_action_id("".into());
            if id.is_empty() {
                return;
            }
            let Some(storage) = open_storage() else { return };
            let mut list = load_widgets(&storage);
            let changed = if let Some(entry) = list.iter_mut().find(|w| w.id == id) {
                if entry.size == size {
                    false
                } else {
                    entry.size = size;
                    true
                }
            } else if add_widget(&mut list, &id, w.get_dashboard_widget_cell_step()) {
                if let Some(entry) = list.iter_mut().find(|w| w.id == id) {
                    entry.size = size;
                }
                true
            } else {
                false
            };
            if changed && save_widgets(&storage, &list).is_ok() {
                push_widgets(&w, &list);
            }
        });
    }

    // ----- Remove a widget from the gallery -----
    {
        let weak = window.as_weak();
        window.on_dashboard_remove_widget(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_dashboard_widget_action_id().to_string();
            w.set_dashboard_widget_action_id("".into());
            if id.is_empty() {
                return;
            }
            let Some(storage) = open_storage() else { return };
            let mut list = load_widgets(&storage);
            if remove_widget(&mut list, &id) && save_widgets(&storage, &list).is_ok() {
                push_widgets(&w, &list);
            }
        });
    }

    // ----- Move a widget up/down (gallery arrows) -----
    {
        let weak = window.as_weak();
        window.on_dashboard_move_widget(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_dashboard_widget_action_id().to_string();
            let delta = w.get_dashboard_widget_move_delta();
            w.set_dashboard_widget_action_id("".into());
            w.set_dashboard_widget_move_delta(0);
            if id.is_empty() || delta == 0 {
                return;
            }
            let Some(storage) = open_storage() else { return };
            let mut list = load_widgets(&storage);
            if move_widget(&mut list, &id, delta) && save_widgets(&storage, &list).is_ok() {
                push_widgets(&w, &list);
            }
        });
    }

    // ----- Filter the gallery -----
    {
        let weak = window.as_weak();
        window.on_dashboard_search_gallery(move || {
            let Some(w) = weak.upgrade() else { return };
            let Some(storage) = open_storage() else { return };
            let list = load_widgets(&storage);
            push_gallery(&w, &list);
        });
    }

    // ----- Change a widget's size (gallery) -----
    {
        let weak = window.as_weak();
        window.on_dashboard_set_widget_size(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_dashboard_widget_action_id().to_string();
            let size = w.get_dashboard_widget_size();
            w.set_dashboard_widget_action_id("".into());
            if id.is_empty() {
                return;
            }
            let Some(storage) = open_storage() else { return };
            let mut list = load_widgets(&storage);
            if set_widget_size(&mut list, &id, size) && save_widgets(&storage, &list).is_ok() {
                push_widgets(&w, &list);
            }
        });
    }

    // ----- Drop a dragged widget at its new position -----
    {
        let weak = window.as_weak();
        window.on_dashboard_drop_widget(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = w.get_dashboard_widget_action_id().to_string();
            let x = w.get_dashboard_widget_drop_x();
            let y = w.get_dashboard_widget_drop_y();
            w.set_dashboard_widget_action_id("".into());
            if id.is_empty() {
                return;
            }
            let Some(storage) = open_storage() else { return };
            let mut list = load_widgets(&storage);
            if drop_widget(&mut list, &id, x, y) && save_widgets(&storage, &list).is_ok() {
                push_widgets(&w, &list);
            }
        });
    }

    // ----- Reset the fly animation once it has landed -----
    {
        let weak = window.as_weak();
        window.on_dashboard_fly_widget(move || {
            let weak = weak.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(520));
                let _ = weak.upgrade_in_event_loop(|w| w.set_dashboard_flying(false));
            });
        });
    }

    // ----- Turn Auto-clean on / off -----
    {
        let weak = window.as_weak();
        window.on_auto_clean_toggle(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_auto_clean_busy() {
                return;
            }
            let enable = !w.get_settings_auto_clean_enabled();
            let daily = w.get_auto_clean_frequency() == 1;
            let day = DAY_KEYS[w.get_auto_clean_day_index().clamp(0, 6) as usize].to_string();
            w.set_auto_clean_busy(true);
            w.set_auto_clean_status("".into());
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result: Result<String, String> = (|| {
                    let storage = open_storage()
                        .ok_or_else(|| "No data directory available.".to_string())?;
                    save_auto_clean_settings(&storage, enable, daily, &day)?;
                    apply_schedule(enable, daily, &day)?;
                    Ok(if enable {
                        format!("Auto-clean is on: {}", schedule_text(daily, &day))
                    } else {
                        "Auto-clean is off and the schedule was removed.".to_string()
                    })
                })();
                let (detail, success) = match &result {
                    Ok(message) => (message.clone(), true),
                    Err(e) => (e.clone(), false),
                };
                crate::append_action_log(
                    "auto-clean",
                    if enable { "Enable Auto-clean" } else { "Disable Auto-clean" },
                    &detail,
                    success,
                );
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_auto_clean_busy(false);
                    match result {
                        Ok(message) => {
                            w.set_auto_clean_status(message.into());
                            crate::settings_ui::refresh_all(&w);
                        }
                        Err(e) => w.set_auto_clean_status(e.into()),
                    }
                });
            });
        });
    }

    // ----- Save the schedule (frequency + day) from the widget -----
    {
        let weak = window.as_weak();
        window.on_auto_clean_apply(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_auto_clean_busy() {
                return;
            }
            let daily = w.get_auto_clean_frequency() == 1;
            let day = DAY_KEYS[w.get_auto_clean_day_index().clamp(0, 6) as usize].to_string();
            w.set_auto_clean_busy(true);
            w.set_auto_clean_status("".into());
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result: Result<String, String> = (|| {
                    let storage = open_storage()
                        .ok_or_else(|| "No data directory available.".to_string())?;
                    let enabled = read(&storage, "auto_clean_enabled", "0") == "1";
                    save_auto_clean_settings(&storage, enabled, daily, &day)?;
                    if enabled {
                        apply_schedule(true, daily, &day)?;
                        Ok(format!("Schedule saved: {}", schedule_text(daily, &day)))
                    } else {
                        Ok("Schedule saved. Turn Auto-clean on to use it.".to_string())
                    }
                })();
                let (detail, success) = match &result {
                    Ok(message) => (message.clone(), true),
                    Err(e) => (e.clone(), false),
                };
                crate::append_action_log("auto-clean", "Auto-clean schedule", &detail, success);
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_auto_clean_busy(false);
                    match result {
                        Ok(message) => {
                            w.set_auto_clean_status(message.into());
                            crate::settings_ui::refresh_all(&w);
                        }
                        Err(e) => w.set_auto_clean_status(e.into()),
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[PlacedWidget]) -> Vec<&str> {
        list.iter().map(|w| w.id.as_str()).collect()
    }

    #[test]
    fn catalog_ids_are_unique() {
        let mut ids: Vec<&str> = WIDGET_CATALOG.iter().map(|w| w.id).collect();
        let count = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), count);
    }

    #[test]
    fn parse_keeps_known_ids_in_order_and_drops_the_rest() {
        let list = parse_widgets("software:r:10:20, bogus, quick-clean ,, software:s, registry");
        assert_eq!(ids(&list), ["software", "quick-clean", "registry"]);
        assert_eq!((list[0].size, list[0].x, list[0].y), (SIZE_RECTANGLE, 10.0, 20.0));
        assert_eq!(list[1].size, SIZE_RECTANGLE); // quick-clean defaults to rectangle
        assert_eq!(list[2].size, SIZE_SQUARE);     // registry defaults to square
        assert!(parse_widgets("").is_empty());
        // Negative positions are clamped.
        assert_eq!(parse_widgets("junk:s:-5:-8")[0].x, 0.0);
    }

    #[test]
    fn serialize_round_trips() {
        let list = parse_widgets("health:s:0:0,auto-clean:r:12:480,stats:p:6:900");
        assert_eq!(parse_widgets(&serialize_widgets(&list)), list);
        assert_eq!(list[2].size, SIZE_PORTRAIT);
        assert_eq!(serialize_widgets(&[]), "");
    }

    #[test]
    fn add_fills_the_nearest_free_space() {
        let step = 427.0;
        let mut list: Vec<PlacedWidget> = Vec::new();
        assert!(add_widget(&mut list, "junk", step));      // square at 0,0
        assert_eq!((list[0].x, list[0].y), (0.0, 0.0));
        assert!(add_widget(&mut list, "privacy", step));   // next to it
        assert_eq!((list[1].x, list[1].y), (step, 0.0));
        assert!(add_widget(&mut list, "registry", step));  // third column
        assert_eq!((list[2].x, list[2].y), (step * 2.0, 0.0));
        assert!(add_widget(&mut list, "software", step));  // rectangle: next row
        assert_eq!((list[3].x, list[3].y), (0.0, 360.0));
        assert!(!add_widget(&mut list, "junk", step));     // no duplicates
        assert!(!add_widget(&mut list, "bogus", step));    // not in the catalog
    }

    #[test]
    fn add_without_metrics_stacks_below() {
        let mut list: Vec<PlacedWidget> = Vec::new();
        assert!(add_widget(&mut list, "software", 0.0));
        let first_y = list[0].y;
        assert!(add_widget(&mut list, "drivers", 0.0));
        assert!(list[1].y > first_y);
    }

    #[test]
    fn remove_move_and_resize() {
        let mut list = parse_widgets("software,drivers,registry");
        assert!(move_widget(&mut list, "registry", -1));
        assert_eq!(ids(&list), ["software", "registry", "drivers"]);
        assert!(move_widget(&mut list, "registry", -5)); // clamped to the top
        assert_eq!(ids(&list), ["registry", "software", "drivers"]);
        assert!(!move_widget(&mut list, "drivers", 1));  // already last
        assert!(!move_widget(&mut list, "bogus", 1));

        assert!(set_widget_size(&mut list, "software", SIZE_PORTRAIT));
        assert!(!set_widget_size(&mut list, "software", SIZE_PORTRAIT));
        assert!(!set_widget_size(&mut list, "bogus", SIZE_SQUARE));

        assert!(remove_widget(&mut list, "registry"));
        assert!(!remove_widget(&mut list, "registry"));
        assert_eq!(ids(&list), ["software", "drivers"]);
    }

    #[test]
    fn drop_moves_a_widget_and_clamps_negative() {
        let mut list = parse_widgets("junk:s:0:0");
        assert!(drop_widget(&mut list, "junk", 350.0, 120.0));
        assert_eq!((list[0].x, list[0].y), (350.0, 120.0));
        assert!(!drop_widget(&mut list, "junk", 350.0, 120.0)); // unchanged
        assert!(drop_widget(&mut list, "junk", -20.0, -5.0));
        assert_eq!((list[0].x, list[0].y), (0.0, 0.0));
        assert!(!drop_widget(&mut list, "bogus", 1.0, 1.0));
    }

    #[test]
    fn canvas_height_follows_the_lowest_widget() {
        assert_eq!(canvas_height(&[]), 600.0);
        let list = parse_widgets("junk:s:0:0");
        let low = canvas_height(&list);
        let list = parse_widgets("junk:s:0:800");
        assert!(canvas_height(&list) > low);
    }

    #[test]
    fn gallery_selection_falls_back_to_first_match() {
        let ids = ["software", "drivers"];
        assert_eq!(gallery_selection(&ids, "drivers"), "drivers");
        assert_eq!(gallery_selection(&ids, "bogus"), "software");
        assert_eq!(gallery_selection(&[], "drivers"), "");
    }

    #[test]
    fn day_keys_are_unique_and_cover_the_week() {
        let mut sorted = DAY_KEYS;
        sorted.sort();
        assert_eq!(sorted, ["FRI", "MON", "SAT", "SUN", "THU", "TUE", "WED"]);
    }

    fn temp_storage(name: &str) -> (Storage, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "sparkpc-dashboard-test-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.sqlite3")).unwrap();
        (storage, dir)
    }

    #[test]
    fn widget_layout_persists() {
        let (storage, dir) = temp_storage("widgets");
        assert!(load_widgets(&storage).is_empty());
        let mut list = load_widgets(&storage);
        add_widget(&mut list, "quick-clean", 0.0);
        add_widget(&mut list, "junk", 0.0);
        set_widget_size(&mut list, "junk", SIZE_RECTANGLE);
        drop_widget(&mut list, "junk", 340.0, 96.0);
        save_widgets(&storage, &list).unwrap();
        let restored = load_widgets(&storage);
        assert_eq!(ids(&restored), ["quick-clean", "junk"]);
        assert_eq!(restored[1].size, SIZE_RECTANGLE);
        assert_eq!((restored[1].x, restored[1].y), (340.0, 96.0));
        drop(storage);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn auto_clean_settings_round_trip() {
        let (storage, dir) = temp_storage("round-trip");
        // Defaults before anything is saved.
        assert_eq!(read(&storage, "auto_clean_enabled", "0"), "0");
        assert_eq!(read(&storage, "auto_clean_frequency", "WEEKLY"), "WEEKLY");
        assert_eq!(read(&storage, "auto_clean_day", "SUN"), "SUN");

        save_auto_clean_settings(&storage, true, true, "WED").unwrap();
        assert_eq!(read(&storage, "auto_clean_enabled", "0"), "1");
        assert_eq!(read(&storage, "auto_clean_frequency", "WEEKLY"), "DAILY");
        assert_eq!(read(&storage, "auto_clean_day", "SUN"), "WED");

        save_auto_clean_settings(&storage, false, false, "MON").unwrap();
        assert_eq!(read(&storage, "auto_clean_enabled", "1"), "0");
        assert_eq!(read(&storage, "auto_clean_frequency", "DAILY"), "WEEKLY");
        assert_eq!(read(&storage, "auto_clean_day", "WED"), "MON");
        drop(storage);
        std::fs::remove_dir_all(dir).ok();
    }
}
