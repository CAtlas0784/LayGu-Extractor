//! Cutscene subtitles: a cache over what each game's install holds, the game's
//! font, and the subtitle files that go into exports.
//!
//! The game keeps only the languages the player has downloaded, so the cache
//! never drops a language it has seen: switching the in-game text language once
//! makes that language available here for good.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use usm_core::cue_audio::{LEAD_B, LEAD_G};
use usm_core::captions::{self, Cue, Line};
use usm_core::games::GameId;
use usm_core::media::Subs;
use usm_core::srt::{self, Ready};
use usm_core::timeline::{self, Timelines};

use crate::state::AppState;

const VERSION: u32 = 2;
static LOADED: Mutex<BTreeMap<GameId, Arc<Cache>>> = Mutex::new(BTreeMap::new());
/// One refresh at a time per game: it may read a lot.
static BUSY: Mutex<BTreeMap<GameId, Arc<Mutex<()>>>> = Mutex::new(BTreeMap::new());
/// A first read of ZZZ's files is running; slower background work waits for it.
pub static READING: AtomicBool = AtomicBool::new(false);
/// Files read between saves, so closing the app loses little.
const BATCH: usize = 500;

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Cache {
    version: u32,
    design_sig: String,
    /// video stem (lowercase) -> caption path
    table: HashMap<String, String>,
    /// caption path -> timed lines
    lines: HashMap<String, Vec<Line>>,
    texts: BTreeMap<String, LangText>,
    /// Games whose lines come with their text (not HSR).
    #[serde(default)]
    ready: Ready,
    /// ZZZ: timed line keys per video and voice, and the text of each key.
    #[serde(default)]
    timelines: Timelines,
    #[serde(default)]
    keyed: BTreeMap<String, HashMap<String, String>>,
    /// ZZZ: what each block file held when last read. Reading them all takes a
    /// minute, so only new or changed files are read again.
    #[serde(default)]
    blocks: HashMap<PathBuf, Block>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Block {
    sig: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    timelines: Timelines,
}

#[derive(Default, Clone, Serialize, Deserialize)]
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
pub fn refresh(st: &AppState, id: GameId) -> Arc<Cache> {
    if !matches!(id, GameId::Hsr | GameId::Genshin | GameId::Zzz) {
        return Arc::default();
    }
    let busy = BUSY.lock().entry(id).or_default().clone();
    let _one = busy.lock();
    let path = st.data_dir.join("subtitles").join(format!("{}.json", id.slug()));
    let loaded = LOADED.lock().get(&id).cloned();
    let old = loaded.unwrap_or_else(|| {
        let c: Cache = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let c = Arc::new(if c.version <= VERSION { c } else { Cache::default() });
        LOADED.lock().insert(id, c.clone());
        c
    });
    let mut c = (*old).clone();
    let found = st.games.read().get(&id).and_then(|g| Some((g.install.as_ref()?.data_dir.clone(), g.files.iter().map(|f| f.stem.clone()).collect::<Vec<_>>())));
    let changed = found.is_some_and(|(data_dir, mut stems)| {
        stems.sort();
        stems.dedup();
        match id {
            GameId::Hsr => update_hsr(&mut c, &data_dir),
            GameId::Zzz => update_zzz(&mut c, &data_dir, &path),
            _ => update_ready(&mut c, &data_dir, &stems),
        }
    });
    if changed || c.version != VERSION {
        c.version = VERSION;
        write(&c, &path);
    }
    let c = if changed { Arc::new(c) } else { old };
    LOADED.lock().insert(id, c.clone());
    c
}

fn write(c: &Cache, path: &Path) {
    if let Ok(b) = serde_json::to_vec(c) {
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let part = path.with_extension("part");
        if std::fs::write(&part, b).is_ok() {
            let _ = std::fs::rename(&part, path);
        }
    }
}

/// The cache for showing and exporting. ZZZ has too many files to check every
/// time: they are checked after every scan of the game, and until that is done
/// this is what has been read so far.
pub fn current(st: &AppState, id: GameId) -> Arc<Cache> {
    if id == GameId::Zzz {
        return LOADED.lock().get(&id).cloned().unwrap_or_default();
    }
    refresh(st, id)
}

fn update_ready(c: &mut Cache, data_dir: &Path, stems: &[String]) -> bool {
    let sig = format!("{}-{}", signature(&srt::sources(data_dir)), hex::encode(&Sha1::digest(stems.join("\n"))[..8]));
    if sig == c.design_sig || stems.is_empty() {
        return false;
    }
    let found = srt::load(data_dir, stems);
    // an unreadable update must not wipe what already works
    if found.is_empty() {
        return false;
    }
    for (lang, videos) in found {
        c.ready.entry(lang).or_default().extend(videos);
    }
    c.design_sig = sig;
    true
}

fn update_zzz(c: &mut Cache, data_dir: &Path, path: &Path) -> bool {
    let files = timeline::blocks(data_dir);
    let sigs: Vec<String> = files.iter().map(|f| signature(std::slice::from_ref(f))).collect();
    let mut todo: Vec<(PathBuf, String)> = files.iter().cloned().zip(sigs).filter(|(f, s)| c.blocks.get(f).is_none_or(|b| b.sig != *s)).collect();
    // hot updates and recent files first: that is where new cutscenes are
    todo.sort_by_cached_key(|(f, _)| std::cmp::Reverse(std::fs::metadata(f).and_then(|m| m.modified()).ok()));
    let mut changed = !todo.is_empty() || c.blocks.len() != files.len();
    if changed {
        READING.store(true, Ordering::Relaxed);
        let known: HashSet<&PathBuf> = files.iter().collect();
        c.blocks.retain(|f, _| known.contains(f));
        for batch in todo.chunks(BATCH) {
            let paths: Vec<PathBuf> = batch.iter().map(|(f, _)| f.clone()).collect();
            let mut found = false;
            for ((f, sig), timelines) in batch.iter().zip(timeline::read_all(&paths)) {
                found |= !timelines.is_empty();
                c.blocks.insert(f.clone(), Block { sig: sig.clone(), timelines });
            }
            if found {
                merge_zzz(c, &files);
                texts_zzz(c, data_dir);
                LOADED.lock().insert(GameId::Zzz, Arc::new(c.clone()));
            }
            c.version = VERSION;
            write(c, path);
        }
        merge_zzz(c, &files);
        READING.store(false, Ordering::Relaxed);
    }
    changed |= texts_zzz(c, data_dir);
    changed
}

fn merge_zzz(c: &mut Cache, files: &[PathBuf]) {
    // an unreadable update must not wipe what already works
    let merged = timeline::merge(files.iter().filter_map(|f| Some((f.as_path(), &c.blocks.get(f)?.timelines))));
    c.timelines.extend(merged);
}

fn texts_zzz(c: &mut Cache, data_dir: &Path) -> bool {
    let wanted: HashSet<&str> = c.timelines.values().flat_map(|v| v.values()).flatten().map(|l| l.key.as_str()).collect();
    let tables = timeline::table_files(data_dir);
    let sig = format!("{}-{}", signature(&tables), wanted.len());
    if sig == c.design_sig || wanted.is_empty() {
        return false;
    }
    let found = timeline::texts(&tables, &wanted);
    if found.is_empty() {
        return false;
    }
    for (lang, texts) in found {
        c.keyed.entry(lang).or_default().extend(texts);
    }
    c.design_sig = sig;
    true
}

fn update_hsr(c: &mut Cache, data_dir: &Path) -> bool {
    let mut changed = false;
    let sig = signature(&captions::design_files(data_dir));
    if sig != c.design_sig {
        let table = captions::video_table(data_dir);
        let paths: Vec<&str> = table.values().map(|p| p.as_str()).collect();
        let lines = captions::lines(data_dir, &paths);
        // an unreadable update must not wipe what already works
        if !lines.is_empty() {
            c.lines.extend(lines);
            c.table.extend(table);
            c.design_sig = sig;
            changed = true;
        }
    }

    let wanted: HashSet<u64> = c.lines.values().flatten().map(|l| l.hash).collect();
    for (lang, textmap) in captions::languages(data_dir) {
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

    changed
}

impl Cache {
    pub fn languages(&self) -> Vec<String> {
        self.texts.keys().chain(self.ready.keys()).chain(self.keyed.keys()).cloned().collect()
    }

    /// The asked-for language, else `fallback`, else any.
    fn pick(&self, wanted: Option<&str>, fallback: &str) -> Option<String> {
        let all = self.languages();
        // the same language goes by another code in another game
        let chinese = |l: &str| if l == "cn" { "chs".to_string() } else { l.to_string() };
        [wanted, Some(fallback), Some("en")]
            .into_iter()
            .flatten()
            .find_map(|l| all.iter().find(|x| chinese(x) == chinese(l)).cloned())
            .or_else(|| all.first().cloned())
    }

    fn zzz_cues(&self, stem: &str, texts: &HashMap<String, String>, voice: Option<&str>) -> Vec<Cue> {
        let Some(voices) = timeline::find(&self.timelines, stem) else { return Vec::new() };
        let code = timeline::voice_code(voice.unwrap_or("en"));
        let spoken = voices.get(&code).or_else(|| voices.iter().find(|(v, _)| **v != 0).map(|(_, l)| l));
        let female = stem.ends_with(['G', 'g']);
        let mut out: Vec<Cue> = spoken
            .into_iter()
            .chain(voices.get(&0))
            .flatten()
            .filter_map(|l| {
                let text = captions::clean(texts.get(&l.key)?, female, "Proxy");
                (!text.is_empty()).then_some(Cue { start: l.start, end: l.end, text })
            })
            .collect();
        out.sort_by(|a, b| a.start.total_cmp(&b.start));
        out.dedup();
        out
    }

    /// `voice` is the spoken language being heard, for games that time their
    /// subtitles to it.
    pub fn cues(&self, stem: &str, lang: &str, voice: Option<&str>) -> Vec<Cue> {
        if let Some(texts) = self.keyed.get(lang) {
            return self.zzz_cues(stem, texts, voice);
        }
        if let Some(c) = self.ready.get(lang).and_then(|v| v.get(&stem.to_ascii_lowercase())) {
            return c.clone();
        }
        let lines = captions::caption_path(&self.table, stem).and_then(|p| self.lines.get(p));
        match (lines, self.texts.get(lang)) {
            (Some(l), Some(t)) => captions::build_cues(l, &t.text, stem),
            _ => Vec::new(),
        }
    }
}

pub fn get(st: &AppState, id: GameId, stem: &str, wanted: Option<&str>, channel: Option<u8>) -> Subtitles {
    let c = current(st, id);
    // the lead whose voice is heard also decides which lines are shown
    let stem = match channel {
        Some(ch) if id == GameId::Zzz && ch & LEAD_B != 0 => &format!("{stem}B"),
        Some(ch) if id == GameId::Zzz && ch & LEAD_G != 0 => &format!("{stem}G"),
        _ => stem,
    };
    let ui = st.settings.read().language.clone();
    let lang = c.pick(wanted, &ui);
    let cues = lang.as_deref().map(|l| c.cues(stem, l, channel.and_then(voice_of))).unwrap_or_default();
    Subtitles { languages: c.languages(), lang, cues }
}

/// The spoken language of an audio channel.
fn voice_of(channel: u8) -> Option<&'static str> {
    usm_core::cue_audio::LANGS.get((channel & 15) as usize).copied()
}

/// The voice exports are timed to: the first track of the file.
pub fn export_voice(id: GameId, stem: &str) -> Option<&'static str> {
    crate::cue_audio::channels(id, stem).first().copied().and_then(voice_of)
}

