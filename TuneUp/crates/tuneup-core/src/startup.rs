//! Startup entry data model. Pure data: no UI, no OS calls.

/// Where a startup entry is registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StartupLocation {
    /// Per-user registry run key (Windows).
    RegistryRun,
    /// Per-machine registry run key (Windows).
    RegistryRunAllUsers,
    /// Startup folder shortcut (Windows).
    StartupFolder,
    /// Desktop autostart .desktop file (Linux).
    AutostartDesktop,
    /// Launch agent / login item (macOS).
    LaunchAgent,
    /// Unknown or other location.
    Other,
}

impl StartupLocation {
    pub const fn id(self) -> &'static str {
        match self {
            Self::RegistryRun => "registry-run",
            Self::RegistryRunAllUsers => "registry-run-all-users",
            Self::StartupFolder => "startup-folder",
            Self::AutostartDesktop => "autostart-desktop",
            Self::LaunchAgent => "launch-agent",
            Self::Other => "other",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::RegistryRun => "Registry (current user)",
            Self::RegistryRunAllUsers => "Registry (all users)",
            Self::StartupFolder => "Startup folder",
            Self::AutostartDesktop => "Autostart (.desktop)",
            Self::LaunchAgent => "Launch agent",
            Self::Other => "Other",
        }
    }
}

/// Impact of a startup entry on boot time. Estimated, not guaranteed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StartupImpact {
    None,
    Low,
    Medium,
    High,
}

impl StartupImpact {
    pub const fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }
}

/// One application configured to launch at startup.
#[derive(Debug, Clone)]
pub struct StartupEntry {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: String,
    pub location: StartupLocation,
    pub enabled: bool,
    pub impact: StartupImpact,
    /// True when this entry was created/modified by Tune Up and can be restored.
    pub managed_by_tuneup: bool,
    /// Previous enabled state before the last Tune Up change (for restore).
    pub previous_enabled: Option<bool>,
}

/// Result of enabling/disabling a startup entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupChange {
    pub entry_id: String,
    /// `true` when the change was applied successfully.
    pub success: bool,
    /// Error message when `success` is false.
    pub error: Option<String>,
}

impl StartupEntry {
    /// Estimated impact based on the executable name and known heavy hitters.
    pub fn estimate_impact(&self) -> StartupImpact {
        let heavy = [
            "chrome", "edge", "firefox", "opera", "brave", "spotify", "discord",
            "skype", "teams", "steam", "epic", "origin", "uplay", "cloud",
        ];
        let lower = self.name.to_lowercase();
        if heavy.iter().any(|h| lower.contains(h)) {
            return StartupImpact::Medium;
        }
        StartupImpact::Low
    }
}

impl Default for StartupEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            command: String::new(),
            args: String::new(),
            location: StartupLocation::Other,
            enabled: true,
            impact: StartupImpact::None,
            managed_by_tuneup: false,
            previous_enabled: None,
        }
    }
}
