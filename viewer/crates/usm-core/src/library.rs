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
        self.initialized = true;
        self.last_version = version.map(String::from);
        s
    }

    /// "New" badge: appeared (or changed) in the current game version after
    /// the baseline scan.
    pub fn is_new(&self, rel: &str) -> bool {
        let Some(e) = self.entries.get(rel) else { return false };
        let cur = self.last_version.as_deref();
        (!e.baseline && e.first_seen_version.as_deref() == cur) || (e.changed_version.is_some() && e.changed_version.as_deref() == cur)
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
}