/// A copy of the game's font for a language inside the app data folder, where
/// the page and ffmpeg can both read it. It is never shipped with the app.
pub fn font(st: &AppState, id: GameId, lang: &str) -> Option<PathBuf> {
    let data_dir = st.games.read().get(&id).and_then(|g| g.install.as_ref().map(|i| i.data_dir.clone()))?;
    let src = captions::game_font(&data_dir, lang)?;
    let out = st.data_dir.join("fonts").join(format!("{}-{}", id.slug(), src.file_name()?.to_string_lossy()));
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
        "it" => ("ita", "Italiano"),
        "tr" => ("tur", "Türkçe"),
        "pt" => ("por", "Português"),
        "ru" => ("rus", "Русский"),
        "vi" => ("vie", "Tiếng Việt"),
        _ => ("und", lang),
    }
}

/// Subtitle inputs for one exported video. `work` must outlive the mux.
pub fn export_tracks(c: &Cache, stem: &str, voice: Option<&str>, langs: &[String], mkv: bool, font: impl Fn(&str) -> Option<PathBuf>, work: &Path) -> Result<Subs> {
    let mut subs = Subs::default();
    for lang in langs {
        let cues = c.cues(stem, lang, voice);
        if cues.is_empty() {
            continue;
        }
        let (ext, body) = if mkv {
            let font = font(lang);
            let family = font.as_deref().and_then(captions::font_family).unwrap_or_else(|| "Arial".into());
            subs.fonts.extend(font.filter(|f| !subs.fonts.contains(f)));
            ("ass", captions::to_ass(&cues, &family, 1920, 1080))
        } else {
            ("srt", captions::to_srt(&cues))
        };
        std::fs::create_dir_all(work)?;
        let path = work.join(format!("sub_{lang}.{ext}"));
        std::fs::write(&path, body).context("writing subtitle track")?;
        let (code, name) = language_tags(lang);
        subs.tracks.push((path, code.to_string(), name.to_string()));
    }
    Ok(subs)
}

