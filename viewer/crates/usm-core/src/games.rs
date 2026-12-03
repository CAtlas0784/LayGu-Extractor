//! Game adapters: install detection, version, video folders, naming.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum GameId {
    Hsr,
    Genshin,
    Zzz,
    NexusAnima,
    Hi3,
    PetitPlanet,
}

/// Everything that is just data about a game.
struct Facts {
    slug: &'static str,
    title: &'static str,
    /// HoYoverse's own short code ("hkrpg"), as in the launcher's registry keys.
    biz: &'static str,
    /// The `*_Data` folder; Chinese builds of some games use another name.
    data_dirs: &'static [&'static str],
    /// Video folders relative to the `*_Data` dir (scanned recursively).
    video_dirs: &'static [&'static str],
    /// Install folders to try on every drive when the registry has no entry.
    folders: &'static [&'static str],
}

impl GameId {
    pub const ALL: [GameId; 6] = [GameId::Hsr, GameId::Genshin, GameId::Zzz, GameId::NexusAnima, GameId::Hi3, GameId::PetitPlanet];

    fn facts(self) -> Facts {
        match self {
            GameId::Hsr => Facts {
                slug: "hsr",
                title: "Honkai: Star Rail",
                biz: "hkrpg",
                data_dirs: &["StarRail_Data"],
                video_dirs: &["StreamingAssets/Video", "Persistent/Video"],
                folders: &["Star Rail Games", "Star Rail\\Games"],
            },
            GameId::Genshin => Facts {
                slug: "genshin",
                title: "Genshin Impact",
                biz: "hk4e",
                data_dirs: &["GenshinImpact_Data", "YuanShen_Data"],
                video_dirs: &["StreamingAssets/VideoAssets", "Persistent/VideoAssets"],
                folders: &["Genshin Impact game", "Genshin Impact\\Genshin Impact game"],
            },
            GameId::Zzz => Facts {
                slug: "zzz",
                title: "Zenless Zone Zero",
                biz: "nap",
                data_dirs: &["ZenlessZoneZero_Data"],
                video_dirs: &["StreamingAssets/Video", "Persistent/Video"],
                folders: &["ZenlessZoneZero Game"],
            },
            GameId::NexusAnima => Facts {
                slug: "nexus_anima",
                title: "Honkai: Nexus Anima",
                biz: "abc",
                data_dirs: &["NexusAnima_Data"],
                video_dirs: &["PersistentAssets/Video", "StreamingAssets/Video"],
                folders: &["NexusAnima game", "Nexus Anima\\games\\NexusAnima game"],
            },
            GameId::Hi3 => Facts {
                slug: "hi3",
                title: "Honkai Impact 3rd",
                biz: "bh3",
                data_dirs: &["BH3_Data"],
                video_dirs: &["StreamingAssets/Video", "Persistent/Video"],
                folders: &["Honkai Impact 3rd game", "Honkai Impact 3 game", "Honkai Impact 3rd\\Games"],
            },
            GameId::PetitPlanet => Facts {
                slug: "petit_planet",
                title: "Petit Planet",
                biz: "hyg",
                data_dirs: &["PetitPlanet_Data"],
                video_dirs: &["StreamingAssets/GenerateAssets/VideoAssets", "Persistent/GenerateAssets/VideoAssets", "StreamingAssets/Video"],
                folders: &["PetitPlanet game", "Petit Planet\\games\\PetitPlanet game"],
            },
        }
    }

