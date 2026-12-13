//! Duplicate-file discovery: group by size first (cheap), then hash only
//! same-size candidates with SHA-256. Read-only.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};
use tuneup_core::{DuplicateGroup, DuplicateScan};

/// Safety limit for a single scan.
const MAX_ENTRIES: u64 = 500_000;

/// Find identical files under `root`. Blocking; call from a worker thread.
pub fn find_duplicates(root: &Path, cancel: &AtomicBool) -> DuplicateScan {
    let mut scan = DuplicateScan {
        root: root.to_path_buf(),
        ..Default::default()
    };

    // Pass 1: group file paths by size.
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut entries: u64 = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            scan.incomplete = true;
            break;
        }
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read {
            entries += 1;
            if entries % 512 == 0 && (cancel.load(Ordering::Relaxed) || entries > MAX_ENTRIES) {
                scan.incomplete = true;
                break;
            }
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.is_dir() => stack.push(path),
                Ok(m) if m.is_file() => {
                    scan.files_scanned += 1;
                    by_size.entry(m.len()).or_default().push(path);
                }
                _ => {} // symlinks/special files skipped
            }
        }
        if scan.incomplete {
            break;
        }
    }

    // Pass 2: hash same-size candidates and group by (size, hash).
    let mut by_hash: HashMap<(u64, String), Vec<PathBuf>> = HashMap::new();
    for (size, paths) in by_size {
        if paths.len() < 2 {
            continue;
        }
        for path in paths {
            if cancel.load(Ordering::Relaxed) {
                scan.incomplete = true;
                break;
            }
            if let Some(hash) = sha256_hex(&path) {
                by_hash.entry((size, hash)).or_default().push(path);
            }
        }
        if scan.incomplete {
            break;
        }
    }

    let mut groups: Vec<DuplicateGroup> = Vec::new();
    for ((size, hash), mut paths) in by_hash {
        if paths.len() < 2 {
            continue;
        }
        // Keeper first: shortest path (fewest characters), then lexical.
        paths.sort_by(|a, b| {
            a.to_string_lossy()
                .len()
                .cmp(&b.to_string_lossy().len())
                .then_with(|| a.cmp(b))
        });
        groups.push(DuplicateGroup {
            size_bytes: size,
            hash,
            files: paths,
        });
    }
    groups.sort_by(|a, b| {
        b.reclaimable_bytes()
            .cmp(&a.reclaimable_bytes())
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });
    scan.groups = groups;
    scan
}

fn sha256_hex(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tuneup-duplicates-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::create_dir_all(dir.join("b").join("deep")).unwrap();
        dir
    }

    #[test]
    fn finds_identical_content_and_ignores_same_size_different_content() {
        let root = scratch("basic");
        std::fs::write(root.join("a").join("x.bin"), b"hello").unwrap();
        std::fs::write(root.join("b").join("deep").join("y.bin"), b"hello").unwrap();
        std::fs::write(root.join("a").join("z.bin"), b"world").unwrap();
        std::fs::write(root.join("unique.bin"), b"unique size!").unwrap();

        let scan = find_duplicates(&root, &AtomicBool::new(false));
        assert_eq!(scan.files_scanned, 4);
        assert_eq!(scan.groups.len(), 1, "groups: {:?}", scan.groups);
        let group = &scan.groups[0];
        assert_eq!(group.size_bytes, 5);
        assert_eq!(group.files.len(), 2);
        // Keeper is the shorter path.
        assert!(group.files[0].ends_with("x.bin"));
        assert_eq!(group.copies(), 1);
        assert_eq!(group.reclaimable_bytes(), 5);
        // SHA-256 of "hello".
        assert_eq!(
            group.hash,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn empty_files_group_together() {
        let root = scratch("empty");
        std::fs::write(root.join("a").join("e1"), b"").unwrap();
        std::fs::write(root.join("b").join("e2"), b"").unwrap();

        let scan = find_duplicates(&root, &AtomicBool::new(false));
        assert_eq!(scan.groups.len(), 1);
        assert_eq!(scan.groups[0].size_bytes, 0);
        assert_eq!(scan.groups[0].copies(), 1);

        std::fs::remove_dir_all(&root).unwrap();
    }
}
