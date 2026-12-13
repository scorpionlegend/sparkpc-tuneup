//! Crash-monitor data model. Pure data: no UI and no OS calls.

/// One recent crash / serious system error.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrashRecord {
    /// When it happened (Unix seconds, as reported by the OS log).
    pub when_unix: i64,
    /// Application or component name as reported by the OS.
    pub app: String,
    /// Classification: "App crash", "App hang", "System crash",
    /// "Error report", or a platform-specific label.
    pub kind: String,
    /// Short detail (first line(s) of the OS report, truncated).
    pub detail: String,
    /// Log source the record came from, e.g. "Application Error".
    pub source: String,
}
