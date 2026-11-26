//! Per-game library: remembers every video ever seen so each patch can be
//! diffed automatically ("new in 4.8", "changed in 4.8").

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::games::VideoFile;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Entry {
    pub size: u64,
    pub mtime: u64,
    /// Version the file first appeared in (None = present before tracking started
    /// and no better evidence).
    pub first_seen_version: Option<String>,
    pub first_seen_utc: u64,
    /// Version in which the file last changed (size/mtime differ).
    #[serde(default)]
    pub changed_version: Option<String>,
    /// Present at the very first scan (part of the baseline install).
    #[serde(default)]
    pub baseline: bool,
    /// Missing from the latest scan.
    #[serde(default)]
    pub removed: bool,
    /// Cached header facts (cleared when size/mtime change).
    #[serde(default)]
    pub info: Option<crate::usm::UsmInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Library {
    pub initialized: bool,
    pub last_version: Option<String>,
    pub entries: BTreeMap<String, Entry>,
    /// Revision of the baseline tagging rules applied to this library.
    #[serde(default)]
    pub tag_rev: u32,
}

/// Current baseline tagging rules (bump to re-run `infer_baseline`).
const TAG_REV: u32 = 2;
/// A gap this long between file timestamps separates two install/patch events.
const PATCH_GAP_NS: u64 = 3 * 24 * 3600 * 1_000_000_000;

/// `4.7.0` -> `4.7`; other shapes (`1.0.5`, `4.5`) stay as they are.
pub fn normalize_version(v: &str) -> String {
    let parts: Vec<&str> = v.trim().split('.').collect();
    if parts.len() == 3 && parts[2] == "0" {
        format!("{}.{}", parts[0], parts[1])
    } else {
        v.trim().to_string()
    }
}

/// Start of the most recent batch of files written after the bulk install,
/// found purely from local timestamps: the last gap of `PATCH_GAP_NS` or more
/// between sorted mtimes, as long as the batch after it is the minority
/// (otherwise it is the install itself, not a later patch).
pub fn latest_patch_cutoff(mtimes: &[u64]) -> Option<u64> {
    let mut m: Vec<u64> = mtimes.iter().copied().filter(|&t| t > 0).collect();
    if m.len() < 2 {
        return None;
    }
    m.sort_unstable();
    (1..m.len())
        .rev()
        .find(|&i| m[i] - m[i - 1] >= PATCH_GAP_NS && (m.len() - i) * 100 / m.len() <= 40)
        .map(|i| m[i])
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdateSummary {
    pub total: usize,
    pub new: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    pub version: Option<String>,
    pub version_changed: bool,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Library {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    /// Merge a fresh scan. `known_version(stem)` gives external evidence of the
    /// version a file shipped in (e.g. the keys_latest table for HSR).
    pub fn update(
        &mut self,
        files: &[VideoFile],
        version: Option<&str>,
        known_version: &dyn Fn(&str) -> Option<String>,
    ) -> UpdateSummary {
        let normalized = version.map(normalize_version);
        let version = normalized.as_deref();
        let known_version = |stem: &str| known_version(stem).map(|v| normalize_version(&v));
        let mut s = UpdateSummary { total: files.len(), version: version.map(String::from), ..Default::default() };
        s.version_changed = self.initialized && self.last_version.as_deref() != version;
        let first_scan = !self.initialized;
        let mut seen = std::collections::HashSet::new();
        for f in files {
            seen.insert(f.rel.clone());
            match self.entries.get_mut(&f.rel) {
                None => {
                    let entry = if first_scan {
                        Entry {
                            size: f.size,
                            mtime: f.mtime,
                            first_seen_version: known_version(&f.stem),
                            first_seen_utc: now(),
                            changed_version: None,
                            baseline: true,
                            removed: false,
                            info: None,
                        }
                    } else {
                        s.new.push(f.rel.clone());
                        Entry {
                            size: f.size,
                            mtime: f.mtime,
                            first_seen_version: version.map(String::from).or_else(|| known_version(&f.stem)),
                            first_seen_utc: now(),
                            changed_version: None,
                            baseline: false,
                            removed: false,
                            info: None,
                        }
                    };
                    self.entries.insert(f.rel.clone(), entry);
                }
                Some(e) => {
                    if e.removed {
                        e.removed = false;
                    }
                    if e.size != f.size || e.mtime != f.mtime {
                        e.size = f.size;
                        e.mtime = f.mtime;
                        e.changed_version = version.map(String::from);
                        e.info = None;
                        s.changed.push(f.rel.clone());
                    }
                    if e.first_seen_version.is_none() {
                        e.first_seen_version = known_version(&f.stem);
                    }
                }
            }
        }
        for (rel, e) in self.entries.iter_mut() {
            if !seen.contains(rel) && !e.removed {
                e.removed = true;
                s.removed.push(rel.clone());
            }
        }
        if self.tag_rev < TAG_REV {
            self.infer_baseline(files, version, &known_version);
            self.tag_rev = TAG_REV;
        }
        self.initialized = true;
        self.last_version = version.map(String::from);
        s
    }

    /// Date the files that were already installed before tracking started,
    /// using only local evidence. Files written in the most recent batch after
    /// the bulk install arrived with the latest patch, i.e. the current game
    /// version: an older known file is marked as updated in it, an unknown
    /// file as new in it. Earlier files keep `known_version` (or none).
    fn infer_baseline(&mut self, files: &[VideoFile], version: Option<&str>, known_version: &dyn Fn(&str) -> Option<String>) {
        let mtimes: Vec<u64> = files
            .iter()
            .filter(|f| self.entries.get(&f.rel).map(|e| e.baseline).unwrap_or(false))
            .map(|f| f.mtime)
            .collect();
        let cutoff = latest_patch_cutoff(&mtimes);
        for f in files {
            let Some(e) = self.entries.get_mut(&f.rel) else { continue };
            if !e.baseline {
                continue;
            }
            let known = known_version(&f.stem);
            match (cutoff, version) {
                (Some(c), Some(cur)) if f.mtime >= c => match known {
                    Some(k) if k != cur => {
                        e.first_seen_version = Some(k);
                        e.changed_version = Some(cur.to_string());
                    }
                    _ => {
                        e.first_seen_version = Some(cur.to_string());
                        e.changed_version = None;
                    }
                },
                _ => {
                    e.first_seen_version = known;
                }
            }
        }
    }

    /// "New" badge: first appeared in, or was changed by, the current version.
    pub fn is_new(&self, rel: &str) -> bool {
        let Some(e) = self.entries.get(rel) else { return false };
        let cur = self.last_version.as_deref();
        cur.is_some() && (e.first_seen_version.as_deref() == cur || e.changed_version.as_deref() == cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn vf(rel: &str, size: u64) -> VideoFile {
        VideoFile { rel: rel.into(), path: PathBuf::from(rel), stem: rel.into(), size, mtime: 1 }
    }

    #[test]
    fn baseline_then_patch() {
        let mut lib = Library::default();
        let s = lib.update(&[vf("a", 1), vf("b", 2)], Some("4.7"), &|_| None);
        assert!(s.new.is_empty());
        assert!(!lib.is_new("a"));
        let s = lib.update(&[vf("a", 1), vf("b", 3), vf("c", 4)], Some("4.8"), &|_| None);
        assert_eq!(s.new, vec!["c"]);
        assert_eq!(s.changed, vec!["b"]);
        assert!(s.version_changed);
        assert!(lib.is_new("c") && lib.is_new("b") && !lib.is_new("a"));
        let s = lib.update(&[vf("a", 1)], Some("4.8"), &|_| None);
        assert_eq!(s.removed.len(), 2);
    }

    const DAY: u64 = 24 * 3600 * 1_000_000_000;

    fn vft(rel: &str, day: u64) -> VideoFile {
        VideoFile { rel: rel.into(), path: PathBuf::from(rel), stem: rel.into(), size: 1, mtime: 1_000 * DAY + day * DAY }
    }

    #[test]
    fn cutoff_needs_a_minority_batch_after_a_gap() {
        let t = |d: u64| 1_000 * DAY + d * DAY;
        assert_eq!(latest_patch_cutoff(&[t(0), t(0), t(0), t(60)]), Some(t(60)));
        assert_eq!(latest_patch_cutoff(&[t(0), t(0), t(1), t(2)]), None); // no 3-day gap
        assert_eq!(latest_patch_cutoff(&[t(0), t(60), t(60), t(60)]), None); // batch is the majority
    }

    #[test]
    fn first_scan_dates_latest_patch_from_timestamps() {
        let mut lib = Library::default();
        let files = [vft("old_known", 0), vft("old_unknown", 0), vft("x1", 0), vft("upd", 60), vft("brand_new", 60)];
        let known = |s: &str| match s {
            "old_known" | "upd" => Some("4.5".to_string()),
            _ => None,
        };
        lib.update(&files, Some("4.7.0"), &known);
        let e = |r: &str| lib.entries[r].clone();
        assert_eq!(lib.last_version.as_deref(), Some("4.7"));
        assert_eq!(e("old_known").first_seen_version.as_deref(), Some("4.5"));
        assert_eq!(e("old_unknown").first_seen_version, None);
        assert_eq!(e("upd").first_seen_version.as_deref(), Some("4.5"));
        assert_eq!(e("upd").changed_version.as_deref(), Some("4.7"));
        assert_eq!(e("brand_new").first_seen_version.as_deref(), Some("4.7"));
        assert!(lib.is_new("upd") && lib.is_new("brand_new") && !lib.is_new("old_known"));
    }

    #[test]
    fn existing_library_is_retagged_once() {
        let mut lib = Library::default();
        let files = [vft("a", 0), vft("b", 0), vft("c", 0), vft("n", 60)];
        lib.update(&files, Some("4.7.0"), &|_| None);
        lib.tag_rev = 0; // simulate a library written by the previous rules
        lib.entries.get_mut("n").unwrap().first_seen_version = None;
        lib.update(&files, Some("4.7.0"), &|_| None);
        assert_eq!(lib.entries["n"].first_seen_version.as_deref(), Some("4.7"));
        assert_eq!(lib.tag_rev, TAG_REV);
    }
}
