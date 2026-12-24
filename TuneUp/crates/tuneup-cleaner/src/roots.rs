//! Platform-specific root directories scanned for each cleanup category.
//!
//! Only well-known, safe-to-remove locations are included. Personal documents and
//! operating system files are never scanned. Each returned path is filtered to the
//! paths that actually exist on the device, and duplicates are removed.

use std::path::PathBuf;

use crate::model::CleanCategoryId;

/// Root directories to scan for the given category on this platform.
pub fn category_roots(category: CleanCategoryId) -> Vec<PathBuf> {
    let roots = match category {
        CleanCategoryId::TempFiles => temp_roots(),
        CleanCategoryId::AppCaches => app_cache_roots(),
        CleanCategoryId::ThumbnailCaches => thumbnail_cache_roots(),
        CleanCategoryId::RecycleBin => recycle_bin_roots(),
        CleanCategoryId::BrowserCaches => browser_cache_roots(),
    };
    dedup(roots.into_iter().filter(|p| p.is_dir()).collect())
}

/// Whether the category has any known locations on this platform.
pub fn category_available(category: CleanCategoryId) -> bool {
    !category_roots(category).is_empty()
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// Keep the first occurrence of each distinct path.
fn dedup(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for p in paths {
        if !seen.iter().any(|s| *s == p) {
            seen.push(p.clone());
            out.push(p);
        }
    }
    out
}

#[allow(dead_code)]
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
fn temp_roots() -> Vec<PathBuf> {
    opencleaner::platform::existing_temp_dirs()
}

#[cfg(target_os = "windows")]
fn app_cache_roots() -> Vec<PathBuf> {
    opencleaner::discover_app_caches()
        .into_iter()
        .map(|cache| cache.path)
        .collect()
}

#[cfg(target_os = "windows")]
fn thumbnail_cache_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        // Windows thumbnail + icon cache. Windows rebuilds these on demand.
        roots.push(
            PathBuf::from(local)
                .join("Microsoft")
                .join("Windows")
                .join("Explorer"),
        );
    }
    roots
}

#[cfg(target_os = "windows")]
fn recycle_bin_roots() -> Vec<PathBuf> {
    // $Recycle.Bin sits at the root of each fixed drive. We probe drive letters and
    // keep only the ones that exist, avoiding any dependency on disk enumeration APIs.
    let mut out = Vec::new();
    for letter in b'A'..=b'Z' {
        let root = PathBuf::from(format!("{}:\\", letter as char));
        let bin = root.join("$Recycle.Bin");
        if bin.is_dir() {
            out.push(bin);
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn browser_cache_roots() -> Vec<PathBuf> {
    opencleaner::discover_browser_caches()
        .into_iter()
        .map(|cache| cache.path)
        .collect()
}

// ---------------------------------------------------------------------------
// Linux
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn temp_roots() -> Vec<PathBuf> {
    opencleaner::platform::existing_temp_dirs()
}

#[cfg(target_os = "linux")]
fn app_cache_roots() -> Vec<PathBuf> {
    opencleaner::discover_app_caches()
        .into_iter()
        .map(|cache| cache.path)
        .collect()
}

#[cfg(target_os = "linux")]
fn thumbnail_cache_roots() -> Vec<PathBuf> {
    home()
        .map(|h| vec![h.join(".thumbnails"), h.join(".cache").join("thumbnails")])
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn recycle_bin_roots() -> Vec<PathBuf> {
    home()
        .map(|h| vec![h.join(".local").join("share").join("Trash").join("files")])
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn browser_cache_roots() -> Vec<PathBuf> {
    opencleaner::discover_browser_caches()
        .into_iter()
        .map(|cache| cache.path)
        .collect()
}

// ---------------------------------------------------------------------------
// macOS
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn temp_roots() -> Vec<PathBuf> {
    opencleaner::platform::existing_temp_dirs()
}

#[cfg(target_os = "macos")]
fn app_cache_roots() -> Vec<PathBuf> {
    opencleaner::discover_app_caches()
        .into_iter()
        .map(|cache| cache.path)
        .collect()
}

#[cfg(target_os = "macos")]
fn thumbnail_cache_roots() -> Vec<PathBuf> {
    home()
        .map(|h| {
            vec![
                h.join("Library")
                    .join("Caches")
                    .join("com.apple.QuickLook.thumbnailcache"),
                h.join("Library")
                    .join("Caches")
                    .join("com.apple.IconServices"),
            ]
        })
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn recycle_bin_roots() -> Vec<PathBuf> {
    home().map(|h| vec![h.join(".Trash")]).unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn browser_cache_roots() -> Vec<PathBuf> {
    opencleaner::discover_browser_caches()
        .into_iter()
        .map(|cache| cache.path)
        .collect()
}

// ---------------------------------------------------------------------------
// Android / iOS: sandboxed. No directly accessible system or app cache roots.
// ---------------------------------------------------------------------------

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn temp_roots() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn app_cache_roots() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn thumbnail_cache_roots() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn recycle_bin_roots() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn browser_cache_roots() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_has_a_stable_id() {
        for cat in CleanCategoryId::ALL {
            let _ = cat.id();
            let _ = cat.title();
            let _ = cat.description();
            let _ = cat.safety_note();
        }
    }

    #[test]
    fn roots_are_filtered_to_existing_directories() {
        for cat in CleanCategoryId::ALL {
            for root in category_roots(cat) {
                assert!(root.is_dir(), "{:?} should be an existing directory", root);
            }
        }
    }
}
