//! Central scan runner. Checks are independent, read-only, and run one after another
//! so progress and cancellation are simple and predictable.

mod checks;
mod disk_analysis;
mod duplicates;
mod walk;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use tuneup_core::{
    CategoryResult, CategoryStatus, Finding, ScanCategory, ScanReport, SystemSnapshot,
};

pub use checks::{BatteryCheck, MemoryCheck, StorageCheck, TempFilesCheck, UptimeCheck};
pub use disk_analysis::analyze_directory;
pub use duplicates::find_duplicates;
pub use walk::{measure_dir, DirMeasure, WalkLimits};

#[derive(Debug)]
pub enum CheckOutcome {
    Done(Vec<Finding>),
    /// The check does not apply here (e.g. no battery). Not scored.
    Skipped(String),
    Failed(String),
}

pub trait Check: Send {
    fn category(&self) -> ScanCategory;
    fn run(&self, snapshot: &SystemSnapshot, cancel: &AtomicBool) -> CheckOutcome;
}

/// Reported before each check starts and once at the end.
#[derive(Debug, Clone)]
pub struct Progress {
    /// Checks finished so far.
    pub completed: usize,
    pub total: usize,
    /// The check about to run; `None` when finished.
    pub current: Option<ScanCategory>,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            1.0
        } else {
            self.completed as f32 / self.total as f32
        }
    }
}

pub fn default_checks() -> Vec<Box<dyn Check>> {
    vec![
        Box::new(MemoryCheck),
        Box::new(StorageCheck),
        Box::new(TempFilesCheck::new()),
        Box::new(BatteryCheck),
        Box::new(UptimeCheck),
    ]
}

/// Runs the standard scan. Blocking; call from a worker thread.
pub fn run_scan(cancel: Arc<AtomicBool>, on_progress: impl FnMut(Progress)) -> ScanReport {
    let snapshot = tuneup_platform::snapshot();
    run_checks(&default_checks(), &snapshot, &cancel, on_progress)
}

pub fn run_checks(
    checks: &[Box<dyn Check>],
    snapshot: &SystemSnapshot,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(Progress),
) -> ScanReport {
    let started_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let started = Instant::now();
    let total = checks.len();
    let mut results = Vec::with_capacity(total);
    let mut cancelled = false;

    for (i, check) in checks.iter().enumerate() {
        let category = check.category();
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            results.push(CategoryResult {
                category,
                status: CategoryStatus::Cancelled,
                findings: vec![],
                duration_ms: 0,
            });
            continue;
        }
        on_progress(Progress { completed: i, total, current: Some(category) });
        let t = Instant::now();
        let outcome = check.run(snapshot, cancel);
        let duration_ms = t.elapsed().as_millis() as u64;
        let (status, findings) = match outcome {
            // A check interrupted mid-way produced incomplete data; never score it.
            _ if cancel.load(Ordering::Relaxed) => {
                cancelled = true;
                (CategoryStatus::Cancelled, vec![])
            }
            CheckOutcome::Done(f) => (CategoryStatus::Completed, f),
            CheckOutcome::Skipped(why) => (CategoryStatus::Skipped(why), vec![]),
            CheckOutcome::Failed(err) => (CategoryStatus::Failed(err), vec![]),
        };
        results.push(CategoryResult { category, status, findings, duration_ms });
    }
    on_progress(Progress { completed: total, total, current: None });

    ScanReport {
        started_at_unix,
        duration_ms: started.elapsed().as_millis() as u64,
        cancelled,
        results,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(ScanCategory, fn() -> CheckOutcome);
    impl Check for Fixed {
        fn category(&self) -> ScanCategory {
            self.0
        }
        fn run(&self, _: &SystemSnapshot, _: &AtomicBool) -> CheckOutcome {
            (self.1)()
        }
    }

    fn empty_snapshot() -> SystemSnapshot {
        SystemSnapshot {
            os: Default::default(),
            cpu: Default::default(),
            memory: Default::default(),
            disks: vec![],
            battery: tuneup_core::BatteryStatus::NoBattery,
        }
    }

    #[test]
    fn runs_all_checks_and_reports_progress() {
        let checks: Vec<Box<dyn Check>> = vec![
            Box::new(Fixed(ScanCategory::Memory, || CheckOutcome::Done(vec![]))),
            Box::new(Fixed(ScanCategory::Battery, || CheckOutcome::Skipped("n/a".into()))),
            Box::new(Fixed(ScanCategory::Uptime, || CheckOutcome::Failed("boom".into()))),
        ];
        let mut seen = Vec::new();
        let report = run_checks(&checks, &empty_snapshot(), &AtomicBool::new(false), |p| seen.push(p.completed));
        assert_eq!(seen, vec![0, 1, 2, 3]);
        assert!(!report.cancelled);
        assert_eq!(report.results[0].status, CategoryStatus::Completed);
        assert!(matches!(report.results[1].status, CategoryStatus::Skipped(_)));
        assert!(matches!(report.results[2].status, CategoryStatus::Failed(_)));
    }

    #[test]
    fn cancellation_marks_remaining_and_report() {
        let checks: Vec<Box<dyn Check>> = vec![
            Box::new(Fixed(ScanCategory::Memory, || CheckOutcome::Done(vec![]))),
            Box::new(Fixed(ScanCategory::Uptime, || CheckOutcome::Done(vec![]))),
        ];
        let cancel = AtomicBool::new(true);
        let report = run_checks(&checks, &empty_snapshot(), &cancel, |_| {});
        assert!(report.cancelled);
        assert!(report.results.iter().all(|r| r.status == CategoryStatus::Cancelled));
    }
}
