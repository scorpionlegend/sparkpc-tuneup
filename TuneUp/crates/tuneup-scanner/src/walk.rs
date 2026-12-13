//! Read-only directory measurement with hard limits. Never follows symlinks,
//! never modifies anything.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct WalkLimits {
    pub max_entries: u64,
    pub max_duration: Duration,
}

impl Default for WalkLimits {
    fn default() -> Self {
        Self { max_entries: 300_000, max_duration: Duration::from_secs(8) }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DirMeasure {
    pub bytes: u64,
    pub files: u64,
    /// Entries that could not be read (permissions, files in use).
    pub unreadable: u64,
    /// True if a limit was hit or the scan was cancelled; `bytes` is then a lower bound.
    pub incomplete: bool,
}

pub fn measure_dir(root: &Path, limits: WalkLimits, cancel: &AtomicBool) -> DirMeasure {
    let started = Instant::now();
    let mut out = DirMeasure::default();
    let mut entries = 0u64;
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(read) = fs::read_dir(&dir) else {
            out.unreadable += 1;
            continue;
        };
        for entry in read {
            entries += 1;
            if entries % 512 == 0
                && (cancel.load(Ordering::Relaxed) || started.elapsed() > limits.max_duration)
            {
                out.incomplete = true;
                return out;
            }
            if entries > limits.max_entries {
                out.incomplete = true;
                return out;
            }
            let Ok(entry) = entry else {
                out.unreadable += 1;
                continue;
            };
            match fs::symlink_metadata(entry.path()) {
                Ok(m) if m.is_dir() => stack.push(entry.path()),
                Ok(m) if m.is_file() => {
                    out.bytes += m.len();
                    out.files += 1;
                }
                Ok(_) => {}
                Err(_) => out.unreadable += 1,
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("tuneup-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("sub")).unwrap();
        p
    }

    #[test]
    fn sums_nested_files() {
        let root = scratch("sum");
        fs::write(root.join("a.bin"), vec![0u8; 100]).unwrap();
        fs::write(root.join("sub").join("b.bin"), vec![0u8; 50]).unwrap();
        let m = measure_dir(&root, WalkLimits::default(), &AtomicBool::new(false));
        assert_eq!((m.bytes, m.files, m.incomplete), (150, 2, false));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn entry_limit_marks_incomplete() {
        let root = scratch("limit");
        for i in 0..10 {
            fs::write(root.join(format!("{i}.bin")), [0u8; 1]).unwrap();
        }
        let limits = WalkLimits { max_entries: 3, ..Default::default() };
        let m = measure_dir(&root, limits, &AtomicBool::new(false));
        assert!(m.incomplete);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_dir_is_unreadable_not_a_panic() {
        let m = measure_dir(Path::new("definitely/not/here"), WalkLimits::default(), &AtomicBool::new(false));
        assert_eq!((m.bytes, m.unreadable), (0, 1));
    }
}
