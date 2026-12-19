//! The Screenshots folder as the tab sees it: which files count, newest
//! first, the one-time merge of Mullion's old captures folder, and the
//! time window a clipboard entry and its saved file fall within.

// Callers arrive with the gallery (plan Task 4), which narrows this to
// non-Windows builds as paths.rs does.
#![allow(dead_code)]

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::SystemTime;

/// One screenshot file.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub path: PathBuf,
    pub modified: SystemTime,
    pub size: u64,
}

/// How far apart a clipboard entry's copy time and its file's modified
/// time may be (seconds) for a removal to decode the file to compare.
const MATCH_WINDOW_SECS: u64 = 120;

/// PNG or JPEG by extension, any case, with a name before the dot.
pub fn is_shot_name(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    !stem.is_empty() && ["png", "jpg", "jpeg"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

/// Every screenshot in `dirs`, newest first. A folder named twice is read
/// once; one that can't be read is skipped.
pub fn list_shots(dirs: &[PathBuf]) -> Vec<Shot> {
    let mut seen = HashSet::new();
    let mut shots = Vec::new();
    for dir in dirs {
        if !seen.insert(std::fs::canonicalize(dir).unwrap_or_else(|_| dir.clone())) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() || !is_shot_name(&entry.file_name().to_string_lossy()) {
                continue;
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            shots.push(Shot { path: entry.path(), modified, size: meta.len() });
        }
    }
    shots.sort_by_key(|s| std::cmp::Reverse(s.modified));
    shots
}

/// Which of the old captures folder's files move, and to what name:
/// only `mullion-capture-*.png`, and never onto a name in `existing` or
/// one an earlier move took (` (2)`, ` (3)`... before `.png`).
pub fn merge_plan(old: &[String], existing: &HashSet<String>) -> Vec<(String, String)> {
    let mut taken = existing.clone();
    let mut plan = Vec::new();
    for name in old {
        let Some(stem) = name.strip_prefix("mullion-capture-").and_then(|_| name.strip_suffix(".png")) else {
            continue;
        };
        let target = std::iter::once(name.clone())
            .chain((2..).map(|n| format!("{stem} ({n}).png")))
            .find(|candidate| !taken.contains(candidate))
            .expect("the counter is unbounded");
        taken.insert(target.clone());
        plan.push((name.clone(), target));
    }
    plan
}

/// Whether a file modified at `modified` could be the saved copy of an
/// entry copied at `copied_at_secs` (Unix seconds).
pub fn within_window(modified: SystemTime, copied_at_secs: u64) -> bool {
    let modified = modified.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
    modified.abs_diff(copied_at_secs) <= MATCH_WINDOW_SECS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mullion-folder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(dir: &std::path::Path, name: &str, secs: u64) {
        let file = std::fs::File::create(dir.join(name)).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
    }

    fn names(shots: &[Shot]) -> Vec<String> {
        shots.iter().map(|s| s.path.file_name().unwrap().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn lists_only_images_any_case() {
        for n in ["a.png", "B.PNG", "c.jpg", "d.JpEg"] {
            assert!(is_shot_name(n), "{n}");
        }
        for n in ["desktop.ini", "e.gif", "png", ".png"] {
            assert!(!is_shot_name(n), "{n}");
        }
    }

    #[test]
    fn lists_newest_first_across_folders_once() {
        let dir = temp_dir("list");
        touch(&dir, "old.png", 1_000);
        touch(&dir, "new.png", 1_010);
        touch(&dir, "notes.txt", 1_020);
        touch(&dir, "desktop.ini", 1_030);
        let shots = list_shots(&[dir.clone(), dir.clone(), dir.join("missing")]);
        assert_eq!(names(&shots), ["new.png", "old.png"]);
    }

    #[test]
    fn merge_moves_only_captures_and_never_clobbers() {
        let old = ["mullion-capture-1.png", "mullion-capture-2.png", "notes.txt"].map(String::from);
        let existing = HashSet::from(["mullion-capture-1.png".to_string(), "mullion-capture-1 (2).png".to_string()]);
        assert_eq!(
            merge_plan(&old, &existing),
            [
                ("mullion-capture-1.png".to_string(), "mullion-capture-1 (3).png".to_string()),
                ("mullion-capture-2.png".to_string(), "mullion-capture-2.png".to_string()),
            ]
        );
    }

    #[test]
    fn merge_twice_moves_nothing_the_second_time() {
        assert!(merge_plan(&[], &HashSet::from(["mullion-capture-1.png".to_string()])).is_empty());
    }

    #[test]
    fn match_window_is_two_minutes_either_way() {
        let t = UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert!(within_window(t, 1_000_120) && within_window(t, 999_880));
        assert!(!within_window(t, 1_000_121) && !within_window(t, 999_879));
    }
}
