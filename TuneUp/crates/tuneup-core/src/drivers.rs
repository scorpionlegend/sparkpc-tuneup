//! Driver data model. Pure data: no UI and no OS calls.

/// One connected device and the driver package it currently uses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriverDevice {
    /// Device instance id (Windows), sysfs path (Linux), or empty.
    pub id: String,
    /// Device description/name as reported by the OS.
    pub name: String,
    /// Device class, e.g. "Display", "Network", "Bluetooth".
    pub class_name: String,
    /// Manufacturer as reported by the OS; empty when not reported.
    pub manufacturer: String,
    /// "Started" / "Stopped" / "Problem" (Windows), "Bound" / "Unbound"
    /// (Linux), or empty when unknown.
    pub status: String,
    /// Driver package file, e.g. "oem48.inf"; empty when not reported.
    pub driver_package: String,
    /// Driver version (and date, when reported), e.g. "08/14/2024 1.52.831.832";
    /// empty when not reported.
    pub driver_version: String,
}

/// One driver update offered by Windows Update for this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriverUpdateOffer {
    /// Windows Update identity (GUID + revision) used to select the
    /// update again at install time.
    pub id: String,
    pub revision: i64,
    /// Full update title, e.g. "Intel - System - 4/12/2017 ... - 14.28.47.630".
    pub title: String,
    /// Driver manufacturer as reported by Windows Update.
    pub manufacturer: String,
    /// Driver model (target hardware) as reported by Windows Update.
    pub model: String,
    /// Driver class category as reported by Windows Update.
    pub class_name: String,
    /// Driver version when it can be determined; empty otherwise.
    pub version: String,
    /// Driver release date when it can be determined; empty otherwise.
    pub date: String,
}
