//! Privacy trace discovery and cleaning.
//!
//! Scans browser profiles for history, cookie, session and cache data
//! plus Windows Recent items. History/cookies are cleaned by deleting
//! database rows (bookmarks, passwords and downloaded files are never
//! touched); sessions/cache/recent items are plain files.
//!
//! Privacy rule: scans only count records and measure sizes. Page titles
//! and URLs are never read into memory for display.

use std::collections::HashSet;
use std::path::PathBuf;

use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};

/// Category of privacy trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrivacyKind {
    History,
    Cookies,
    Sessions,
    Cache,
    RecentItems,
}

impl PrivacyKind {
    pub const fn id(self) -> &'static str {
        match self {
            Self::History => "history",
            Self::Cookies => "cookies",
            Self::Sessions => "sessions",
            Self::Cache => "cache",
            Self::RecentItems => "recent-items",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::History => "Browsing history",
            Self::Cookies => "Cookies",
            Self::Sessions => "Sessions & tabs",
            Self::Cache => "Cache",
            Self::RecentItems => "Recent items",
        }
    }

    /// Record noun used in counts, e.g. "history entries".
    pub const fn record_noun(self) -> &'static str {
        match self {
            Self::History => "history entries",
            Self::Cookies => "cookies",
            Self::Sessions => "session files",
            Self::Cache => "cached files",
            Self::RecentItems => "recent items",
        }
    }
}

/// How a trace item is cleared.
#[derive(Debug, Clone)]
pub enum PrivacyAction {
    /// Delete rows from a SQLite database (statements are DELETEs).
    SqlRows {
        db: PathBuf,
        statements: Vec<&'static str>,
    },
    /// Delete the listed files.
    Files(Vec<PathBuf>),
}

/// One discovered trace item with its record count and size.
#[derive(Debug, Clone)]
pub struct PrivacyTrace {
    pub id: String,
    /// Browser/app name, e.g. "Microsoft Edge" or "Windows".
    pub browser: String,
    /// Profile label, e.g. "Default".
    pub profile: String,
    pub kind: PrivacyKind,
    /// Record count when it could be determined.
    pub count: Option<u64>,
    /// Total size in bytes (database file, or sum of files).
    pub size_bytes: u64,
    pub action: PrivacyAction,
}

