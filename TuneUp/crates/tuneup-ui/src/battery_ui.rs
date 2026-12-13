//! Battery & Power wiring: reads battery details via the platform
//! layer (starship-battery) on demand.

use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_core::{BatteryInfo, BatteryStatus, ChargeState};
use tuneup_platform::format_duration;

use crate::{BatteryRow, MainWindow};

const NOT_REPORTED: &str = "Not reported";

fn state_text(state: ChargeState) -> &'static str {
    match state {
        ChargeState::Charging => "Charging",
        ChargeState::Discharging => "On battery",
        ChargeState::Full => "Fully charged",
        ChargeState::Idle => "Idle",
        ChargeState::Unknown => "Unknown",
    }
}

fn fmt_opt<T: std::fmt::Display>(value: Option<T>, suffix: &str) -> String {
    value.map_or_else(|| NOT_REPORTED.to_string(), |v| format!("{v}{suffix}"))
}

fn to_row(index: usize, b: &BatteryInfo) -> BatteryRow {
    // Health: prefer the OS-reported state of health; fall back to
    // full/design energy ratio when both are reported.
    let computed_health = match (b.energy_full_wh, b.energy_design_wh) {
        (Some(full), Some(design)) if design > 0.0 => {
            Some((full / design * 100.0).clamp(0.0, 100.0) as f32)
        }
        _ => None,
    };
    let health = b.health_percent.or(computed_health);
    // iPhone-style derived status from maximum capacity. Thresholds are
    // documented on screen; the OS itself does not report this label.
    let (health_status, health_kind) = match health {
        Some(h) if h >= 80.0 => ("Normal", 1),
        Some(h) if h >= 60.0 => ("Reduced", 2),
        Some(_) => ("Service recommended", 3),
        None => ("Not reported", 0),
    };

    let title = match (b.vendor.is_empty(), b.model.is_empty()) {
        (false, false) => format!("{} {}", b.vendor, b.model),
        (false, true) => b.vendor.clone(),
        (true, false) => b.model.clone(),
        (true, true) => format!("Battery {}", index + 1),
    };

    let (time_label, time_value) = if let Some(secs) = b.time_to_empty_secs {
        ("Time remaining", format_duration(secs))
    } else if let Some(secs) = b.time_to_full_secs {
        ("Time to full", format_duration(secs))
    } else {
        ("Time estimate", NOT_REPORTED.to_string())
    };

    BatteryRow {
        id: format!("battery-{index}").into(),
        title: title.into(),
        state: state_text(b.state).into(),
        charge: b.charge_percent,
        charge_text: format!("{:.0}%", b.charge_percent).into(),
        health_text: health.map_or_else(
            || NOT_REPORTED.to_string(),
            |h| format!("{h:.0}% of design capacity"),
        )
        .into(),
        health_percent: health.unwrap_or(-1.0),
        health_status: health_status.into(),
        health_kind,
        maximum_capacity: health
            .map_or_else(|| NOT_REPORTED.to_string(), |h| format!("{h:.0}%"))
            .into(),
        cycles: b.cycle_count.map_or_else(|| NOT_REPORTED.to_string(), |c| c.to_string()).into(),
        technology: if b.technology.is_empty() {
            NOT_REPORTED.to_string()
        } else {
            b.technology.clone()
        }
        .into(),
        temperature: b
            .temperature_c
            .map_or_else(|| NOT_REPORTED.to_string(), |t| format!("{t:.1} °C"))
            .into(),
        voltage: fmt_opt(b.voltage_volts.map(|v| format!("{v:.2}")), " V").into(),
        power: fmt_opt(b.power_watts.map(|w| format!("{w:.1}")), " W").into(),
        energy_now: fmt_opt(b.energy_now_wh.map(|e| format!("{e:.1}")), " Wh").into(),
        energy_full: fmt_opt(b.energy_full_wh.map(|e| format!("{e:.1}")), " Wh").into(),
        energy_design: fmt_opt(b.energy_design_wh.map(|e| format!("{e:.1}")), " Wh").into(),
        time_label: time_label.into(),
        time_value: time_value.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(health: Option<f32>) -> BatteryInfo {
        BatteryInfo {
            health_percent: health,
            ..Default::default()
        }
    }

    #[test]
    fn health_status_thresholds() {
        let row = to_row(0, &info(Some(95.0)));
        assert_eq!(row.health_status.as_str(), "Normal");
        assert_eq!(row.health_kind, 1);
        assert_eq!(row.maximum_capacity.as_str(), "95%");

        let row = to_row(0, &info(Some(75.0)));
        assert_eq!(row.health_status.as_str(), "Reduced");
        assert_eq!(row.health_kind, 2);

        let row = to_row(0, &info(Some(40.0)));
        assert_eq!(row.health_status.as_str(), "Service recommended");
        assert_eq!(row.health_kind, 3);

        let row = to_row(0, &info(None));
        assert_eq!(row.health_status.as_str(), "Not reported");
        assert_eq!(row.maximum_capacity.as_str(), "Not reported");
    }

    #[test]
    fn maximum_capacity_falls_back_to_energy_ratio() {
        let b = BatteryInfo {
            energy_full_wh: Some(80.0),
            energy_design_wh: Some(100.0),
            ..Default::default()
        };
        let row = to_row(0, &b);
        assert_eq!(row.maximum_capacity.as_str(), "80%");
        assert_eq!(row.health_status.as_str(), "Normal");
    }
}

fn wait_min_visible(started: Instant, min: Duration) {
    let elapsed = started.elapsed();
    if elapsed < min {
        std::thread::sleep(min - elapsed);
    }
}

/// Wires the Battery & Power screen. Call once from `create_main_window`.
pub fn init_battery(window: &MainWindow) {
    let weak = window.as_weak();
    window.on_refresh_battery(move || {
        let Some(w) = weak.upgrade() else { return };
        if w.get_battery_loading() {
            return;
        }
        w.set_battery_status("".into());
        w.set_battery_storage_note("".into());
        w.set_battery_loading(true);
        let started = Instant::now();

        let weak = weak.clone();
        std::thread::spawn(move || {
            let result = tuneup_platform::battery::detect();
            wait_min_visible(started, Duration::from_millis(900));
            let _ = weak.upgrade_in_event_loop(move |w| {
                w.set_battery_loading(false);
                match result {
                    BatteryStatus::Present(list) => {
                        let status = if list.len() == 1 {
                            "Done — battery information loaded.".to_string()
                        } else {
                            format!("Done — {} batteries detected.", list.len())
                        };
                        let rows: Vec<BatteryRow> =
                            list.iter().enumerate().map(|(i, b)| to_row(i, b)).collect();
                        w.set_battery_entries(ModelRc::new(VecModel::from(rows)));
                        w.set_battery_status(status.into());
                    }
                    BatteryStatus::NoBattery => {
                        w.set_battery_entries(ModelRc::new(VecModel::from(Vec::<BatteryRow>::new())));
                        w.set_battery_storage_note(
                            "No battery detected on this device. On a desktop PC or VM this is expected — battery details only apply to laptops and tablets."
                                .into(),
                        );
                    }
                    BatteryStatus::Unsupported => {
                        w.set_battery_entries(ModelRc::new(VecModel::from(Vec::<BatteryRow>::new())));
                        w.set_battery_storage_note(
                            "Battery detection is not supported on this platform.".into(),
                        );
                    }
                }
            });
        });
    });
}