/// `<stem>.<lang>.srt` next to the video.
pub fn export_sidecars(c: &Cache, stem: &str, voice: Option<&str>, langs: &[String], out_dir: &Path, skip_existing: bool) -> Result<()> {
    for lang in langs {
        let cues = c.cues(stem, lang, voice);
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
        assert_eq!(c.pick(Some("th"), "en").as_deref(), Some("th"));
        assert_eq!(c.pick(Some("jp"), "th").as_deref(), Some("th"));
        assert_eq!(c.pick(None, "xx").as_deref(), Some("en"));
    }

    #[test]
    fn export_files_only_for_videos_with_lines() {
        let c = cache();
        let work = std::env::temp_dir().join(format!("laygu-subs-{}", std::process::id()));
        let langs = ["th".to_string(), "jp".to_string()];
        let s = export_tracks(&c, "CS_A_f", None, &langs, true, |_| Some("f.ttf".into()), &work).unwrap();
        assert_eq!(s.tracks.len(), 1);
        assert_eq!(s.tracks[0].1, "tha");
        assert_eq!(s.fonts.len(), 1);
        let none = export_tracks(&c, "CS_B", None, &langs, true, |_| Some("f.ttf".into()), &work).unwrap();
        assert!(none.tracks.is_empty() && none.fonts.is_empty());
        let _ = std::fs::remove_dir_all(work);
    }
}