/// Outcome of cleaning a set of trace items.
#[derive(Debug, Clone, Default)]
pub struct PrivacyCleanResult {
    pub cleared_items: u64,
    pub failed_items: u64,
    /// Database records deleted (history entries, cookies) across items.
    pub records_deleted: u64,
    /// Bytes freed by file deletions (sessions/cache/recent).
    pub bytes_freed: u64,
    pub errors: Vec<PrivacyCleanError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyCleanError {
    pub item_id: String,
    pub title: String,
    pub message: String,
}

/// User preferences that narrow what a privacy cleanup removes.
///
/// The defaults remove everything the scanned items contain. When an age is
/// set, only database rows older than that are deleted; when an allowlist is
/// set, cookies for those sites (and their subdomains) are kept.
#[derive(Debug, Clone, Default)]
pub struct PrivacyFilter {
    /// Site domains whose cookies must survive (e.g. "example.com").
    pub cookie_allowlist: Vec<String>,
    /// Keep cookies newer than this many days.
    pub cookie_age_days: Option<u32>,
    /// Keep history entries newer than this many days.
    pub history_age_days: Option<u32>,
}

impl PrivacyFilter {
    pub fn is_empty(&self) -> bool {
        self.cookie_allowlist.is_empty()
            && self.cookie_age_days.is_none()
            && self.history_age_days.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrowserFamily {
    Chromium,
    Firefox,
}

#[derive(Debug, Clone)]
struct BrowserProfile {
    browser: &'static str,
    profile: String,
    root: PathBuf,
    family: BrowserFamily,
}

/// Discover every privacy trace item on this machine.
pub fn scan_traces() -> Vec<PrivacyTrace> {
    let mut traces = Vec::new();
    for profile in browser_profiles() {
        traces.extend(scan_profile(&profile));
    }
    #[cfg(target_os = "windows")]
    if let Some(recent) = scan_recent_items() {
        traces.push(recent);
    }
    traces
}

/// Clean the given items. Each item is attempted independently; failures
/// (usually a locked database because the browser is still running) are
/// collected and reported, never hidden.
pub fn clean_traces(items: &[PrivacyTrace]) -> PrivacyCleanResult {
    clean_traces_filtered(items, &PrivacyFilter::default())
}

/// Clean the given items while honouring the user's cookie/history
/// preferences. See [`PrivacyFilter`].
pub fn clean_traces_filtered(
    items: &[PrivacyTrace],
    filter: &PrivacyFilter,
) -> PrivacyCleanResult {
    let mut result = PrivacyCleanResult::default();
    for item in items {
        match clean_one(item, filter) {
            Ok(outcome) => {
                result.cleared_items += 1;
                result.records_deleted += outcome.records;
                result.bytes_freed += outcome.bytes;
            }
            Err(message) => {
                result.failed_items += 1;
                result.errors.push(PrivacyCleanError {
                    item_id: item.id.clone(),
                    title: format!("{} ({})", item.browser, item.kind.title()),
                    message,
                });
            }
        }
    }
    result
}

struct CleanOutcome {
    records: u64,
    bytes: u64,
}

fn clean_one(item: &PrivacyTrace, filter: &PrivacyFilter) -> Result<CleanOutcome, String> {
    match &item.action {
        PrivacyAction::SqlRows { db, statements } => {
            let records = clean_sql_rows(db, statements, item.kind, filter)?;
            Ok(CleanOutcome {
                records,
                bytes: 0,
            })
        }
        PrivacyAction::Files(paths) => {
            let mut bytes = 0u64;
            let mut failures: Vec<String> = Vec::new();
            for path in paths {
                match std::fs::metadata(path) {
                    Ok(m) => match std::fs::remove_file(path) {
                        Ok(()) => bytes += m.len(),
                        Err(e) => failures.push(format!("{}: {e}", path.display())),
                    },
                    // Already gone (e.g. browser rewrote it): not a failure.
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => failures.push(format!("{}: {e}", path.display())),
                }
            }
            if failures.is_empty() {
                let records = paths.len() as u64;
                Ok(CleanOutcome {
                    records,
                    bytes,
                })
            } else {
                Err(failures.join("; "))
            }
        }
    }
}

/// Delete rows statement-by-statement inside one transaction, skipping
/// statements whose table does not exist in this database version.
/// Returns the number of rows deleted. VACUUM is attempted afterwards
/// (best effort) so the file actually shrinks.
fn clean_sql_rows(
    db: &std::path::Path,
    statements: &[&'static str],
    kind: PrivacyKind,
    filter: &PrivacyFilter,
) -> Result<u64, String> {
    if !db.is_file() {
        return Err("The database file no longer exists.".to_string());
    }
    let mut conn = Connection::open(db)
        .map_err(|e| format!("Could not open the database (browser still running?): {e}"))?;
    let tx = conn
        .transaction()
        .map_err(|e| format!("Could not start cleaning (browser still running?): {e}"))?;
    let mut deleted: u64 = 0;
    for stmt in statements {
        // Table name is the token after FROM; skip missing tables.
        let table = stmt
            .split_whitespace()
            .nth(2)
            .unwrap_or_default()
            .trim_matches(|c| c == '"' || c == ';');
        let exists: bool = tx
            .query_row(
                "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type IN ('table','view') AND name = ?1",
                [table],
                |row| row.get(0),
            )
            .unwrap_or(false);
        if !exists {
            continue;
        }

        let mut sql = stmt.trim_end_matches(';').to_string();
        let mut params: Vec<Value> = Vec::new();
        let mut conditions: Vec<String> = Vec::new();
        let columns = if filter.is_empty() {
            Vec::new()
        } else {
            table_columns(&tx, table)
        };

        match kind {
            PrivacyKind::Cookies => {
                if !filter.cookie_allowlist.is_empty() {
                    if let Some(host) = find_column(&columns, &["host_key", "host"]) {
                        let mut keep: Vec<String> = Vec::new();
                        for site in &filter.cookie_allowlist {
                            let site = site
                                .trim()
                                .trim_start_matches('.')
                                .to_lowercase();
                            if site.is_empty() {
                                continue;
                            }
                            keep.push(format!("\"{host}\" = ?"));
                            params.push(Value::Text(site.clone()));
                            keep.push(format!("\"{host}\" LIKE ?"));
                            params.push(Value::Text(format!("%.{site}")));
                        }
                        if !keep.is_empty() {
                            conditions.push(format!("NOT ({})", keep.join(" OR ")));
                        }
                    }
                }
                if let Some(days) = filter.cookie_age_days {
                    let Some(time) = find_column(
                        &columns,
                        &["last_access_utc", "lastAccessed", "creation_utc", "creationTime"],
                    ) else {
                        // No timestamp: deleting would ignore the age
                        // preference, so leave this table alone.
                        continue;
                    };
                    conditions.push(format!("\"{time}\" < ?"));
                    params.push(Value::Integer(cutoff_micros(time, days)));
                }
            }
            PrivacyKind::History => {
                if let Some(days) = filter.history_age_days {
                    let Some(time) = find_column(
                        &columns,
                        &[
                            "last_visit_time",
                            "visit_time",
                            "last_visit_date",
                            "visit_date",
                            "start_time",
                        ],
                    ) else {
                        // No timestamp: deleting these would ignore the
                        // "older than" preference, so leave them alone.
                        continue;
                    };
                    conditions.push(format!("\"{time}\" < ?"));
                    params.push(Value::Integer(cutoff_micros(time, days)));
                }
            }
            _ => {}
        }

        if !conditions.is_empty() {
            let upper = sql.to_uppercase();
            if upper.contains(" WHERE ") {
                sql.push_str(" AND ");
            } else {
                sql.push_str(" WHERE ");
            }
            sql.push_str(&conditions.join(" AND "));
        }

        deleted += tx
            .execute(&sql, rusqlite::params_from_iter(params.into_iter()))
            .map_err(|e| format!("Cleaning failed (browser still running?): {e}"))?
            as u64;
    }
    tx.commit()
        .map_err(|e| format!("Could not save the changes: {e}"))?;
    let _ = conn.execute_batch("VACUUM");
    Ok(deleted)
}

fn table_columns(conn: &Connection, table: &str) -> Vec<String> {
    let mut columns = Vec::new();
    if let Ok(mut stmt) = conn.prepare(&format!("PRAGMA table_info(\"{table}\")")) {
        if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1)) {
            columns.extend(rows.flatten());
        }
    }
    columns
}

fn find_column<'a>(columns: &'a [String], candidates: &[&str]) -> Option<&'a str> {
    candidates.iter().find_map(|candidate| {
        columns
            .iter()
            .find(|column| column.eq_ignore_ascii_case(candidate))
            .map(String::as_str)
    })
}

