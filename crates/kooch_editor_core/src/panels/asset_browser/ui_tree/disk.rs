//! Notices files the catalog does not list: code, notes, folders. A walk of a project on a FUSE
//! mount takes 10 to 25 ms, so all but the first run on a thread (#2099).

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Seconds between walks.
const RESCAN: f64 = 1.0;

/// The disk as last walked.
#[derive(Clone)]
pub(super) struct Disk {
    /// Every path under the roots.
    pub hash: u64,
    /// The roots `hash` is of.
    roots: u64,
    /// When the last walk was asked for.
    at: f64,
    /// Where the walk under way leaves its hash.
    found: Option<Arc<OnceLock<u64>>>,
}

impl Disk {
    /// `last` with what its walk found, and the next walk asked for when due.
    pub fn read(last: Option<&Self>, roots: &[(&str, &Path, bool)], now: f64) -> Self {
        let mut hasher = DefaultHasher::new();
        for (_, root, _) in roots {
            root.hash(&mut hasher);
        }
        let named = hasher.finish();
        let paths = || {
            roots
                .iter()
                .map(|(_, root, _)| root.to_path_buf())
                .collect()
        };
        let Some(mut disk) = last.filter(|last| last.roots == named).cloned() else {
            return Self {
                hash: walked(paths()),
                roots: named,
                at: now,
                found: None,
            };
        };
        if let Some(hash) = disk.found.as_ref().and_then(|found| found.get().copied()) {
            disk.hash = hash;
            disk.found = None;
        }
        if disk.found.is_none() && now - disk.at >= RESCAN {
            disk.at = now;
            disk.found = walk_later(paths());
        }
        disk
    }
}

/// Walks on a thread of its own; `None` when there is none to be had, and the next second asks again.
fn walk_later(roots: Vec<PathBuf>) -> Option<Arc<OnceLock<u64>>> {
    let found = Arc::new(OnceLock::new());
    let slot = Arc::clone(&found);
    std::thread::Builder::new()
        .name("asset browser walk".to_owned())
        .spawn(move || slot.set(walked(roots)))
        .ok()
        .map(|_| found)
}

fn walked(roots: Vec<PathBuf>) -> u64 {
    fn walk(dir: &Path, hasher: &mut impl Hasher) {
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        // The entry's own type: asking for the path's costs a `stat` per file.
        let mut entries: Vec<_> = read
            .flatten()
            .map(|entry| (entry.path(), entry.file_type().is_ok_and(|t| t.is_dir())))
            .collect();
        entries.sort_unstable();
        for (path, folder) in entries {
            path.hash(hasher);
            let name = path.file_name().map(|name| name.to_string_lossy());
            let skipped = name.is_some_and(|name| name == "target" || name.starts_with('.'));
            if folder && !skipped {
                walk(&path, hasher);
            }
        }
    }
    let mut hasher = DefaultHasher::new();
    for root in roots {
        walk(&root, &mut hasher);
    }
    hasher.finish()
}
