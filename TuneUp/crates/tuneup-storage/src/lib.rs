//! SQLite persistence: scan history and settings. Schema is versioned with
//! `PRAGMA user_version` so later phases can add migrations.

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use tuneup_core::{CategoryStatus, HealthScore, ScanReport};

pub use rusqlite::Error as SqlError;

const SCHEMA_VERSION: i32 = 3;

const MIGRATION_V1: &str = "
CREATE TABLE scans (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    score INTEGER
);
CREATE TABLE findings (
    scan_id INTEGER NOT NULL REFERENCES scans(id) ON DELETE CASCADE,
    category TEXT NOT NULL,
    finding_id TEXT NOT NULL,
    severity TEXT NOT NULL,
    title TEXT NOT NULL,
    penalty INTEGER NOT NULL
);
CREATE INDEX findings_scan ON findings(scan_id);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

const MIGRATION_V2: &str = "
CREATE TABLE cleanup_operations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    bytes_freed INTEGER NOT NULL,
    files_deleted INTEGER NOT NULL,
    error_count INTEGER NOT NULL
);
CREATE TABLE cleanup_files (
    operation_id INTEGER NOT NULL REFERENCES cleanup_operations(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    deleted INTEGER NOT NULL,
    error TEXT
);
CREATE INDEX cleanup_files_operation ON cleanup_files(operation_id);
";

const MIGRATION_V3: &str = "
CREATE TABLE action_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at INTEGER NOT NULL,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    detail TEXT NOT NULL,
    success INTEGER NOT NULL
);
CREATE INDEX action_log_started ON action_log(started_at);
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanSummary {
    pub id: i64,
    pub started_at_unix: i64,
    pub duration_ms: u64,
    /// `None` when no category could be scored.
    pub score: Option<u8>,
    pub finding_count: u32,
    pub total_penalty: u32,
}

/// A past cleanup operation, shown in the cleaner history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupSummary {
    pub id: i64,
    pub started_at_unix: i64,
    pub duration_ms: u64,
    pub bytes_freed: u64,
    pub files_deleted: u64,
    pub error_count: u32,
}

/// One entry in the unified action log (Maintenance tab).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionLogEntry {
    pub id: i64,
    pub started_at_unix: i64,
    /// Machine-readable category, e.g. "startup", "privacy-clean".
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub success: bool,
}

pub struct Storage {
    conn: Connection,
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self, SqlError> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self, SqlError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self, SqlError> {
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 1 {
            conn.execute_batch(&format!("BEGIN; {MIGRATION_V1} PRAGMA user_version = 1; COMMIT;"))?;
        }
        if version < 2 {
            conn.execute_batch(&format!("BEGIN; {MIGRATION_V2} PRAGMA user_version = 2; COMMIT;"))?;
        }
        if version < 3 {
            conn.execute_batch(&format!("BEGIN; {MIGRATION_V3} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"))?;
        }
        Ok(Self { conn })
    }