/// Cutoff in the timestamp unit used by `column`, microseconds.
fn cutoff_micros(column: &str, days: u32) -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as i64)
        .unwrap_or(0);
    let cutoff = now - i64::from(days) * 86_400 * 1_000_000;
    // Chromium stores microseconds since 1601-01-01; Firefox uses the Unix
    // epoch. The column name tells us which one this table uses.
    let chromium_epoch = column.ends_with("_utc")
        || matches!(column, "visit_time" | "last_visit_time" | "start_time");
    if chromium_epoch {
        cutoff + 11_644_473_600 * 1_000_000
    } else {
        cutoff
    }
}

fn sqlite_count(db: &std::path::Path, table: &str) -> Option<u64> {
    fn count_on(path: &std::path::Path, table: &str) -> Option<u64> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        conn.query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
            row.get::<_, i64>(0)
        })
        .ok()
        .map(|n| n.max(0) as u64)
    }

    if let Some(n) = count_on(db, table) {
        return Some(n);
    }
    // Browsers often hold their databases locked while running, which
    // blocks even read-only opens. Fall back to counting a temporary
    // copy (including -wal/-shm sidecars when present).
    let stamp = format!(
        "tuneup-privacy-count-{}-{}",
        std::process::id(),
        db.file_name()
            .map(|n| n.to_string_lossy().replace('/', "_"))
            .unwrap_or_else(|| "db".to_string())
    );
    let copy_path = std::env::temp_dir().join(stamp);
    let copied = std::fs::copy(db, &copy_path).is_ok();
    let mut sidecars: Vec<PathBuf> = Vec::new();
    if copied {
        for suffix in ["-wal", "-shm"] {
            let src_name = format!(
                "{}{suffix}",
                db.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
            );
            let src = db.with_file_name(&src_name);
            if src.is_file() {
                let dst_name = format!("{}{suffix}", copy_path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
                let dst = copy_path.with_file_name(dst_name);
                if std::fs::copy(&src, &dst).is_ok() {
                    sidecars.push(dst);
                }
            }
        }
    }
    let result = if copied { count_on(&copy_path, table) } else { None };
    let _ = std::fs::remove_file(&copy_path);
    for sidecar in sidecars {
        let _ = std::fs::remove_file(sidecar);
    }
    result
}

