//! Live performance monitoring. Collects CPU, memory, disk activity, processes,
//! battery, GPU and temperature readings using sysinfo. Nothing is ever modified.

pub mod collector;
pub mod model;

pub use collector::Collector;
pub use model::{
    BatteryReading, GpuInfo, HistorySample, PerformanceSnapshot, ProcessInfo,
    TemperatureReading,
};
