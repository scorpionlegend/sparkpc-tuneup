//! Network diagnostics data model. Pure data: no UI and no OS calls.

/// One network adapter with its IPv4 configuration as reported by the OS.
/// Empty strings / lists mean "not reported", never invented values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkAdapter {
    pub name: String,
    pub ipv4: String,
    pub gateway: String,
    pub dns_servers: Vec<String>,
    pub mac: String,
    pub status: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Warning,
    Failed,
    NotReported,
}

impl CheckStatus {
    pub const fn title(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Warning => "Warning",
            Self::Failed => "Failed",
            Self::NotReported => "Not reported",
        }
    }

    /// Badge kind: 0 neutral, 1 healthy, 2 warning, 3 critical.
    pub const fn kind(self) -> i32 {
        match self {
            Self::Ok => 1,
            Self::Warning => 2,
            Self::Failed => 3,
            Self::NotReported => 0,
        }
    }
}

/// One diagnostic check outcome.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkCheck {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub status: CheckStatus,
}

impl Default for CheckStatus {
    fn default() -> Self {
        Self::NotReported
    }
}

/// Full result of one diagnostics run.
#[derive(Debug, Clone, Default)]
pub struct NetworkReport {
    pub adapters: Vec<NetworkAdapter>,
    pub checks: Vec<NetworkCheck>,
}