fn file_size(path: &std::path::Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

fn make_id(browser: &str, profile: &str, kind: PrivacyKind) -> String {
    format!("{browser}|{profile}|{}", kind.id())
}

fn scan_profile(profile: &BrowserProfile) -> Vec<PrivacyTrace> {
    match profile.family {
        BrowserFamily::Chromium => scan_chromium(profile),
        BrowserFamily::Firefox => scan_firefox(profile),
    }
}

fn scan_chromium(profile: &BrowserProfile) -> Vec<PrivacyTrace> {
    let mut out = Vec::new();
    let root = &profile.root;

    let history_db = root.join("History");
    if history_db.is_file() {
        out.push(PrivacyTrace {
            id: make_id(profile.browser, &profile.profile, PrivacyKind::History),
            browser: profile.browser.to_string(),
            profile: profile.profile.clone(),
            kind: PrivacyKind::History,
            count: sqlite_count(&history_db, "urls"),
            size_bytes: file_size(&history_db),
            action: PrivacyAction::SqlRows {
                db: history_db,
                statements: vec![
                    "DELETE FROM visits",
                    "DELETE FROM keyword_search_terms",
                    "DELETE FROM downloads_url_chains",
                    "DELETE FROM downloads",
                    "DELETE FROM urls",
                ],
            },
        });
    }

    let cookies_db = ["Network/Cookies", "Cookies"]
        .iter()
        .map(|rel| root.join(rel))
        .find(|p| p.is_file());
    if let Some(db) = cookies_db {
        out.push(PrivacyTrace {
            id: make_id(profile.browser, &profile.profile, PrivacyKind::Cookies),
            browser: profile.browser.to_string(),
            profile: profile.profile.clone(),
            kind: PrivacyKind::Cookies,
            count: sqlite_count(&db, "cookies"),
            size_bytes: file_size(&db),
            action: PrivacyAction::SqlRows {
                db,
                statements: vec!["DELETE FROM cookies"],
            },
        });
    }

    let mut session_files: Vec<PathBuf> = Vec::new();
    if let Ok(read) = std::fs::read_dir(root.join("Sessions")) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.is_file() {
                session_files.push(path);
            }
        }
    }
    for name in ["Current Session", "Last Session", "Current Tabs", "Last Tabs"] {
        let p = root.join(name);
        if p.is_file() {
            session_files.push(p);
        }
    }
    if !session_files.is_empty() {
        let size_bytes: u64 = session_files.iter().map(|p| file_size(p)).sum();
        let count = session_files.len() as u64;
        out.push(PrivacyTrace {
            id: make_id(profile.browser, &profile.profile, PrivacyKind::Sessions),
            browser: profile.browser.to_string(),
            profile: profile.profile.clone(),
            kind: PrivacyKind::Sessions,
            count: Some(count),
            size_bytes,
            action: PrivacyAction::Files(session_files),
        });
    }

    if let Some(cache) = collect_cache_dirs(&profile.root, &["Cache", "Code Cache", "GPUCache"]) {
        out.push(cache_item(profile, cache));
    }
    out
}