    /// Stores a completed scan and its findings atomically. Returns the scan id.
    pub fn save_scan(&mut self, report: &ScanReport, score: &HealthScore) -> Result<i64, SqlError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO scans (started_at, duration_ms, score) VALUES (?1, ?2, ?3)",
            params![report.started_at_unix, report.duration_ms as i64, score.value.map(i64::from)],
        )?;
        let id = tx.last_insert_rowid();
        {
            let mut stmt = tx.prepare(
                "INSERT INTO findings (scan_id, category, finding_id, severity, title, penalty)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for r in report.results.iter().filter(|r| r.status == CategoryStatus::Completed) {
                for f in &r.findings {
                    stmt.execute(params![id, r.category.id(), f.id, f.severity.id(), f.title, f.penalty])?;
                }
            }
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn recent_scans(&self, limit: u32) -> Result<Vec<ScanSummary>, SqlError> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.started_at, s.duration_ms, s.score,
                    COUNT(f.scan_id), COALESCE(SUM(f.penalty), 0)
             FROM scans s LEFT JOIN findings f ON f.scan_id = s.id
             GROUP BY s.id ORDER BY s.id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| {
            Ok(ScanSummary {
                id: r.get(0)?,
                started_at_unix: r.get(1)?,
                duration_ms: r.get::<_, i64>(2)? as u64,
                score: r.get::<_, Option<i64>>(3)?.map(|v| v as u8),
                finding_count: r.get::<_, i64>(4)? as u32,
                total_penalty: r.get::<_, i64>(5)? as u32,
            })
        })?;
        rows.collect()
    }

    pub fn latest_scan(&self) -> Result<Option<ScanSummary>, SqlError> {
        Ok(self.recent_scans(1)?.into_iter().next())
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), SqlError> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, SqlError> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
            .optional()
    }

    /// Records a completed cleanup operation and its per-file results. Returns the operation id.
    /// `files` is a list of `(path, deleted, error)` for every file attempted.
    pub fn save_cleanup_operation(
        &mut self,
        started_at_unix: i64,
        duration_ms: u64,
        bytes_freed: u64,
        files_deleted: u64,
        error_count: u32,
        files: &[(PathBuf, bool, Option<String>)],
    ) -> Result<i64, SqlError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO cleanup_operations (started_at, duration_ms, bytes_freed, files_deleted, error_count)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                started_at_unix,
                duration_ms as i64,
                bytes_freed as i64,
                files_deleted as i64,
                error_count as i64
            ],
        )?;
        let id = tx.last_insert_rowid();
        {
            let mut stmt = tx.prepare(
                "INSERT INTO cleanup_files (operation_id, path, deleted, error)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (path, deleted, error) in files {
                stmt.execute(params![
                    id,
                    path.to_string_lossy(),
                    if *deleted { 1 } else { 0 },
                    error
                ])?;
            }
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn recent_cleanups(&self, limit: u32) -> Result<Vec<CleanupSummary>, SqlError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, started_at, duration_ms, bytes_freed, files_deleted, error_count
             FROM cleanup_operations
             ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| {
            Ok(CleanupSummary {
                id: r.get(0)?,
                started_at_unix: r.get::<_, i64>(1)?,
                duration_ms: r.get::<_, i64>(2)? as u64,
                bytes_freed: r.get::<_, i64>(3)? as u64,
                files_deleted: r.get::<_, i64>(4)? as u64,
                error_count: r.get::<_, i64>(5)? as u32,
            })
        })?;
        rows.collect()
    }

    /// Append one entry to the unified action log. Returns the entry id.
    pub fn log_action(
        &self,
        started_at_unix: i64,
        kind: &str,
        title: &str,
        detail: &str,
        success: bool,
    ) -> Result<i64, SqlError> {
        self.conn.execute(
            "INSERT INTO action_log (started_at, kind, title, detail, success) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![started_at_unix, kind, title, detail, if success { 1 } else { 0 }],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn recent_actions(&self, limit: u32) -> Result<Vec<ActionLogEntry>, SqlError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, started_at, kind, title, detail, success
             FROM action_log ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| {
            Ok(ActionLogEntry {
                id: r.get(0)?,
                started_at_unix: r.get::<_, i64>(1)?,
                kind: r.get(2)?,
                title: r.get(3)?,
                detail: r.get(4)?,
                success: r.get::<_, i64>(5)? != 0,
            })
        })?;
        rows.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tuneup_core::{health_score, CategoryResult, Finding, ScanCategory, Severity};

    fn report(penalty: u8) -> ScanReport {
        ScanReport {
            started_at_unix: 1_700_000_000,
            duration_ms: 250,
            cancelled: false,
            results: vec![CategoryResult {
                category: ScanCategory::Memory,
                status: CategoryStatus::Completed,
                findings: vec![Finding {
                    id: "memory-usage".into(),
                    category: ScanCategory::Memory,
                    severity: Severity::Warning,
                    title: "High".into(),
                    detail: String::new(),
                    penalty,
                }],
                duration_ms: 10,
            }],
        }
    }

    #[test]
    fn saves_and_lists_newest_first() {
        let mut s = Storage::open_in_memory().unwrap();
        let (a, b) = (report(8), report(0));
        s.save_scan(&a, &health_score(&a.results)).unwrap();
        s.save_scan(&b, &health_score(&b.results)).unwrap();
        let list = s.recent_scans(10).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].score, Some(100));
        assert_eq!(list[1].score, Some(92));
        assert_eq!((list[1].finding_count, list[1].total_penalty), (1, 8));
        assert_eq!(s.latest_scan().unwrap().unwrap().id, list[0].id);
    }

    #[test]
    fn settings_round_trip_and_overwrite() {
        let s = Storage::open_in_memory().unwrap();
        assert_eq!(s.setting("k").unwrap(), None);
        s.set_setting("k", "1").unwrap();
        s.set_setting("k", "2").unwrap();
        assert_eq!(s.setting("k").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn action_log_round_trip_newest_first() {
        let s = Storage::open_in_memory().unwrap();
        s.log_action(100, "startup", "Startup entry disabled", "App (chrome.exe)", true)
            .unwrap();
        s.log_action(200, "privacy-clean", "Privacy clean", "Cleared 2 items", false)
            .unwrap();
        let list = s.recent_actions(10).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].kind, "privacy-clean");
        assert!(!list[0].success);
        assert_eq!(list[1].title, "Startup entry disabled");
        assert!(list[1].success);
    }

    #[test]
    fn reopening_file_keeps_data() {
        let path = std::env::temp_dir().join(format!("tuneup-db-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let mut s = Storage::open(&path).unwrap();
            let r = report(8);
            s.save_scan(&r, &health_score(&r.results)).unwrap();
        }
        assert_eq!(Storage::open(&path).unwrap().recent_scans(5).unwrap().len(), 1);
        std::fs::remove_file(&path).unwrap();
    }
}
