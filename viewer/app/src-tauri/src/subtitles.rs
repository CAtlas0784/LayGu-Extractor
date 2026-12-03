//! HSR cutscene subtitles: a cache over `usm_core::captions`, the game's font,
//! and the subtitle files that go into exports.
//!
//! The game keeps only the languages the player has downloaded, so the cache
//! never drops a language it has seen: switching the in-game text language once
//! makes that language available here for good.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use usm_core::captions::{self, Cue, Line};
use usm_core::games::GameId;
use usm_core::media::Subs;

use crate::state::AppState;

const VERSION: u32 = 1;
/// One refresh at a time: it reads the whole TextMap of every new language.
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Default, Serialize, Deserialize)]
pub struct Cache {
    version: u32,
    design_sig: String,
    /// video stem (lowercase) -> caption path
    table: HashMap<String, String>,
    /// caption path -> timed lines
    lines: HashMap<String, Vec<Line>>,
    texts: BTreeMap<String, LangText>,
}

#[derive(Default, Serialize, Deserialize)]
struct LangText {
    sig: String,
    text: HashMap<u64, String>,
}

#[derive(Serialize)]
pub struct Subtitles {
    /// Every language available to pick.
    pub languages: Vec<String>,
    pub lang: Option<String>,
    pub cues: Vec<Cue>,
}

fn signature(files: &[PathBuf]) -> String {
    let mut h = Sha1::new();
    for p in files {
        let m = std::fs::metadata(p).ok();
        let mtime = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        h.update(format!("{}|{}|{}\n", p.display(), m.map_or(0, |m| m.len()), mtime).as_bytes());
    }
    hex::encode(&h.finalize()[..8])
}

/// The cache, brought up to date with whatever the game has installed now.
pub fn refresh(st: &AppState, id: GameId) -> Cache {
    if id != GameId::Hsr {
        return Cache::default();
    }
    let _guard = LOCK.lock();
    let path = st.data_dir.join("subtitles").join("hsr.json");
    let mut c: Cache = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(|c: &Cache| c.version == VERSION).unwrap_or_default();
    c.version = VERSION;
    let Some(data_dir) = st.games.read().get(&id).and_then(|g| g.install.as_ref().map(|i| i.data_dir.clone())) else { return c };
    let mut changed = false;

    let sig = signature(&captions::design_files(&data_dir));
    if sig != c.design_sig {
        let table = captions::video_table(&data_dir);
        let paths: Vec<&str> = table.values().map(|p| p.as_str()).collect();
        let lines = captions::lines(&data_dir, &paths);
        // an unreadable update must not wipe what already works
        if !lines.is_empty() {
            c.lines.extend(lines);
            c.table.extend(table);
            c.design_sig = sig;
            changed = true;
        }
    }

    let wanted: HashSet<u64> = c.lines.values().flatten().map(|l| l.hash).collect();
    for (lang, textmap) in captions::languages(&data_dir) {
        let sig = format!("{}-{}", c.design_sig, signature(std::slice::from_ref(&textmap)));
        if c.texts.get(&lang).is_some_and(|t| t.sig == sig) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&textmap) else { continue };
        let found = captions::lookup_text(&bytes, &wanted);
        if found.is_empty() {
            continue;
        }
        let entry = c.texts.entry(lang).or_default();
        entry.text.extend(found);
        entry.sig = sig;
        changed = true;
    }

    if changed {
        if let Ok(b) = serde_json::to_vec(&c) {
            let _ = std::fs::create_dir_all(path.parent().unwrap());
            let part = path.with_extension("part");
            if std::fs::write(&part, b).is_ok() {
                let _ = std::fs::rename(&part, &path);
            }
        }
    }
    c
}

impl Cache {
    pub fn languages(&self) -> Vec<String> {
        self.texts.keys().cloned().collect()
    }

    /// The asked-for language, else `fallback`, else any.
    fn pick(&self, wanted: Option<&str>, fallback: &str) -> Option<&str> {
        [wanted, Some(fallback)]
            .into_iter()
            .flatten()
            .find_map(|l| self.texts.get_key_value(l))
            .or_else(|| self.texts.iter().next())
            .map(|(k, _)| k.as_str())
    }

    pub fn cues(&self, stem: &str, lang: &str) -> Vec<Cue> {
        let lines = captions::caption_path(&self.table, stem).and_then(|p| self.lines.get(p));
        match (lines, self.texts.get(lang)) {
            (Some(l), Some(t)) => captions::build_cues(l, &t.text, stem),
            _ => Vec::new(),
        }
    }
}

pub fn get(st: &AppState, id: GameId, stem: &str, wanted: Option<&str>) -> Subtitles {
    let c = refresh(st, id);
    let ui = st.settings.read().language.clone();
    let lang = c.pick(wanted, &ui).map(str::to_string);
    let cues = lang.as_deref().map(|l| c.cues(stem, l)).unwrap_or_default();
    Subtitles { languages: c.languages(), lang, cues }
}