fn scan_firefox(profile: &BrowserProfile) -> Vec<PrivacyTrace> {
    let mut out = Vec::new();
    let root = &profile.root;

    let places_db = root.join("places.sqlite");
    if places_db.is_file() {
        out.push(PrivacyTrace {
            id: make_id(profile.browser, &profile.profile, PrivacyKind::History),
            browser: profile.browser.to_string(),
            profile: profile.profile.clone(),
            kind: PrivacyKind::History,
            count: sqlite_count(&places_db, "moz_places"),
            size_bytes: file_size(&places_db),
            action: PrivacyAction::SqlRows {
                db: places_db,
                // Keep places that are bookmarked; drop everything else.
                statements: vec![
                    "DELETE FROM moz_historyvisits",
                    "DELETE FROM moz_places WHERE id NOT IN (SELECT fk FROM moz_bookmarks WHERE fk IS NOT NULL)",
                ],
            },
        });
    }

    let cookies_db = root.join("cookies.sqlite");
    if cookies_db.is_file() {
        out.push(PrivacyTrace {
            id: make_id(profile.browser, &profile.profile, PrivacyKind::Cookies),
            browser: profile.browser.to_string(),
            profile: profile.profile.clone(),
            kind: PrivacyKind::Cookies,
            count: sqlite_count(&cookies_db, "moz_cookies"),
            size_bytes: file_size(&cookies_db),
            action: PrivacyAction::SqlRows {
                db: cookies_db,
                statements: vec!["DELETE FROM moz_cookies"],
            },
        });
    }

    let mut session_files: Vec<PathBuf> = Vec::new();
    let store = root.join("sessionstore.jsonlz4");
    if store.is_file() {
        session_files.push(store);
    }
    if let Ok(read) = std::fs::read_dir(root.join("sessionstore-backups")) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.is_file()
                && path
                    .extension()
                    .map_or(false, |e| e.eq_ignore_ascii_case("jsonlz4"))
            {
                session_files.push(path);
            }
        }
    }
    if !session_files.is_empty() {
        let size_bytes: u64 = session_files.iter().map(|p| file_size(p)).sum();
        let count = session_files.len() as u64;
        out.push(PrivacyTrace {
            id: make_id(profile.browser, &profile.profile, PrivacyKind::Sessions),
            browser: profile.browser.to_string(),
            profile: profile.profile.clone(),
            kind: PrivacyKind::Sessions,
            count: Some(count),
            size_bytes,
            action: PrivacyAction::Files(session_files),
        });
    }

    if let Some(cache) = collect_cache_dirs(&profile.root, &["cache2"]) {
        out.push(cache_item(profile, cache));
    }
    out
}

fn collect_cache_dirs(
    root: &std::path::Path,
    names: &[&str],
) -> Option<(Vec<PathBuf>, u64)> {
    use std::sync::atomic::AtomicBool;

    let cancel = AtomicBool::new(false);
    let mut files: Vec<PathBuf> = Vec::new();
    let mut bytes: u64 = 0;
    for name in names {
        let dir = root.join(name);
        if !dir.is_dir() {
            continue;
        }
        let collected = crate::scan::collect_files(
            &dir,
            crate::model::CleanCategoryId::BrowserCaches,
            crate::scan::FileLimits::default(),
            &cancel,
        );
        bytes += collected.bytes;
        files.extend(collected.files.into_iter().map(|f| f.path));
    }
    if files.is_empty() {
        None
    } else {
        Some((files, bytes))
    }
}

fn cache_item(profile: &BrowserProfile, (files, bytes): (Vec<PathBuf>, u64)) -> PrivacyTrace {
    PrivacyTrace {
        id: make_id(profile.browser, &profile.profile, PrivacyKind::Cache),
        browser: profile.browser.to_string(),
        profile: profile.profile.clone(),
        kind: PrivacyKind::Cache,
        count: Some(files.len() as u64),
        size_bytes: bytes,
        action: PrivacyAction::Files(files),
    }
}

#[cfg(target_os = "windows")]
fn scan_recent_items() -> Option<PrivacyTrace> {
    use std::sync::atomic::AtomicBool;

    let appdata = std::env::var_os("APPDATA")?;
    let root = PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Recent");
    if !root.is_dir() {
        return None;
    }
    let cancel = AtomicBool::new(false);
    let collected = crate::scan::collect_files(
        &root,
        crate::model::CleanCategoryId::TempFiles,
        crate::scan::FileLimits::default(),
        &cancel,
    );
    if collected.files.is_empty() {
        return None;
    }
    let count = collected.files.len() as u64;
    Some(PrivacyTrace {
        id: make_id("Windows", "Recent", PrivacyKind::RecentItems),
        browser: "Windows".to_string(),
        profile: "Recent".to_string(),
        kind: PrivacyKind::RecentItems,
        count: Some(count),
        size_bytes: collected.bytes,
        action: PrivacyAction::Files(
            collected.files.into_iter().map(|f| f.path).collect(),
        ),
    })
}

// ---------------------------------------------------------------------------
// Profile discovery per platform.
// ---------------------------------------------------------------------------

