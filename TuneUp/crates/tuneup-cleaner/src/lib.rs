//! Junk file discovery and confirmed deletion.
//!
//! OpenCleaner powers junk detection and approved-file removal. SparkPC scopes
//! its engine scans to known-safe temporary/cache roots, presents detections for
//! review, and removes only what the user explicitly selects.

pub mod delete;
pub mod model;
pub mod privacy;
pub mod roots;
pub mod scan;

pub use model::{
    CleanCategoryId, CleanItem, CleanCategoryResult, CleanPlan, CleanResult, DeleteError,
};
pub use delete::{delete_items, delete_paths, shred_paths, summarize};
pub use privacy::{
    clean_traces, clean_traces_filtered, scan_traces, PrivacyAction, PrivacyCleanError,
    PrivacyCleanResult, PrivacyFilter, PrivacyKind, PrivacyTrace,
};
pub use scan::scan_all;