/// A copy of the game's font inside the app data folder, where the page and
/// ffmpeg can both read it. It is never shipped with the app.
pub fn font(st: &AppState, id: GameId) -> Option<PathBuf> {
    let data_dir = st.games.read().get(&id).and_then(|g| g.install.as_ref().map(|i| i.data_dir.clone()))?;
    let src = captions::game_font(&data_dir)?;
    let out = st.data_dir.join("fonts").join(format!("{}.ttf", id.slug()));
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    if size(&out) != size(&src) {
        std::fs::create_dir_all(out.parent()?).ok()?;
        std::fs::copy(&src, &out).ok()?;
    }
    Some(out)
}

/// ISO 639-2 code and display name of a TextMap folder.
fn language_tags(lang: &str) -> (&str, &str) {
    match lang {
        "th" => ("tha", "ไทย"),
        "en" => ("eng", "English"),
        "jp" => ("jpn", "日本語"),
        "kr" => ("kor", "한국어"),
        "cn" | "chs" => ("chi", "简体中文"),
        "cht" => ("chi", "繁體中文"),
        "de" => ("ger", "Deutsch"),
        "es" => ("spa", "Español"),
        "fr" => ("fre", "Français"),
        "id" => ("ind", "Bahasa Indonesia"),
        "pt" => ("por", "Português"),
        "ru" => ("rus", "Русский"),
        "vi" => ("vie", "Tiếng Việt"),
        _ => ("und", lang),
    }
}

/// Subtitle inputs for one exported video. `work` must outlive the mux.
pub fn export_tracks(c: &Cache, stem: &str, langs: &[String], mkv: bool, font: Option<PathBuf>, work: &Path) -> Result<Subs> {
    let mut tracks = Vec::new();
    for lang in langs {
        let cues = c.cues(stem, lang);
        if cues.is_empty() {
            continue;
        }
        let (ext, body) = if mkv {
            ("ass", captions::to_ass(&cues, captions::GAME_FONT_FAMILY, 1920, 1080))
        } else {
            ("srt", captions::to_srt(&cues))
        };
        std::fs::create_dir_all(work)?;
        let path = work.join(format!("sub_{lang}.{ext}"));
        std::fs::write(&path, body).context("writing subtitle track")?;
        let (code, name) = language_tags(lang);
        tracks.push((path, code.to_string(), name.to_string()));
    }
    Ok(Subs { font: font.filter(|_| mkv && !tracks.is_empty()), tracks, fit_audio: false })
}

/// `<stem>.<lang>.srt` next to the video.
pub fn export_sidecars(c: &Cache, stem: &str, langs: &[String], out_dir: &Path, skip_existing: bool) -> Result<()> {
    for lang in langs {
        let cues = c.cues(stem, lang);
        let out = out_dir.join(format!("{stem}.{lang}.srt"));
        if cues.is_empty() || (skip_existing && out.is_file()) {
            continue;
        }
        std::fs::create_dir_all(out_dir)?;
        std::fs::write(&out, captions::to_srt(&cues)).with_context(|| format!("writing {}", out.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache() -> Cache {
        let mut c = Cache::default();
        c.table.insert("cs_a".into(), "p".into());
        c.lines.insert("p".into(), vec![Line { hash: 1, start: 0.0, end: 1.0 }]);
        c.texts.insert("en".into(), LangText { sig: String::new(), text: HashMap::from([(1, "hi".into())]) });
        c.texts.insert("th".into(), LangText { sig: String::new(), text: HashMap::from([(1, "หวัดดี".into())]) });
        c
    }

    #[test]
    fn picks_requested_then_ui_then_any_language() {
        let c = cache();
        assert_eq!(c.pick(Some("th"), "en"), Some("th"));
        assert_eq!(c.pick(Some("jp"), "th"), Some("th"));
        assert_eq!(c.pick(None, "xx"), Some("en"));
    }

    #[test]
    fn export_files_only_for_videos_with_lines() {
        let c = cache();
        let work = std::env::temp_dir().join(format!("laygu-subs-{}", std::process::id()));
        let langs = ["th".to_string(), "jp".to_string()];
        let s = export_tracks(&c, "CS_A_f", &langs, true, Some("f.ttf".into()), &work).unwrap();
        assert_eq!(s.tracks.len(), 1);
        assert_eq!(s.tracks[0].1, "tha");
        assert!(s.font.is_some());
        let none = export_tracks(&c, "CS_B", &langs, true, Some("f.ttf".into()), &work).unwrap();
        assert!(none.tracks.is_empty() && none.font.is_none());
        let _ = std::fs::remove_dir_all(work);
    }
}