fn chromium_profiles(browser: &'static str, user_data_dir: &std::path::Path) -> Vec<BrowserProfile> {
    let mut out = Vec::new();
    let Ok(read) = std::fs::read_dir(user_data_dir) else {
        return out;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        // Real profiles contain History or Preferences; component
        // directories (no such files) are skipped.
        if path.join("History").is_file() || path.join("Preferences").is_file() {
            out.push(BrowserProfile {
                browser,
                profile: path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default(),
                root: path,
                family: BrowserFamily::Chromium,
            });
        }
    }
    out.sort_by(|a, b| a.profile.cmp(&b.profile));
    out
}

fn firefox_profiles(profiles_dir: &std::path::Path) -> Vec<BrowserProfile> {
    let mut out = Vec::new();
    let Ok(read) = std::fs::read_dir(profiles_dir) else {
        return out;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() && path.join("places.sqlite").is_file() {
            out.push(BrowserProfile {
                browser: "Firefox",
                profile: path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default(),
                root: path,
                family: BrowserFamily::Firefox,
            });
        }
    }
    out.sort_by(|a, b| a.profile.cmp(&b.profile));
    out
}

#[cfg(target_os = "windows")]
fn browser_profiles() -> Vec<BrowserProfile> {
    let mut out = Vec::new();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    if let Some(local) = &local {
        out.extend(chromium_profiles(
            "Google Chrome",
            &local.join("Google").join("Chrome").join("User Data"),
        ));
        out.extend(chromium_profiles(
            "Microsoft Edge",
            &local.join("Microsoft").join("Edge").join("User Data"),
        ));
        out.extend(chromium_profiles(
            "Brave",
            &local.join("BraveSoftware").join("Brave-Browser").join("User Data"),
        ));
        out.extend(chromium_profiles(
            "Chromium",
            &local.join("Chromium").join("User Data"),
        ));
    }
    if let Some(roaming) = &roaming {
        out.extend(firefox_profiles(
            &roaming.join("Mozilla").join("Firefox").join("Profiles"),
        ));
    }
    out
}

#[cfg(target_os = "linux")]
fn browser_profiles() -> Vec<BrowserProfile> {
    let mut out = Vec::new();
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return out;
    };
    let config = home.join(".config");
    out.extend(chromium_profiles("Google Chrome", &config.join("google-chrome")));
    out.extend(chromium_profiles("Chromium", &config.join("chromium")));
    out.extend(chromium_profiles(
        "Brave",
        &config.join("BraveSoftware").join("Brave-Browser"),
    ));
    out.extend(firefox_profiles(&home.join(".mozilla").join("firefox")));
    out.extend(firefox_profiles(
        &home.join("snap").join("firefox").join("common").join(".mozilla").join("firefox"),
    ));
    out
}

#[cfg(target_os = "macos")]
fn browser_profiles() -> Vec<BrowserProfile> {
    let mut out = Vec::new();
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return out;
    };
    let support = home.join("Library").join("Application Support");
    out.extend(chromium_profiles(
        "Google Chrome",
        &support.join("Google").join("Chrome"),
    ));
    out.extend(chromium_profiles(
        "Microsoft Edge",
        &support.join("Microsoft Edge"),
    ));
    out.extend(chromium_profiles(
        "Brave",
        &support.join("BraveSoftware").join("Brave-Browser"),
    ));
    out.extend(chromium_profiles("Chromium", &support.join("Chromium")));
    out.extend(firefox_profiles(
        &support.join("Firefox").join("Profiles"),
    ));
    out
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn browser_profiles() -> Vec<BrowserProfile> {
    Vec::new()
}

