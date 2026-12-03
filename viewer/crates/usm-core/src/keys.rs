//! HSR key resolution — port of `core/hsr_key_resolver.py` plus the legacy
//! candidate cascade of `UsmConverter.get_key_candidates_for_file`.
//!
//! Sources (priority order): runtime capture → external AES catalog →
//! user import → keys_latest → bundled → upstream hex legacy table.
//! Matching: exact stem, case-insensitive stem, then the `_f`/`_m` gender
//! variant expansion (legacy tables only). Never fuzzy.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::crypto::derive_video_aes_key;
use crate::games::GameId;

#[derive(Debug, Clone, Serialize)]
pub struct AesCandidate {
    #[serde(skip)]
    pub key: [u8; 16],
    pub source: String,
    pub detail: String,
    /// true = validated at import / game-derived; false = rejected; None = unknown.
    pub validated: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LegacyCandidate {
    #[serde(skip)]
    pub key: u64,
    pub source: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Resolution {
    pub aes: Vec<AesCandidate>,
    pub legacy: Vec<LegacyCandidate>,
    #[serde(skip)]
    pub audio_key: Option<u64>,
    pub audio_source: Option<String>,
}

impl Resolution {
    pub fn is_empty(&self) -> bool {
        self.aes.is_empty() && self.legacy.is_empty()
    }
    pub fn provenance(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for a in &self.aes {
            parts.push(format!("aes:{}{}", a.source, if a.detail.is_empty() { String::new() } else { format!("/{}", a.detail) }));
        }
        for l in &self.legacy {
            parts.push(format!("legacy:{}{}", l.source, if l.detail.is_empty() { String::new() } else { format!("/{}", l.detail) }));
        }
        if parts.is_empty() {
            "none".into()
        } else {
            parts.join("; ")
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UserEntry {
    pub kind: String,
    pub value: String,
    #[serde(default)]
    pub audio: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub validated: Option<bool>,
}

/// Where key files are looked up. Each dir may hold any subset of:
/// `usm_keys.json` (or `assets/usm_keys.json`), `keys_latest.json`,
/// `usm_aes_catalog.json` (or `assets/…`), `hkrpg_keys.json`,
/// `runtime_video_keys.jsonl` (or `output/videos/…`), `hsr-user-keys.json` (or `output/…`).
#[derive(Debug, Clone, Default)]
pub struct KeyStore {
    /// Keys are per game: the same file name can exist in several games.
    pub game: Option<GameId>,
    pub dirs: Vec<PathBuf>,
    by_path: HashMap<String, u64>,         // lc path below Video/HD, no .usm -> key
    bundled: HashMap<String, u64>,         // exact stem -> key
    bundled_lc: HashMap<String, u64>,      // lowercase stem -> key
    latest: HashMap<String, Vec<(String, u64)>>, // lowercase stem -> [(version, key)] newest first
    external_aes: HashMap<String, (String, Option<String>)>, // lc stem -> (aes hex, audio hex)
    external_detail: String,
    hex_legacy: HashMap<String, u64>,      // lc stem -> key (hkrpg_keys.json strings)
    runtime_aes: HashMap<String, [u8; 16]>,
    runtime_audio: HashMap<String, u64>,
    runtime_pairs: HashMap<String, (u64, u64)>,
    user: HashMap<String, UserEntry>,
    pub user_file: Option<PathBuf>,
}

fn first_existing(dirs: &[PathBuf], rels: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in dirs {
        for r in rels {
            let p = d.join(r);
            if p.is_file() {
                out.push(p);
                break;
            }
        }
    }
    out
}

fn read_json(p: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn as_u64(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64().or_else(|| n.as_i64().map(|i| i as u64)),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

pub fn version_sort_key(v: &str) -> Vec<u64> {
    v.replace('-', ".").split('.').map(|t| t.parse::<u64>().unwrap_or(0)).collect()
}

fn strip_gender(stem: &str) -> Option<&str> {
    let lc = stem.to_ascii_lowercase();
    if lc.ends_with("_f") || lc.ends_with("_m") {
        Some(&stem[..stem.len() - 2])
    } else {
        None
    }
}

impl KeyStore {
    pub fn load(game: GameId, dirs: Vec<PathBuf>) -> Self {
        let mut s = KeyStore { game: Some(game), dirs, ..Default::default() };
        s.reload();
        s
    }

    /// The online key tables of a game, as published by hoyo-files.
    pub fn catalog_files(game: GameId) -> Vec<String> {
        match game {
            GameId::NexusAnima | GameId::Hi3 => vec![],
            GameId::Zzz => vec!["nap_keys.json".into(), "nap_keys_by_path.json".into()],
            g => vec![format!("{}_keys.json", g.biz())],
        }
    }

    /// Keys of games other than HSR: the online tables plus the user's own.
    fn reload_catalog_only(&mut self, game: GameId) {
        let dirs = self.dirs.clone();
        for p in first_existing(&dirs, &[&format!("{}_keys_by_path.json", game.biz())]) {
            if let Some(Value::Object(m)) = read_json(&p).as_ref().and_then(|v| v.get("keys")) {
                for (k, v) in m {
                    if let Some(n) = v.as_str().and_then(|s| u64::from_str_radix(s, 16).ok()).filter(|n| *n != 0) {
                        self.by_path.entry(k.to_lowercase()).or_insert(n);
                    }
                }
            }
        }
        for p in first_existing(&dirs, &[&format!("{}_keys.json", game.biz())]) {
            if let Some(Value::Object(m)) = read_json(&p) {
                self.external_detail = "hoyofiles".into();
                self.ingest_catalog_keys(&m);
            }
        }
        self.load_user(&[&format!("{}-user-keys.json", game.slug())]);
    }

    pub fn reload(&mut self) {
        let dirs = self.dirs.clone();
        *self = KeyStore { game: self.game, dirs: dirs.clone(), ..Default::default() };
        if let Some(g) = self.game.filter(|g| *g != GameId::Hsr) {
            self.reload_catalog_only(g);
            return;
        }

        for p in first_existing(&dirs, &["usm_keys.json", "assets/usm_keys.json"]) {
            if let Some(Value::Object(m)) = read_json(&p) {
                for (k, v) in m {
                    if let Some(n) = as_u64(&v) {
                        self.bundled_lc.entry(k.to_lowercase()).or_insert(n);
                        self.bundled.entry(k).or_insert(n);
                    }
                }
            }
        }
        for p in first_existing(&dirs, &["keys_latest.json", "assets/keys_latest.json"]) {
            if let Some(v) = read_json(&p) {
                if let Some(Value::Object(km)) = v.pointer("/StarRail/KeyMap") {
                    for (ver, entries) in km {
                        if let Value::Object(e) = entries {
                            for (stem, val) in e {
                                if let Some(n) = as_u64(val) {
                                    self.latest.entry(stem.to_lowercase()).or_default().push((ver.clone(), n));
                                }
                            }
                        }
                    }
                }
            }
        }
        for list in self.latest.values_mut() {
            list.sort_by(|a, b| version_sort_key(&b.0).cmp(&version_sort_key(&a.0)));
        }
        for p in first_existing(&dirs, &["usm_aes_catalog.json", "assets/usm_aes_catalog.json"]) {
            if let Some(v) = read_json(&p) {
                if let Some(c) = v.pointer("/_provenance/source_commit").and_then(|c| c.as_str()) {
                    self.external_detail = format!("hoyofiles@{}", &c[..c.len().min(8)]);
                }
                if let Some(Value::Object(keys)) = v.get("keys") {
                    self.ingest_catalog_keys(keys);
                }
            }
        }
        // Raw upstream table (refreshed copy): stem -> "16hex" legacy, or {aes, audio}.
        for p in first_existing(&dirs, &["hkrpg_keys.json", "output/external-catalogs/hkrpg_keys.json"]) {
            if let Some(Value::Object(m)) = read_json(&p) {
                if self.external_detail.is_empty() {
                    self.external_detail = "hoyofiles".into();
                }
                self.ingest_catalog_keys(&m);
            }
        }
        for p in first_existing(&dirs, &["runtime_video_keys.jsonl", "output/videos/runtime_video_keys.jsonl"]) {
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            for line in text.lines() {
                let Ok(row) = serde_json::from_str::<Value>(line) else { continue };
                let ty = row.get("type").and_then(|t| t.as_str()).unwrap_or("");
                if ty != "video_aes_key" && ty != "video_aes_audio_key" {
                    continue;
                }
                let Some(path) = row.get("path").and_then(|p| p.as_str()) else { continue };
                let stem = stem_of(path).to_lowercase();
                if let Some(kh) = row.get("key_hex").and_then(|k| k.as_str()) {
                    if let Ok(b) = hex::decode(kh) {
                        if b.len() == 16 {
                            let mut k = [0u8; 16];
                            k.copy_from_slice(&b);
                            self.runtime_aes.insert(stem.clone(), k);
                            if let (Some(f), Some(s)) = (row.get("first").and_then(as_u64), row.get("second").and_then(as_u64)) {
                                let group = strip_gender(&stem).unwrap_or(&stem).to_string();
                                self.runtime_pairs.entry(group).or_insert((f, s));
                            }
                        }
                    }
                }
                if let Some(ah) = row.get("audio_key_hex").and_then(|k| k.as_str()) {
                    if let Ok(n) = u64::from_str_radix(ah, 16) {
                        self.runtime_audio.insert(stem.clone(), n);
                    }
                }
            }
        }
        self.load_user(&["hsr-user-keys.json", "output/hsr-user-keys.json"]);
    }

    fn load_user(&mut self, names: &[&str]) {
        let users = first_existing(&self.dirs, names);
        self.user_file = users.first().cloned();
        for p in users {
            if let Some(v) = read_json(&p) {
                if let Some(Value::Object(e)) = v.get("entries") {
                    for (k, val) in e {
                        if let Ok(entry) = serde_json::from_value::<UserEntry>(val.clone()) {
                            self.user.entry(k.to_lowercase()).or_insert(entry);
                        }
                    }
                }
            }
        }
    }

    fn ingest_catalog_keys(&mut self, keys: &serde_json::Map<String, Value>) {
        for (name, entry) in keys {
            let lc = name.to_lowercase();
            match entry {
                Value::Object(o) => {
                    if let Some(n) = o.get("mask").and_then(|m| m.as_str()).and_then(|m| u64::from_str_radix(m, 16).ok()).filter(|n| *n != 0) {
                        self.hex_legacy.entry(lc.clone()).or_insert(n);
                    }
                    if let Some(aes) = o.get("aes").and_then(|a| a.as_str()) {
                        if aes.len() == 32 && hex::decode(aes).is_ok() {
                            let audio = o.get("audio").and_then(|a| a.as_str()).map(|s| s.to_string());
                            self.external_aes.entry(lc).or_insert((aes.to_string(), audio));
                        }
                    }
                }
                Value::String(s) if s.len() == 16 => {
                    if let Ok(n) = u64::from_str_radix(s, 16) {
                        if n != 0 {
                            self.hex_legacy.entry(lc).or_insert(n);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Earliest keys_latest version listing this stem (evidence of when it shipped).
    pub fn first_version(&self, stem: &str) -> Option<String> {
        Self::legacy_lookup(&self.latest, stem).and_then(|l| l.last()).map(|(v, _)| v.clone())
    }

    pub fn counts(&self) -> KeyCounts {
        KeyCounts {
            bundled: self.bundled.len(),
            keys_latest: self.latest.len(),
            external_aes: self.external_aes.len(),
            external_legacy: self.hex_legacy.len(),
            runtime: self.runtime_aes.len(),
            user: self.user.len(),
        }
    }

    /// Legacy-table cascade (exact → case-insensitive → strip _f/_m → add _f/_m).
    fn legacy_lookup<'a, T>(lc_table: &'a HashMap<String, T>, stem: &str) -> Option<&'a T> {
        let lc = stem.to_lowercase();
        if let Some(v) = lc_table.get(&lc) {
            return Some(v);
        }
        if let Some(base) = strip_gender(&lc) {
            if let Some(v) = lc_table.get(base) {
                return Some(v);
            }
        }
        for suf in ["_f", "_m"] {
            if let Some(v) = lc_table.get(&format!("{lc}{suf}")) {
                return Some(v);
            }
        }
        None
    }

    /// Keys for a file; a key listed for its exact path beats one for its name.
    pub fn resolve_file(&self, path: &Path) -> Resolution {
        let full = path.to_string_lossy().replace('\\', "/");
        let mut r = self.resolve(stem_of(&full));
        if !self.by_path.is_empty() {
            let lc = full.to_lowercase();
            let rel = lc.split_once("/video/hd/").map_or(lc.as_str(), |(_, rel)| rel).trim_end_matches(".usm");
            if let Some(k) = self.by_path.get(rel) {
                r.legacy.retain(|l| l.key != *k);
                r.legacy.insert(0, LegacyCandidate { key: *k, source: "external_catalog".into(), detail: "/path".into() });
            }
        }
        r
    }

    pub fn resolve(&self, stem: &str) -> Resolution {
        let lc = stem.to_lowercase();
        let mut r = Resolution::default();

        // AES: exact/case-insensitive only (never gender cross-mapping, except
        // the game's own PBKDF2 derivation from a captured pair).
        if let Some(k) = self.runtime_aes.get(&lc) {
            r.aes.push(AesCandidate { key: *k, source: "runtime_capture".into(), detail: "captured from the running game".into(), validated: Some(true) });
        } else {
            let group = strip_gender(&lc).unwrap_or(&lc).to_string();
            if let Some((f, s)) = self.runtime_pairs.get(&group) {
                r.aes.push(AesCandidate { key: derive_video_aes_key(*f, *s, stem), source: "runtime_capture".into(), detail: "derived from captured input pair".into(), validated: Some(true) });
            }
        }
        if let Some((aes, _)) = self.external_aes.get(&lc) {
            if let Ok(b) = hex::decode(aes) {
                let mut k = [0u8; 16];
                k.copy_from_slice(&b);
                r.aes.push(AesCandidate { key: k, source: "external_catalog".into(), detail: self.external_detail.clone(), validated: None });
            }
        }
        if let Some(u) = self.user.get(&lc) {
            if u.kind == "aes" {
                if let Ok(b) = hex::decode(&u.value) {
                    if b.len() == 16 {
                        let mut k = [0u8; 16];
                        k.copy_from_slice(&b);
                        r.aes.push(AesCandidate { key: k, source: "user_import".into(), detail: u.detail.clone(), validated: u.validated });
                    }
                }
            } else if u.kind == "legacy" {
                if let Ok(n) = u.value.trim().parse::<u64>() {
                    r.legacy.push(LegacyCandidate { key: n, source: "user_import".into(), detail: u.detail.clone() });
                }
            }
        }
        // Legacy order mirrors the Python converter: keys_latest, then bundled,
        // then the upstream hex table. The decode probe picks among them.
        if let Some(list) = Self::legacy_lookup(&self.latest, stem) {
            for (ver, k) in list {
                r.legacy.push(LegacyCandidate { key: *k, source: "keys_latest".into(), detail: format!("@{ver}") });
            }
        }
        if let Some(k) = self.bundled.get(stem).or_else(|| Self::legacy_lookup(&self.bundled_lc, stem)) {
            r.legacy.push(LegacyCandidate { key: *k, source: "bundled".into(), detail: String::new() });
        }
        // the _f/_m fallback is an HSR naming habit; elsewhere names match exactly
        let hex_key = if self.game == Some(GameId::Hsr) { Self::legacy_lookup(&self.hex_legacy, stem) } else { self.hex_legacy.get(&lc) };
        if let Some(k) = hex_key {
            r.legacy.push(LegacyCandidate { key: *k, source: "external_catalog".into(), detail: self.external_detail.clone() });
        }
        // de-duplicate by value keeping first (highest priority)
        let mut seen = std::collections::HashSet::new();
        r.aes.retain(|a| seen.insert(a.key));
        let mut seen = std::collections::HashSet::new();
        r.legacy.retain(|l| seen.insert(l.key));

        // HCA audio key: runtime → external audio → user legacy_audio → first legacy key
        if let Some(a) = self.runtime_audio.get(&lc) {
            r.audio_key = Some(*a);
            r.audio_source = Some("runtime_capture".into());
        } else if let Some(n) = self.external_aes.get(&lc).and_then(|(_, a)| a.as_ref()).and_then(|a| u64::from_str_radix(a, 16).ok()) {
            r.audio_key = Some(n);
            r.audio_source = Some("external_catalog".into());
        } else if let Some(n) = self.user.get(&lc).filter(|u| u.kind == "legacy_audio").and_then(|u| u64::from_str_radix(&u.value, 16).ok()) {
            r.audio_key = Some(n);
            r.audio_source = Some("user_import".into());
        }
        r
    }

    /// Import a community key file into the user store. Returns (accepted, offered).
    pub fn import_user_keys(&mut self, src: &Path, store: &Path) -> anyhow::Result<(usize, usize)> {
        let data = read_json(src).ok_or_else(|| anyhow::anyhow!("not valid JSON"))?;
        let mut entries: Vec<(String, UserEntry)> = Vec::new();
        let mk = |kind: &str, value: String, audio: String, detail: &str| UserEntry { kind: kind.into(), value, audio, detail: detail.into(), validated: None };
        if let Some(Value::Object(km)) = data.pointer("/StarRail/KeyMap") {
            for (ver, t) in km {
                if let Value::Object(t) = t {
                    for (stem, v) in t {
                        if let Some(n) = as_u64(v) {
                            entries.push((stem.clone(), mk("legacy", n.to_string(), String::new(), &format!("imported@{ver}"))));
                        }
                    }
                }
            }
        } else if let Value::Object(m) = &data {
            let table = match m.get("keys") {
                Some(Value::Object(k)) if m.contains_key("_provenance") => k.clone(),
                _ => m.clone(),
            };
            for (name, v) in table {
                let stem = stem_of(&name.replace('\\', "/")).to_string();
                match v {
                    Value::Object(o) => {
                        if let Some(aes) = o.get("aes").and_then(|a| a.as_str()) {
                            let audio = o.get("audio").and_then(|a| a.as_str()).unwrap_or("").to_string();
                            entries.push((stem, mk("aes", aes.into(), audio, "user import")));
                        }
                    }
                    Value::String(s) if s.len() == 32 => entries.push((stem, mk("aes", s, String::new(), "user import"))),
                    Value::String(s) if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) => entries.push((stem, mk("legacy", s, String::new(), "user import"))),
                    Value::Number(n) => {
                        if let Some(n) = n.as_u64() {
                            entries.push((stem, mk("legacy", n.to_string(), String::new(), "user import")))
                        }
                    }
                    Value::String(s) if s.contains(':') => {
                        let (dec, aes) = s.split_once(':').unwrap();
                        entries.push((stem, mk("aes", aes.trim().into(), String::new(), &format!("legacy {}", dec.trim()))));
                    }
                    _ => {}
                }
            }
        }
        let offered = entries.len();
        let mut stored: serde_json::Map<String, Value> = read_json(store)
            .and_then(|v| v.get("entries").cloned())
            .and_then(|v| if let Value::Object(m) = v { Some(m) } else { None })
            .unwrap_or_default();
        let mut accepted = 0;
        for (stem, e) in entries {
            let ok = (e.kind == "aes" && e.value.len() == 32 && hex::decode(&e.value).is_ok())
                || (e.kind == "legacy" && e.value.parse::<u64>().is_ok());
            if !ok {
                continue;
            }
            let mut v = serde_json::to_value(&e)?;
            v["source_file"] = Value::String(src.display().to_string());
            stored.insert(stem.to_lowercase(), v);
            accepted += 1;
        }
        if let Some(parent) = store.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(store, serde_json::to_string_pretty(&serde_json::json!({ "entries": stored }))?)?;
        self.reload();
        Ok((accepted, offered))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct KeyCounts {
    pub bundled: usize,
    pub keys_latest: usize,
    pub external_aes: usize,
    pub external_legacy: usize,
    pub runtime: usize,
    pub user: usize,
}

pub fn stem_of(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems() {
        assert_eq!(stem_of("a/b/CS_X.usm"), "CS_X");
        assert_eq!(stem_of("C:\\x\\Y.Z.usm"), "Y.Z");
    }

    #[test]
    fn gender_cascade() {
        let mut t = HashMap::new();
        t.insert("cs_a_f".to_string(), 5u64);
        assert_eq!(KeyStore::legacy_lookup(&t, "CS_A"), Some(&5));
        assert_eq!(KeyStore::legacy_lookup(&t, "CS_A_F"), Some(&5));
        let mut t2 = HashMap::new();
        t2.insert("cs_b".to_string(), 7u64);
        assert_eq!(KeyStore::legacy_lookup(&t2, "CS_B_m"), Some(&7));
        assert_eq!(KeyStore::legacy_lookup(&t2, "CS_B1"), None);
    }

    #[test]
    fn path_key_beats_name_key() {
        let mut s = KeyStore { game: Some(GameId::Zzz), ..Default::default() };
        s.hex_legacy.insert("a".into(), 1);
        s.by_path.insert("activity/a".into(), 2);
        let key = |p: &str| s.resolve_file(Path::new(p)).legacy[0].key;
        assert_eq!(key("X:/G/Z_Data/StreamingAssets/Video/HD/Activity/A.usm"), 2);
        assert_eq!(key("X:/G/Z_Data/StreamingAssets/Video/HD/Other/A.usm"), 1);
    }

    #[test]
    fn version_sort() {
        assert!(version_sort_key("4.10") > version_sort_key("4.9"));
    }
}
