//! Scan data model and the health score. Pure logic: no I/O, no UI.
//!
//! Score rules (also shown to the user):
//! * Start at 100. Every finding carries a fixed number of penalty points.
//! * A single category can remove at most [`CATEGORY_PENALTY_CAP`] points.
//! * Categories that were skipped, failed or cancelled are not scored at all.
//! * If no category completed, there is no score.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScanCategory {
    Memory,
    Storage,
    TempFiles,
    Battery,
    Uptime,
}

impl ScanCategory {
    pub const ALL: [ScanCategory; 5] =
        [Self::Memory, Self::Storage, Self::TempFiles, Self::Battery, Self::Uptime];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            Self::Storage => "storage",
            Self::TempFiles => "temp-files",
            Self::Battery => "battery",
            Self::Uptime => "uptime",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Memory => "Memory",
            Self::Storage => "Storage space",
            Self::TempFiles => "Temporary files",
            Self::Battery => "Battery health",
            Self::Uptime => "Uptime",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Critical,
}

impl Severity {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }
}

/// One measured observation. `penalty` is the exact number of points it removes from the score.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub id: String,
    pub category: ScanCategory,
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    pub penalty: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CategoryStatus {
    Completed,
    Skipped(String),
    Failed(String),
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct CategoryResult {
    pub category: ScanCategory,
    pub status: CategoryStatus,
    pub findings: Vec<Finding>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone)]
pub struct ScanReport {
    pub started_at_unix: i64,
    pub duration_ms: u64,
    pub cancelled: bool,
    pub results: Vec<CategoryResult>,
}

pub const CATEGORY_PENALTY_CAP: u32 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deduction {
    pub category: ScanCategory,
    pub finding_id: String,
    pub title: String,
    pub points: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HealthScore {
    /// `None` when there is nothing measurable to score.
    pub value: Option<u8>,
    pub deductions: Vec<Deduction>,
    /// Categories whose penalties exceeded the cap.
    pub capped: Vec<ScanCategory>,
    pub scored: Vec<ScanCategory>,
    pub unscored: Vec<ScanCategory>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreBand {
    Good,
    NeedsAttention,
    Poor,
}

impl HealthScore {
    pub fn band(&self) -> Option<ScoreBand> {
        self.value.map(|v| match v {
            85..=100 => ScoreBand::Good,
            60..=84 => ScoreBand::NeedsAttention,
            _ => ScoreBand::Poor,
        })
    }

    pub fn total_deducted(&self) -> u32 {
        100 - self.value.map_or(100, u32::from)
    }
}

pub fn health_score(results: &[CategoryResult]) -> HealthScore {
    let mut deductions = Vec::new();
    let mut capped = Vec::new();
    let mut scored = Vec::new();
    let mut unscored = Vec::new();
    let mut total = 0u32;

    for r in results {
        if r.status != CategoryStatus::Completed {
            unscored.push(r.category);
            continue;
        }
        scored.push(r.category);
        let sum: u32 = r.findings.iter().map(|f| u32::from(f.penalty)).sum();
        if sum > CATEGORY_PENALTY_CAP {
            capped.push(r.category);
        }
        total += sum.min(CATEGORY_PENALTY_CAP);
        deductions.extend(r.findings.iter().filter(|f| f.penalty > 0).map(|f| Deduction {
            category: r.category,
            finding_id: f.id.clone(),
            title: f.title.clone(),
            points: f.penalty,
        }));
    }

    let value = (!scored.is_empty()).then(|| 100u32.saturating_sub(total) as u8);
    HealthScore { value, deductions, capped, scored, unscored }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(cat: ScanCategory, penalty: u8) -> Finding {
        Finding {
            id: format!("{}-{penalty}", cat.id()),
            category: cat,
            severity: if penalty > 0 { Severity::Warning } else { Severity::Info },
            title: "t".into(),
            detail: "d".into(),
            penalty,
        }
    }

    fn done(cat: ScanCategory, penalties: &[u8]) -> CategoryResult {
        CategoryResult {
            category: cat,
            status: CategoryStatus::Completed,
            findings: penalties.iter().map(|p| finding(cat, *p)).collect(),
            duration_ms: 0,
        }
    }

    #[test]
    fn clean_scan_is_100() {
        let s = health_score(&[done(ScanCategory::Memory, &[0]), done(ScanCategory::Storage, &[])]);
        assert_eq!(s.value, Some(100));
        assert!(s.deductions.is_empty());
        assert_eq!(s.band(), Some(ScoreBand::Good));
    }

    #[test]
    fn deductions_sum_exactly() {
        let s = health_score(&[done(ScanCategory::Memory, &[8]), done(ScanCategory::Storage, &[5, 3])]);
        assert_eq!(s.value, Some(84));
        assert_eq!(s.deductions.len(), 3);
        assert_eq!(s.total_deducted(), 16);
    }

    #[test]
    fn category_penalty_is_capped() {
        let s = health_score(&[done(ScanCategory::Storage, &[20, 20])]);
        assert_eq!(s.value, Some(70));
        assert_eq!(s.capped, vec![ScanCategory::Storage]);
    }

    #[test]
    fn unfinished_categories_are_not_scored() {
        let skipped = CategoryResult {
            category: ScanCategory::Battery,
            status: CategoryStatus::Skipped("none".into()),
            findings: vec![],
            duration_ms: 0,
        };
        let s = health_score(&[done(ScanCategory::Memory, &[]), skipped]);
        assert_eq!(s.value, Some(100));
        assert_eq!(s.unscored, vec![ScanCategory::Battery]);
    }

    #[test]
    fn no_completed_category_means_no_score() {
        let failed = CategoryResult {
            category: ScanCategory::Memory,
            status: CategoryStatus::Failed("x".into()),
            findings: vec![],
            duration_ms: 0,
        };
        assert_eq!(health_score(&[failed]).value, None);
        assert_eq!(health_score(&[]).value, None);
    }
}
