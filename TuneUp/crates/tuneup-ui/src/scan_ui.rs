//! Scan Center wiring: maps scan results to display data and runs scans off the UI thread.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_core::{
    health_score, CategoryResult, CategoryStatus, HealthScore, ScanReport, ScoreBand, Severity,
};
use tuneup_storage::{ScanSummary, Storage};

use crate::{CategoryRow, FindingRow, HealthSummary, HistoryRow, MainWindow, Metric, ScanData};

pub type SharedStorage = Arc<Mutex<Option<Storage>>>;

const HISTORY_LIMIT: u32 = 8;

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// "just now", "5 min ago", "3 h ago", "2 days ago".
pub fn time_ago(now: i64, then: i64) -> String {
    let secs = (now - then).max(0) as u64;
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

fn band_code(b: Option<ScoreBand>) -> i32 {
    match b {
        Some(ScoreBand::Good) | None => 0,
        Some(ScoreBand::NeedsAttention) => 1,
        Some(ScoreBand::Poor) => 2,
    }
}

fn severity_code(s: Severity) -> i32 {
    match s {
        Severity::Info => 0,
        Severity::Warning => 1,
        Severity::Critical => 2,
    }
}

fn category_row(r: &CategoryResult) -> CategoryRow {
    let (status_kind, status_text) = match &r.status {
        CategoryStatus::Completed => (0, "Completed".to_string()),
        CategoryStatus::Skipped(why) => (1, format!("Skipped: {why}")),
        CategoryStatus::Failed(e) => (2, format!("Failed: {e}")),
        CategoryStatus::Cancelled => (3, "Cancelled".to_string()),
    };
    let findings: Vec<FindingRow> = r
        .findings
        .iter()
        .map(|f| FindingRow {
            title: f.title.clone().into(),
            detail: f.detail.clone().into(),
            severity: severity_code(f.severity),
            points: f.penalty as i32,
        })
        .collect();
    CategoryRow {
        title: r.category.title().to_uppercase().into(),
        status_kind,
        status_text: status_text.into(),
        findings: ModelRc::new(VecModel::from(findings)),
    }
}

fn history_rows(history: &[ScanSummary], now: i64) -> Vec<HistoryRow> {
    history
        .iter()
        .map(|h| HistoryRow {
            when: time_ago(now, h.started_at_unix).into(),
            score: h.score.map_or(-1, i32::from),
            detail: format!(
                "{} findings, {} points deducted, {:.1}s",
                h.finding_count,
                h.total_penalty,
                h.duration_ms as f64 / 1000.0
            )
            .into(),
        })
        .collect()
}

/// Pure mapping from scan output to display data.
pub fn scan_data(
    latest: Option<&(ScanReport, HealthScore)>,
    history: &[ScanSummary],
    storage_note: &str,
    now: i64,
) -> ScanData {
    let hist = ModelRc::new(VecModel::from(history_rows(history, now)));
    let Some((report, score)) = latest else {
        return ScanData {
            has_result: false,
            score: -1,
            band: 0,
            summary: "".into(),
            when: "".into(),
            categories: ModelRc::default(),
            deductions: ModelRc::default(),
            history: hist,
            storage_note: storage_note.into(),
        };
    };
    let summary = if report.cancelled {
        "Scan cancelled. Partial results are shown and not scored or saved.".to_string()
    } else if score.value.is_none() {
        "No category could be measured on this device, so there is no score.".to_string()
    } else {
        format!(
            "{} of {} categories scored, {} points deducted in total.",
            score.scored.len(),
            score.scored.len() + score.unscored.len(),
            score.total_deducted()
        )
    };
    let deductions: Vec<Metric> = score
        .deductions
        .iter()
        .map(|d| Metric { label: format!("−{} pts", d.points).into(), value: d.title.clone().into() })
        .collect();
    ScanData {
        has_result: true,
        score: if report.cancelled { -1 } else { score.value.map_or(-1, i32::from) },
        band: band_code(if report.cancelled { None } else { score.band() }),
        summary: summary.into(),
        when: format!(
            "Scanned {} in {:.1}s",
            time_ago(now, report.started_at_unix),
            report.duration_ms as f64 / 1000.0
        )
        .into(),
        categories: ModelRc::new(VecModel::from(report.results.iter().map(category_row).collect::<Vec<_>>())),
        deductions: ModelRc::new(VecModel::from(if report.cancelled { vec![] } else { deductions })),
        history: hist,
        storage_note: storage_note.into(),
    }
}

pub fn health_summary(latest: Option<&ScanSummary>, now: i64) -> HealthSummary {
    match latest.and_then(|s| s.score.map(|v| (s, v))) {
        Some((s, v)) => HealthSummary {
            score: v as i32,
            band: band_code(HealthScore { value: Some(v), ..Default::default() }.band()),
            when: time_ago(now, s.started_at_unix).into(),
        },
        None => HealthSummary { score: -1, band: 0, when: "".into() },
    }
}

fn load_history(storage: &SharedStorage) -> Vec<ScanSummary> {
    storage
        .lock()
        .ok()
        .and_then(|g| g.as_ref().and_then(|s| s.recent_scans(HISTORY_LIMIT).ok()))
        .unwrap_or_default()
}

/// Opens the database (if possible) and shows saved history and the last score.
pub fn init(window: &MainWindow) -> SharedStorage {
    let (storage, note) = match tuneup_platform::data_dir() {
        None => (None, "Scan history is unavailable: no data directory could be determined.".to_string()),
        Some(dir) => match Storage::open(&dir.join("tuneup.sqlite3")) {
            Ok(s) => (Some(s), String::new()),
            Err(e) => (None, format!("Scan history is unavailable: could not open the database ({e}).")),
        },
    };
    let shared: SharedStorage = Arc::new(Mutex::new(storage));
    let history = load_history(&shared);
    let now = now_unix();
    window.set_scan(scan_data(None, &history, &note, now));
    window.set_health(health_summary(history.first(), now));

    let cancel: Rc<RefCell<Arc<AtomicBool>>> = Rc::new(RefCell::new(Arc::new(AtomicBool::new(false))));
    {
        let cancel = cancel.clone();
        window.on_cancel_scan(move || cancel.borrow().store(true, Ordering::Relaxed));
    }
    {
        let weak = window.as_weak();
        let shared = shared.clone();
        window.on_start_scan(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_scanning() {
                return;
            }
            let flag = Arc::new(AtomicBool::new(false));
            *cancel.borrow_mut() = flag.clone();
            w.set_scanning(true);
            w.set_scan_progress(0.0);
            w.set_scan_step("Reading system information…".into());

            let weak = weak.clone();
            let shared = shared.clone();
            let note = note.clone();
            std::thread::spawn(move || {
                let progress_weak = weak.clone();
                let report = tuneup_scanner::run_scan(flag, move |p| {
                    let step = match p.current {
                        Some(c) => format!("Checking {} ({} of {})", c.title().to_lowercase(), p.completed + 1, p.total),
                        None => "Finishing…".to_string(),
                    };
                    let frac = p.fraction();
                    let _ = progress_weak.upgrade_in_event_loop(move |w| {
                        w.set_scan_progress(frac);
                        w.set_scan_step(step.into());
                    });
                });
                let score = health_score(&report.results);
                let mut note = note;
                if !report.cancelled {
                    match shared.lock() {
                        Ok(mut g) => match g.as_mut() {
                            Some(s) => {
                                if let Err(e) = s.save_scan(&report, &score) {
                                    note = format!("This scan could not be saved to history ({e}).");
                                }
                            }
                            None => {}
                        },
                        Err(_) => note = "This scan could not be saved to history.".into(),
                    }
                }
                let history = load_history(&shared);
                let now = now_unix();
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_scan(scan_data(Some(&(report.clone(), score.clone())), &history, &note, now));
                    if !report.cancelled {
                        w.set_health(health_summary(history.first(), now));
                    }
                    w.set_scanning(false);
                });
            });
        });
    }
    shared
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;
    use tuneup_core::{Finding, ScanCategory};

    fn report(cancelled: bool) -> (ScanReport, HealthScore) {
        let results = vec![
            CategoryResult {
                category: ScanCategory::Memory,
                status: CategoryStatus::Completed,
                findings: vec![Finding {
                    id: "m".into(),
                    category: ScanCategory::Memory,
                    severity: Severity::Warning,
                    title: "High".into(),
                    detail: "d".into(),
                    penalty: 8,
                }],
                duration_ms: 1,
            },
            CategoryResult {
                category: ScanCategory::Battery,
                status: CategoryStatus::Skipped("none".into()),
                findings: vec![],
                duration_ms: 0,
            },
        ];
        let score = health_score(&results);
        (ScanReport { started_at_unix: 1000, duration_ms: 500, cancelled, results }, score)
    }

    #[test]
    fn time_ago_buckets() {
        assert_eq!(time_ago(100, 100), "just now");
        assert_eq!(time_ago(700, 100), "10 min ago");
        assert_eq!(time_ago(100 + 7200, 100), "2 h ago");
        assert_eq!(time_ago(100 + 3 * 86_400, 100), "3 days ago");
    }

    #[test]
    fn maps_score_deductions_and_skips() {
        let r = report(false);
        let d = scan_data(Some(&r), &[], "", 1100);
        assert_eq!(d.score, 92);
        assert_eq!(d.band, 0);
        assert_eq!(d.deductions.row_count(), 1);
        assert_eq!(d.deductions.row_data(0).unwrap().label.as_str(), "−8 pts");
        assert_eq!(d.categories.row_count(), 2);
        assert_eq!(d.categories.row_data(1).unwrap().status_kind, 1);
    }

    #[test]
    fn cancelled_scan_is_never_scored() {
        let d = scan_data(Some(&report(true)), &[], "", 1100);
        assert_eq!(d.score, -1);
        assert_eq!(d.deductions.row_count(), 0);
    }

    #[test]
    fn no_result_has_no_score() {
        let d = scan_data(None, &[], "", 0);
        assert!(!d.has_result);
        assert_eq!(d.score, -1);
        assert_eq!(health_summary(None, 0).score, -1);
    }
}
