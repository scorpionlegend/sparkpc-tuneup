//! Junk file discovery and confirmed deletion.
//!
//! This crate finds safe-to-remove temporary and cache files, lets the caller
//! review them, and deletes only what the user explicitly selects. It never
//! touches personal documents and never deletes operating system files.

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
