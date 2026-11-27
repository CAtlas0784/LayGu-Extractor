//! Game adapters: install detection, version, video folders, naming.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameId {
    Hsr,
    NexusAnima,
}

impl GameId {
    pub const ALL: [GameId; 2] = [GameId::Hsr, GameId::NexusAnima];

    pub fn slug(self) -> &'static str {
        match self {
            GameId::Hsr => "hsr",
            GameId::NexusAnima => "nexus_anima",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            GameId::Hsr => "Honkai: Star Rail",
            GameId::NexusAnima => "Honkai: Nexus Anima",
        }
    }
    pub fn exe(self) -> &'static str {
        match self {
            GameId::Hsr => "StarRail.exe",
            GameId::NexusAnima => "NexusAnima.exe",
        }
    }
    pub fn data_dir_name(self) -> &'static str {
        match self {
            GameId::Hsr => "StarRail_Data",
            GameId::NexusAnima => "NexusAnima_Data",
        }
    }
    /// Video folders relative to the `*_Data` dir (scanned recursively).
    pub fn video_rel_dirs(self) -> &'static [&'static str] {
        match self {
            GameId::Hsr => &["StreamingAssets/Video", "Persistent/Video"],
            GameId::NexusAnima => &["PersistentAssets/Video", "StreamingAssets/Video"],
        }
    }
    fn candidate_roots(self) -> Vec<PathBuf> {
        let drives = ["C", "D", "E", "F", "G"];
        let mut out = Vec::new();
        for d in drives {
            match self {
                GameId::Hsr => {
                    out.push(PathBuf::from(format!("{d}:\\HoYoPlay\\games\\Star Rail Games")));
                    out.push(PathBuf::from(format!("{d}:\\Program Files\\HoYoPlay\\games\\Star Rail Games")));
                    out.push(PathBuf::from(format!("{d}:\\Program Files\\Star Rail\\Games")));
                    out.push(PathBuf::from(format!("{d}:\\Star Rail\\Games")));
                }
                GameId::NexusAnima => {
                    out.push(PathBuf::from(format!("{d}:\\Program Files\\Nexus Anima\\games\\NexusAnima game")));
                    out.push(PathBuf::from(format!("{d}:\\Nexus Anima\\games\\NexusAnima game")));
                    out.push(PathBuf::from(format!("{d}:\\HoYoPlay\\games\\NexusAnima game")));
                    out.push(PathBuf::from(format!("{d}:\\Program Files\\HoYoPlay\\games\\NexusAnima game")));
                }
            }
        }
        out
    }

    /// Audio channel → (ISO 639-2 code, display title).
    pub fn audio_label(self, channel: u8, overrides: &HashMap<String, String>) -> (String, String) {
        if let Some(t) = overrides.get(&channel.to_string()) {
            let code = match t.to_lowercase().as_str() {
                s if s.starts_with("chi") || s.starts_with("cn") || s.contains("chinese") => "chi",
                s if s.starts_with("en") => "eng",
                s if s.starts_with("ja") || s.starts_with("jp") => "jpn",
                s if s.starts_with("ko") || s.starts_with("kr") => "kor",
                _ => "und",
            };
            return (code.into(), t.clone());
        }
        match (self, channel) {
            (GameId::Hsr, 0) => ("chi".into(), "Chinese".into()),
            (GameId::Hsr, 1) => ("eng".into(), "English".into()),
            (GameId::Hsr, 2) => ("jpn".into(), "Japanese".into()),
            (GameId::Hsr, 3) => ("kor".into(), "Korean".into()),
            // TODO(human): Nexus Anima ships 4 ADX voice tracks on channels 1–4 with no
            // language table. Listen to one cutscene per track and map them here, e.g.
            // (GameId::NexusAnima, 1) => ("chi".into(), "Chinese".into()),
            (_, c) => ("und".into(), format!("Track {c}")),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GameInstall {
    pub id: GameId,
    pub title: String,
    pub root: PathBuf,
    pub data_dir: PathBuf,
    pub version: Option<String>,
    pub video_dirs: Vec<PathBuf>,
}

/// Accept the install root, the `*_Data` dir, or a parent; return the root.
pub fn normalize_root(id: GameId, p: &Path) -> Option<PathBuf> {
    if p.join(id.data_dir_name()).is_dir() {
        return Some(p.to_path_buf());
    }
    if p.file_name().map(|n| n.eq_ignore_ascii_case(id.data_dir_name())).unwrap_or(false) {
        return p.parent().map(|x| x.to_path_buf());
    }
    None
}

pub fn read_game_version(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("config.ini")).ok()?;
    text.lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("game_version"))
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn detect(id: GameId, override_root: Option<&Path>) -> Option<GameInstall> {
    let root = match override_root {
        Some(p) => normalize_root(id, p)?,
        None => id.candidate_roots().into_iter().find(|r| r.join(id.exe()).is_file() && r.join(id.data_dir_name()).is_dir())?,
    };
    let data_dir = root.join(id.data_dir_name());
    let video_dirs = id.video_rel_dirs().iter().map(|r| data_dir.join(r)).filter(|p| p.is_dir()).collect();
    Some(GameInstall { id, title: id.title().into(), version: read_game_version(&root), root, data_dir, video_dirs })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoFile {
    /// Path relative to the `*_Data` dir, forward slashes (stable id).
    pub rel: String,
    pub path: PathBuf,
    pub stem: String,
    pub size: u64,
    pub mtime: u64,
}

pub fn scan(install: &GameInstall) -> Vec<VideoFile> {
    let mut out = Vec::new();
    for dir in &install.video_dirs {
        for e in walkdir::WalkDir::new(dir).into_iter().filter_map(|e| e.ok()) {
            if !e.file_type().is_file() {
                continue;
            }
            let p = e.path();
            if !p.extension().map(|x| x.eq_ignore_ascii_case("usm")).unwrap_or(false) {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let rel = p.strip_prefix(&install.data_dir).unwrap_or(p).to_string_lossy().replace('\\', "/");
            let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0);
            out.push(VideoFile { rel, path: p.to_path_buf(), stem, size: meta.len(), mtime });
        }
    }
    out.sort_by_key(|v| v.rel.to_lowercase());
    out
}

/// Category shown in the filter.
pub fn category(id: GameId, v: &VideoFile) -> &'static str {
    let n = v.stem.to_lowercase();
    let r = v.rel.to_lowercase();
    match id {
        GameId::Hsr => {
            if r.contains("guide") || n.contains("tutorial") || n.contains("guide") {
                "Guide"
            } else if n.contains("avatarshow") || n.contains("skinshow") || n.contains("gacha") || n.contains("eidolon") {
                "Character"
            } else if n.starts_with("cs_") {
                "Cutscene"
            } else if n.contains("_eff_") || n.starts_with("eff") || n.contains("loop") {
                "Effect / Loop"
            } else {
                "Other"
            }
        }
        GameId::NexusAnima => "Cutscene",
    }
}

/// Chapter / group label ("Chap01", "Act", …) for grouping.
pub fn chapter(id: GameId, v: &VideoFile) -> Option<String> {
    if id != GameId::Hsr {
        return None;
    }
    let n = v.stem.to_lowercase();
    let i = n.find("chap")?;
    let digits: String = n[i + 4..].chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        Some(format!("Chap{digits}"))
    }
}

