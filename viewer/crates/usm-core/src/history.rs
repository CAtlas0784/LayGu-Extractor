//! Per-file release history of a game's videos (`hkrpg_history.json` from
//! hoyo-files): which version each USM first shipped in and which later
//! versions replaced it. The game itself keeps no such record, so this is the
//! one place the viewer leans on an outside source for version labels.

use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
struct Rev {
    version: String,
    #[serde(default)]
    size: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
struct Entry {
    #[serde(default)]
    versions: Vec<Rev>,
}

/// Version facts for one local file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dated {
    /// First release, "4.6".
    pub first: String,
    /// Later release whose copy matches the local file, if not the first.
    pub changed: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct History {
    /// lowercase path relative to the `*_Data` dir -> revisions, oldest first
    files: HashMap<String, Vec<Rev>>,
}

/// "4.6.0" -> "4.6" (the form the library and UI use).
fn short(v: &str) -> String {
    let mut it = v.split('.');
    match (it.next(), it.next()) {
        (Some(a), Some(b)) => format!("{a}.{b}"),
        _ => v.to_string(),
    }
}

fn version_key(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

impl History {
    /// Parse a history file; `None` if it is missing or not in the expected shape.
    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Option<Self> {
        let raw: HashMap<String, Entry> = serde_json::from_str(text).ok()?;
        let mut files = HashMap::new();
        for (path, mut e) in raw {
            if e.versions.is_empty() {
                continue;
            }
            e.versions.sort_by_key(|r| version_key(&r.version));
            // keys look like "StarRail_Data/StreamingAssets/Video/Windows/x.usm"
            let rel = path.split_once("_Data/").map(|(_, r)| r).unwrap_or(&path).to_ascii_lowercase();
            files.insert(rel, e.versions);
        }
        Some(Self { files })
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Date a local file by its path (relative to `*_Data`) and size.
    pub fn date(&self, rel: &str, size: u64) -> Option<Dated> {
        let rel = rel.to_ascii_lowercase();
        // a patch may keep its copy in Persistent/ while the history lists StreamingAssets/
        let revs = self.files.get(&rel).or_else(|| self.files.get(&rel.replacen("persistent/", "streamingassets/", 1)))?;
        let first = short(&revs.first()?.version);
        // the newest revision with the same size is the copy installed here
        let changed = revs
            .iter()
            .skip(1)
            .rev()
            .find(|r| r.size == Some(size))
            .map(|r| short(&r.version))
            .filter(|v| *v != first);
        Some(Dated { first, changed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "StarRail_Data/StreamingAssets/Video/Windows/CS_A.usm": {"filename":"CS_A.usm","state":"AVAILABLE",
        "versions":[{"version":"4.5.0","size":20},{"version":"2.1.0","size":10}]},
      "StarRail_Data/StreamingAssets/Video/Windows/CS_B.usm": {"filename":"CS_B.usm","state":"AVAILABLE",
        "versions":[{"version":"4.6.0","size":5}]}
    }"#;

    #[test]
    fn dates_first_release_and_replacement() {
        let h = History::parse(SAMPLE).unwrap();
        assert_eq!(h.date("StreamingAssets/Video/Windows/cs_b.usm", 5), Some(Dated { first: "4.6".into(), changed: None }));
        // local copy is the 4.5 replacement of a 2.1 file
        assert_eq!(h.date("StreamingAssets/Video/Windows/CS_A.usm", 20), Some(Dated { first: "2.1".into(), changed: Some("4.5".into()) }));
        // local copy is still the original
        assert_eq!(h.date("StreamingAssets/Video/Windows/CS_A.usm", 10), Some(Dated { first: "2.1".into(), changed: None }));
        assert_eq!(h.date("StreamingAssets/Video/Windows/none.usm", 1), None);
    }
}