    pub fn slug(self) -> &'static str {
        self.facts().slug
    }
    pub fn title(self) -> &'static str {
        self.facts().title
    }
    pub fn biz(self) -> &'static str {
        self.facts().biz
    }

    /// Video folders relative to the `*_Data` dir.
    pub fn video_rel_dirs(self) -> &'static [&'static str] {
        self.facts().video_dirs
    }

    /// The `*_Data` folder inside an install root.
    fn data_dir_in(self, root: &Path) -> Option<PathBuf> {
        self.facts().data_dirs.iter().map(|d| root.join(d)).find(|p| p.is_dir())
    }

    /// Where the game may be: what the launcher recorded, then the usual folders.
    fn candidate_roots(self) -> Vec<PathBuf> {
        let mut out = launcher_installs(self.biz());
        for d in 'C'..='Z' {
            let drive = PathBuf::from(format!("{d}:\\"));
            if !drive.is_dir() {
                continue;
            }
            for f in self.facts().folders {
                for base in ["HoYoPlay\\games", "Program Files\\HoYoPlay\\games", "Program Files", ""] {
                    out.push(drive.join(base).join(f));
                }
            }
        }
        out
    }

    /// Audio channel → (ISO 639-2 code, display title).
    pub fn audio_label(self, channel: u8, overrides: &HashMap<String, String>) -> (String, String) {
        use crate::cue_audio::{LEAD_B, LEAD_G};
        if self == GameId::Zzz && channel & (LEAD_B | LEAD_G) != 0 {
            let (lang, title) = self.audio_label(channel & 15, overrides);
            return (lang, format!("{title} · {}", if channel & LEAD_B != 0 { "Wise" } else { "Belle" }));
        }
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
            (GameId::Hsr | GameId::Genshin | GameId::Zzz, 0) => ("chi".into(), "Chinese".into()),
            (GameId::Hsr | GameId::Genshin | GameId::Zzz, 1) => ("eng".into(), "English".into()),
            (GameId::Hsr | GameId::Genshin | GameId::Zzz, 2) => ("jpn".into(), "Japanese".into()),
            (GameId::Hsr | GameId::Genshin | GameId::Zzz, 3) => ("kor".into(), "Korean".into()),
            (GameId::Zzz, crate::cue_audio::NO_VOICE) => ("und".into(), "Music + SFX".into()),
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

/// Install folders HoYoPlay recorded for a game (`hkrpg_global`, `hkrpg_cn`, …).
fn launcher_installs(biz: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    for vendor in ["Software\\Cognosphere\\HYP", "Software\\miHoYo\\HYP"] {
        if let Ok(k) = hkcu.open_subkey(vendor) {
            collect_installs(&k, biz, 6, &mut out);
        }
    }
    out
}

fn collect_installs(key: &winreg::RegKey, biz: &str, depth: u32, out: &mut Vec<PathBuf>) {
    let is_game = key.get_value::<String, _>("GameBiz").is_ok_and(|b| b.split('_').next() == Some(biz));
    if is_game {
        if let Ok(p) = key.get_value::<String, _>("GameInstallPath") {
            if !p.is_empty() {
                out.push(PathBuf::from(p));
            }
        }
    }
    if depth > 0 {
        for k in key.enum_keys().flatten() {
            if let Ok(sub) = key.open_subkey(k) {
                collect_installs(&sub, biz, depth - 1, out);
            }
        }
    }
}

/// Accept the install root or the `*_Data` dir; return the root.
pub fn normalize_root(id: GameId, p: &Path) -> Option<PathBuf> {
    if id.data_dir_in(p).is_some() {
        return Some(p.to_path_buf());
    }
    let parent = p.parent()?;
    (id.data_dir_in(parent)?.file_name()?.eq_ignore_ascii_case(p.file_name()?)).then(|| parent.to_path_buf())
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
    // an override that no longer exists falls back to finding the game again
    let root = override_root
        .and_then(|p| normalize_root(id, p))
        .or_else(|| id.candidate_roots().into_iter().find(|r| id.data_dir_in(r).is_some()))?;
    let data_dir = id.data_dir_in(&root)?;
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
        GameId::Genshin => {
            if n.starts_with("cs_") {
                "Cutscene"
            } else {
                "Other"
            }
        }
        GameId::Zzz => {
            if n.contains("tutorial") || n.contains("guide") || r.contains("guide/") {
                "Guide"
            } else if r.contains("/gacha") || n.contains("avatar") {
                "Character"
            } else if r.contains("/procedure/") || r.contains("/mainstory/") || r.contains("cinema") || n.contains("cutscene") {
                "Cutscene"
            } else if r.contains("/transfer/") || r.contains("/login") || n.contains("loop") || n.contains("loading") {
                "Effect / Loop"
            } else {
                "Other"
            }
        }
        GameId::NexusAnima | GameId::Hi3 | GameId::PetitPlanet => "Cutscene",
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
    let lc = s.to_ascii_lowercase();
    let mut gender = "";
    for (suffix, label) in [("_f", " (F)"), ("_m", " (M)"), ("_girl", " (F)"), ("_boy", " (M)")] {
        if lc.ends_with(suffix) {
            gender = label;
            s.truncate(s.len() - suffix.len());
            break;
        }
    }
    format!("{}{}", s.replace('_', " · "), gender)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(display_name(GameId::Hsr, "CS_Chap01_Act010_f"), "Chap01 · Act010 (F)");
        assert_eq!(display_name(GameId::Genshin, "Cs_Sumeru_AQ30220701_ALC_Boy"), "Sumeru · AQ30220701 · ALC (M)");
        assert_eq!(display_name(GameId::NexusAnima, "0d61d3d5c1b88279"), "0d61d3d5c1b88279");
    }
}