/// HSR VideoConfig.json → stem(lowercase) → (VideoID, CaptionPath).
pub fn load_video_config(paths: &[PathBuf]) -> HashMap<String, (i64, String)> {
    for p in paths {
        let Ok(text) = std::fs::read_to_string(p) else { continue };
        let Ok(serde_json::Value::Array(rows)) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else { continue };
        let mut m = HashMap::new();
        for r in rows {
            let Some(vp) = r.get("VideoPath").and_then(|v| v.as_str()) else { continue };
            let id = r.get("VideoID").and_then(|v| v.as_i64()).unwrap_or(0);
            let cap = r.get("CaptionPath").and_then(|v| v.as_str()).unwrap_or("").to_string();
            m.insert(crate::keys::stem_of(vp).to_lowercase(), (id, cap));
        }
        return m;
    }
    HashMap::new()
}

/// Turn `CS_Chap01_Act010_f` into `Chap01 · Act010 (F)` style display names.
pub fn display_name(id: GameId, stem: &str) -> String {
    if id == GameId::NexusAnima {
        return stem.to_string();
    }
    let mut s = stem.to_string();
    if s.len() > 3 && s[..3].eq_ignore_ascii_case("cs_") {
        s = s[3..].to_string();
    }
    let mut gender = "";
    let lc = s.to_lowercase();
    if lc.ends_with("_f") {
        gender = " (F)";
        s.truncate(s.len() - 2);
    } else if lc.ends_with("_m") {
        gender = " (M)";
        s.truncate(s.len() - 2);
    }
    format!("{}{}", s.replace('_', " · "), gender)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(display_name(GameId::Hsr, "CS_Chap01_Act010_f"), "Chap01 · Act010 (F)");
        assert_eq!(display_name(GameId::NexusAnima, "0d61d3d5c1b88279"), "0d61d3d5c1b88279");
    }
}