/// Item ids present in `items` (helper for tests/callers pruning state).
pub fn item_ids(items: &[PrivacyTrace]) -> HashSet<String> {
    items.iter().map(|i| i.id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tuneup-privacy-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn chromium_history_rows_delete_but_keep_other_tables() {
        let dir = scratch_dir("chromium");
        let db = dir.join("History");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT);
                 CREATE TABLE visits (id INTEGER PRIMARY KEY, url INTEGER);
                 CREATE TABLE downloads (id INTEGER PRIMARY KEY);
                 CREATE TABLE downloads_url_chains (id INTEGER PRIMARY KEY, download_id INTEGER);
                 CREATE TABLE keyword_search_terms (keyword_id INTEGER PRIMARY KEY);
                 CREATE TABLE bookmarks_in_history (id INTEGER PRIMARY KEY);",
            )
            .unwrap();
            conn.execute("INSERT INTO urls VALUES (1, 'https://example.invalid/')", [])
                .unwrap();
            conn.execute("INSERT INTO visits VALUES (1, 1)", []).unwrap();
            conn.execute("INSERT INTO downloads VALUES (1)", []).unwrap();
            conn.execute("INSERT INTO bookmarks_in_history VALUES (7)", [])
                .unwrap();
        }

        let profile = BrowserProfile {
            browser: "Google Chrome",
            profile: "Default".to_string(),
            root: dir.clone(),
            family: BrowserFamily::Chromium,
        };
        let traces = scan_chromium(&profile);
        let history = traces
            .iter()
            .find(|t| t.kind == PrivacyKind::History)
            .expect("history item");
        // Count only — the URL text itself is never surfaced.
        assert_eq!(history.count, Some(1));

        let result = clean_traces(std::slice::from_ref(history));
        assert_eq!(result.cleared_items, 1);
        assert!(result.records_deleted >= 3, "records={}", result.records_deleted);

        let conn = Connection::open(&db).unwrap();
        let urls: i64 = conn.query_row("SELECT COUNT(*) FROM urls", [], |r| r.get(0)).unwrap();
        let kept: i64 = conn
            .query_row("SELECT COUNT(*) FROM bookmarks_in_history", [], |r| r.get(0))
            .unwrap();
        assert_eq!(urls, 0);
        assert_eq!(kept, 1, "unrelated tables must be preserved");
        drop(conn);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn firefox_history_keeps_bookmarked_places() {
        let dir = scratch_dir("firefox");
        let db = dir.join("places.sqlite");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT);
                 CREATE TABLE moz_historyvisits (id INTEGER PRIMARY KEY, place_id INTEGER);
                 CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, fk INTEGER);",
            )
            .unwrap();
            conn.execute("INSERT INTO moz_places VALUES (1, 'https://kept.invalid/')", [])
                .unwrap();
            conn.execute("INSERT INTO moz_places VALUES (2, 'https://gone.invalid/')", [])
                .unwrap();
            conn.execute("INSERT INTO moz_bookmarks VALUES (1, 1)", []).unwrap();
            conn.execute("INSERT INTO moz_historyvisits VALUES (1, 1)", [])
                .unwrap();
            conn.execute("INSERT INTO moz_historyvisits VALUES (2, 2)", [])
                .unwrap();
        }

        let profile = BrowserProfile {
            browser: "Firefox",
            profile: "default-release".to_string(),
            root: dir.clone(),
            family: BrowserFamily::Firefox,
        };
        let traces = scan_firefox(&profile);
        let history = traces
            .iter()
            .find(|t| t.kind == PrivacyKind::History)
            .expect("history item");
        assert_eq!(history.count, Some(2));

        let result = clean_traces(std::slice::from_ref(history));
        assert_eq!(result.failed_items, 0, "errors: {:?}", result.errors);

        let conn = Connection::open(&db).unwrap();
        let places: i64 = conn.query_row("SELECT COUNT(*) FROM moz_places", [], |r| r.get(0)).unwrap();
        let visits: i64 = conn
            .query_row("SELECT COUNT(*) FROM moz_historyvisits", [], |r| r.get(0))
            .unwrap();
        assert_eq!(places, 1, "bookmarked place must survive");
        assert_eq!(visits, 0);
        drop(conn);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cookie_allowlist_and_age_keep_matching_and_recent_rows() {
        let dir = scratch_dir("cookie-filter");
        let db = dir.join("Cookies");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE cookies (host_key TEXT, name TEXT, last_access_utc INTEGER);",
            )
            .unwrap();
            let now = cutoff_micros("last_access_utc", 0);
            let old = cutoff_micros("last_access_utc", 30);
            for (host, stamp) in [
                ("allowed.example.com", old),
                ("sub.allowed.example.com", old),
                ("other.example.com", old),
                ("recent.example.com", now),
            ] {
                conn.execute(
                    "INSERT INTO cookies VALUES (?1, 'id', ?2)",
                    rusqlite::params![host, stamp],
                )
                .unwrap();
            }
        }

        let trace = PrivacyTrace {
            id: "cookies".into(),
            browser: "Google Chrome".into(),
            profile: "Default".into(),
            kind: PrivacyKind::Cookies,
            count: Some(4),
            size_bytes: 0,
            action: PrivacyAction::SqlRows {
                db: db.clone(),
                statements: vec!["DELETE FROM cookies"],
            },
        };
        let filter = PrivacyFilter {
            cookie_allowlist: vec!["allowed.example.com".into()],
            cookie_age_days: Some(7),
            history_age_days: None,
        };
        let result = clean_traces_filtered(std::slice::from_ref(&trace), &filter);
        assert_eq!(result.failed_items, 0, "errors: {:?}", result.errors);

        let conn = Connection::open(&db).unwrap();
        let mut hosts: Vec<String> = conn
            .prepare("SELECT host_key FROM cookies ORDER BY host_key")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .flatten()
            .collect();
        hosts.sort();
        assert_eq!(
            hosts,
            ["allowed.example.com", "recent.example.com", "sub.allowed.example.com"]
        );
        drop(conn);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn history_age_keeps_recent_rows_and_untimed_tables() {
        let dir = scratch_dir("history-filter");
        let db = dir.join("History");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, last_visit_time INTEGER);
                 CREATE TABLE visits (id INTEGER PRIMARY KEY, url INTEGER, visit_time INTEGER);
                 CREATE TABLE downloads (id INTEGER PRIMARY KEY, start_time INTEGER);
                 CREATE TABLE keyword_search_terms (keyword_id INTEGER PRIMARY KEY);",
            )
            .unwrap();
            let now = cutoff_micros("last_visit_time", 0);
            let old = cutoff_micros("last_visit_time", 30);
            conn.execute(
                "INSERT INTO urls VALUES (1, 'old', ?1), (2, 'new', ?2)",
                rusqlite::params![old, now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO visits VALUES (1, 1, ?1), (2, 2, ?2)",
                rusqlite::params![old, now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO downloads VALUES (1, ?1), (2, ?2)",
                rusqlite::params![old, now],
            )
            .unwrap();
            conn.execute("INSERT INTO keyword_search_terms VALUES (1)", [])
                .unwrap();
        }

        let trace = PrivacyTrace {
            id: "history".into(),
            browser: "Google Chrome".into(),
            profile: "Default".into(),
            kind: PrivacyKind::History,
            count: Some(2),
            size_bytes: 0,
            action: PrivacyAction::SqlRows {
                db: db.clone(),
                statements: vec![
                    "DELETE FROM visits",
                    "DELETE FROM urls",
                    "DELETE FROM downloads",
                    "DELETE FROM keyword_search_terms",
                ],
            },
        };
        let filter = PrivacyFilter {
            history_age_days: Some(7),
            ..PrivacyFilter::default()
        };
        let result = clean_traces_filtered(std::slice::from_ref(&trace), &filter);
        assert_eq!(result.failed_items, 0, "errors: {:?}", result.errors);

        let conn = Connection::open(&db).unwrap();
        for table in ["urls", "visits", "downloads", "keyword_search_terms"] {
            let count: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0))
                .unwrap();
            assert_eq!(count, 1, "{table} should keep its recent/untimed row");
        }
        drop(conn);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn session_files_are_deleted() {
        let dir = scratch_dir("sessions");
        let sessions = dir.join("Sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(sessions.join("session_1"), b"data").unwrap();
        std::fs::write(dir.join("Current Session"), b"data").unwrap();

        let profile = BrowserProfile {
            browser: "Microsoft Edge",
            profile: "Default".to_string(),
            root: dir.clone(),
            family: BrowserFamily::Chromium,
        };
        let traces = scan_chromium(&profile);
        let item = traces
            .iter()
            .find(|t| t.kind == PrivacyKind::Sessions)
            .expect("sessions item");
        assert_eq!(item.count, Some(2));

        let result = clean_traces(std::slice::from_ref(item));
        assert_eq!(result.cleared_items, 1);
        assert!(!sessions.join("session_1").exists());
        assert!(!dir.join("Current Session").exists());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "live scan of this machine's browser profiles (read-only)"]
    fn live_scan() {
        for trace in scan_traces() {
            println!(
                "{} {} {} count={:?} size={}",
                trace.browser,
                trace.profile,
                trace.kind.title(),
                trace.count,
                trace.size_bytes
            );
        }
    }
}
