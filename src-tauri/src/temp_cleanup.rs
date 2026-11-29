//! Sweep orphaned `v2t-work-*` / `v2t-subs-*` directories from the system temp dir.
//!
//! `pipeline::prepare_media_audio` creates `temp_dir().join("v2t-work-{nanos}")`
//! per call; acquire→transcribe holds it until the job finishes. Hard kills,
//! panics, Stop without discard, and older builds with `delete_audio_after =
//! false` left directories behind. This module scans on app startup and removes
//! anything older than `max_age` (default: 2 hours).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::queue_persist;

const WORK_DIR_PREFIXES: &[&str] = &["v2t-work-", "v2t-subs-"];

/// Default orphan age before startup sweep removes a temp work dir.
pub const DEFAULT_MAX_AGE: Duration = Duration::from_secs(2 * 3600);

#[derive(Debug, Default, Clone)]
pub struct CleanupReport {
    pub removed: u32,
    pub bytes_freed: u64,
    pub errors: u32,
    pub skipped_protected: u32,
}

/// The startup sweep in two steps: what to keep is read at once, before the UI
/// can save the queue again; the deletion may then run off the main thread.
pub struct StartupCleanup {
    root: PathBuf,
    protect: Vec<PathBuf>,
}

/// `app_data` is the folder of the queue database, `None` if it is unknown.
pub fn prepare_startup_cleanup(app_data: Option<&Path>, root: PathBuf) -> StartupCleanup {
    let protect = app_data
        .and_then(|dir| {
            let db = queue_persist::db_path(dir);
            if !db.exists() {
                return None;
            }
            let conn = queue_persist::open_db(&db).ok()?;
            queue_persist::listed_work_dirs(&conn).ok()
        })
        .unwrap_or_default();
    StartupCleanup { root, protect }
}

impl StartupCleanup {
    /// Remove orphaned v2t temp directories older than [`DEFAULT_MAX_AGE`].
    pub fn run(&self, now: SystemTime) -> CleanupReport {
        run_cleanup_at(DEFAULT_MAX_AGE, now, &self.root, &self.protect)
    }
}

/// Testable core: cleanup against an explicit `now` and `root`.
pub(crate) fn run_cleanup_at(
    max_age: Duration,
    now: SystemTime,
    root: &Path,
    protect: &[PathBuf],
) -> CleanupReport {
    let mut report = CleanupReport::default();
    let protect_set: HashSet<PathBuf> = protect
        .iter()
        .filter_map(|p| p.canonicalize().ok().or_else(|| Some(p.clone())))
        .collect();
    let entries = match std::fs::read_dir(root) {
        Ok(e) => e,
        Err(_) => return report,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !WORK_DIR_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            continue;
        }
        let canon = path.canonicalize().unwrap_or_else(|_| path.clone());
        if protect_set.contains(&canon) || protect_set.contains(&path) {
            report.skipped_protected = report.skipped_protected.saturating_add(1);
            continue;
        }
        let modified = match entry.metadata().and_then(|m| m.modified()) {
            Ok(t) => t,
            Err(_) => continue,
        };
        let age = match now.duration_since(modified) {
            Ok(d) => d,
            Err(_) => continue, // mtime in the future; skip
        };
        if age < max_age {
            continue;
        }
        let size = dir_size(&path);
        match std::fs::remove_dir_all(&path) {
            Ok(()) => {
                report.removed = report.removed.saturating_add(1);
                report.bytes_freed = report.bytes_freed.saturating_add(size);
            }
            Err(_) => report.errors = report.errors.saturating_add(1),
        }
    }
    report
}

fn dir_size(p: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(rd) = std::fs::read_dir(p) else {
        return 0;
    };
    for e in rd.flatten() {
        let path = e.path();
        if path.is_dir() {
            total = total.saturating_add(dir_size(&path));
        } else if let Ok(md) = e.metadata() {
            total = total.saturating_add(md.len());
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fresh_dir() -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("v2t-cleanup-test-{nanos}"));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn removes_old_work_dirs_only() {
        let root = fresh_dir();
        let work_a = root.join("v2t-work-aaa");
        let work_b = root.join("v2t-work-bbb");
        let subs = root.join("v2t-subs-ccc");
        let other = root.join("not-ours-ccc");
        let work_file = root.join("v2t-work-not-a-dir.txt");
        fs::create_dir_all(&work_a).unwrap();
        fs::create_dir_all(&work_b).unwrap();
        fs::create_dir_all(&subs).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(work_a.join("payload.bin"), vec![0u8; 4096]).unwrap();
        fs::write(work_b.join("payload.bin"), vec![0u8; 8192]).unwrap();
        fs::write(subs.join("payload.bin"), vec![0u8; 2048]).unwrap();
        fs::write(other.join("payload.bin"), vec![0u8; 1024]).unwrap();
        fs::write(&work_file, b"unrelated").unwrap();

        // Force "now" 48h in the future → all dirs appear ancient.
        let future = SystemTime::now() + Duration::from_secs(48 * 3600);
        let report = run_cleanup_at(Duration::from_secs(2 * 3600), future, &root, &[]);

        assert_eq!(report.removed, 3);
        assert!(report.bytes_freed >= 4096 + 8192 + 2048);
        assert_eq!(report.errors, 0);
        assert!(!work_a.exists());
        assert!(!work_b.exists());
        assert!(!subs.exists());
        assert!(other.exists(), "non-prefixed dirs should be untouched");
        assert!(work_file.exists(), "regular files should be untouched");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn keeps_fresh_work_dirs() {
        let root = fresh_dir();
        let work = root.join("v2t-work-fresh");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("data"), vec![0u8; 100]).unwrap();

        let report = run_cleanup_at(Duration::from_secs(2 * 3600), SystemTime::now(), &root, &[]);

        assert_eq!(report.removed, 0);
        assert!(work.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn protects_listed_work_dirs() {
        let root = fresh_dir();
        let keep = root.join("v2t-work-keep");
        let drop = root.join("v2t-work-drop");
        fs::create_dir_all(&keep).unwrap();
        fs::create_dir_all(&drop).unwrap();
        fs::write(keep.join("a"), b"1").unwrap();
        fs::write(drop.join("b"), b"2").unwrap();

        let future = SystemTime::now() + Duration::from_secs(48 * 3600);
        let report = run_cleanup_at(
            Duration::from_secs(2 * 3600),
            future,
            &root,
            &[keep.clone()],
        );

        assert_eq!(report.removed, 1);
        assert_eq!(report.skipped_protected, 1);
        assert!(keep.exists());
        assert!(!drop.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_root_returns_empty_report() {
        let nonexistent = std::env::temp_dir().join("v2t-cleanup-does-not-exist-xyz");
        let report = run_cleanup_at(
            Duration::from_secs(60),
            SystemTime::now(),
            &nonexistent,
            &[],
        );
        assert_eq!(report.removed, 0);
        assert_eq!(report.errors, 0);
    }
}
