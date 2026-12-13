use tuneup_core::BatteryStatus;

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub fn detect() -> BatteryStatus {
    use starship_battery::units::electric_potential::volt;
    use starship_battery::units::energy::watt_hour;
    use starship_battery::units::power::watt;
    use starship_battery::units::ratio::percent;
    use starship_battery::units::thermodynamic_temperature::degree_celsius;
    use starship_battery::units::time::second;
    use starship_battery::{Manager, State, Technology};
    use tuneup_core::{BatteryInfo, ChargeState};

    fn positive(v: f64) -> Option<f64> {
        if v.is_finite() && v > 0.0 {
            Some(v)
        } else {
            None
        }
    }

    let Ok(manager) = Manager::new() else {
        return BatteryStatus::Unsupported;
    };
    let Ok(iter) = manager.batteries() else {
        return BatteryStatus::Unsupported;
    };
    let list: Vec<BatteryInfo> = iter
        .filter_map(Result::ok)
        .map(|b| BatteryInfo {
            charge_percent: b.state_of_charge().get::<percent>().clamp(0.0, 100.0),
            state: match b.state() {
                State::Charging => ChargeState::Charging,
                State::Discharging => ChargeState::Discharging,
                State::Full => ChargeState::Full,
                State::Empty => ChargeState::Discharging,
                _ => ChargeState::Unknown,
            },
            health_percent: Some(b.state_of_health().get::<percent>())
                .filter(|h| h.is_finite() && *h > 0.0)
                .map(|h| h.min(100.0)),
            cycle_count: b.cycle_count(),
            time_to_empty_secs: b.time_to_empty().map(|t| t.get::<second>() as u64),
            time_to_full_secs: b.time_to_full().map(|t| t.get::<second>() as u64),
            energy_now_wh: positive(b.energy().get::<watt_hour>() as f64),
            energy_full_wh: positive(b.energy_full().get::<watt_hour>() as f64),
            energy_design_wh: positive(b.energy_full_design().get::<watt_hour>() as f64),
            power_watts: positive(b.energy_rate().get::<watt>() as f64),
            voltage_volts: positive(b.voltage().get::<volt>() as f64),
            temperature_c: b
                .temperature()
                .map(|t| t.get::<degree_celsius>())
                .filter(|v| v.is_finite()),
            technology: match b.technology() {
                Technology::LithiumIon => "Lithium-ion".to_string(),
                Technology::LithiumPolymer => "Lithium-polymer".to_string(),
                Technology::LeadAcid => "Lead-acid".to_string(),
                Technology::NickelMetalHydride => "Nickel-metal-hydride".to_string(),
                Technology::NickelCadmium => "Nickel-cadmium".to_string(),
                Technology::NickelZinc => "Nickel-zinc".to_string(),
                Technology::LithiumIronPhosphate => "Lithium iron phosphate".to_string(),
                Technology::RechargeableAlkalineManganese => {
                    "Rechargeable alkaline-manganese".to_string()
                }
                _ => String::new(),
            },
            vendor: b.vendor().unwrap_or_default().to_string(),
            model: b.model().unwrap_or_default().to_string(),
        })
        .collect();
    if list.is_empty() {
        BatteryStatus::NoBattery
    } else {
        BatteryStatus::Present(list)
    }
}

// Android/iOS need platform APIs (JNI / UIDevice) that arrive with the mobile entry code.
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn detect() -> BatteryStatus {
    BatteryStatus::Unsupported
}
