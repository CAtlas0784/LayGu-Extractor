//! Per-game music library: tracks from the Wwise packages, plus which
//! cutscenes they play in (found by audio fingerprinting, see
//! `usm_core::fingerprint`). Results are cached in the app data folder and only
//! the cutscenes / packages that changed are analysed again.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use anyhow::{bail, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use tauri::{AppHandle, Emitter};
use usm_core::fingerprint::{self, Index, Match};
use usm_core::games::{self, GameId};
use usm_core::media;
use usm_core::wwise::{self, MusicTrack};

use crate::state::AppState;

/// Bump when the fingerprint or matching rules change: re-analyses everything.
const FP_VERSION: u32 = 1;
/// Aligned hits needed to call it a match. Unrelated audio scores ~15-35
/// against these indexes; real matches score in the hundreds.
pub const MIN_SCORE: u32 = 60;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Analyzed {
    pub size: u64,
    pub mtime: u64,
    pub matches: Vec<Match>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Links {
    pub version: u32,
    /// Signature of the packages the index was built from.
    pub index_sig: String,
    /// rel path -> result
    pub cutscenes: BTreeMap<String, Analyzed>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub game: String,
    /// "index" | "match" | "done"
    pub phase: String,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsedIn {
    pub rel: String,
    pub name: String,
    pub at: f64,
    pub until: f64,
    pub track_at: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MusicItem {
    pub key: String,
    pub pck: String,
    pub id: u64,
    pub seconds: f64,
    pub channels: u16,
    pub label: Option<String>,
    pub used_in: Vec<UsedIn>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MusicList {
    pub tracks: Vec<MusicItem>,
    /// Cutscenes checked so far / total.
    pub analyzed: usize,
    pub cutscenes: usize,
    pub busy: Option<Progress>,
}

fn links_path(st: &AppState, id: GameId) -> PathBuf {
    st.data_dir.join("music").join(format!("links-{}.json", id.slug()))
}

fn index_path(st: &AppState, id: GameId) -> PathBuf {
    st.data_dir.join("music").join(format!("index-{}.fp", id.slug()))
}

pub fn load_links(st: &AppState, id: GameId) -> Links {
    std::fs::read_to_string(links_path(st, id))
        .ok()
        .and_then(|t| serde_json::from_str::<Links>(&t).ok())
        .filter(|l| l.version == FP_VERSION)
        .unwrap_or_default()
}

fn save_links(st: &AppState, id: GameId, l: &Links) -> Result<()> {
    let p = links_path(st, id);
    std::fs::create_dir_all(p.parent().unwrap())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(l)?)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

fn data_dir(st: &AppState, id: GameId) -> Option<PathBuf> {
    st.games.read().get(&id).and_then(|g| g.install.as_ref().map(|i| i.data_dir.clone()))
}

pub fn tracks(st: &AppState, id: GameId) -> Vec<MusicTrack> {
    data_dir(st, id).map(|d| wwise::scan_music(id, &d)).unwrap_or_default()
}

fn packages_sig(id: GameId, data_dir: &Path) -> String {
    let mut h = Sha1::new();
    h.update(FP_VERSION.to_le_bytes());
    for p in wwise::music_packages(id, data_dir) {
        let m = std::fs::metadata(&p).ok();
        let mtime = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        h.update(format!("{}|{}|{}\n", p.display(), m.map_or(0, |m| m.len()), mtime).as_bytes());
    }
    hex::encode(&h.finalize()[..8])
}

/// Live progress of running analyses, per game.
#[derive(Default)]
pub struct Busy(Mutex<HashMap<GameId, Progress>>);

impl Busy {
    pub fn get(&self, id: GameId) -> Option<Progress> {
        self.0.lock().get(&id).cloned()
    }
}

fn emit(app: &AppHandle, st: &AppState, p: Progress, id: GameId) {
    if p.phase == "done" {
        st.music_busy.0.lock().remove(&id);
    } else {
        st.music_busy.0.lock().insert(id, p.clone());
    }
    let _ = app.emit("music-progress", p);
}

/// Bring the index and the cutscene links up to date. Returns quickly when
/// nothing changed; only one analysis per game runs at a time.
pub fn analyze(app: &AppHandle, st: &Arc<AppState>, id: GameId) -> Result<()> {
    {
        let mut busy = st.music_busy.0.lock();
        if busy.contains_key(&id) {
            return Ok(());
        }
        busy.insert(id, Progress { game: id.slug().into(), phase: "index".into(), done: 0, total: 0 });
    }
    // one game at a time: each analysis already uses every core
    static RUNNING: Mutex<()> = parking_lot::const_mutex(());
    let r = {
        let _one = RUNNING.lock();
        analyze_inner(app, st, id)
    };
    emit(app, st, Progress { game: id.slug().into(), phase: "done".into(), done: 0, total: 0 }, id);
    let _ = app.emit("music-updated", id.slug());
    r
}

fn analyze_inner(app: &AppHandle, st: &Arc<AppState>, id: GameId) -> Result<()> {
    let Some(dir) = data_dir(st, id) else { return Ok(()) };
    let tools = st.tools();
    if !tools.ok() {
        bail!("ffmpeg / vgmstream not found");
    }
    let work = st.data_dir.join("music").join("work").join(id.slug());
    let sig = packages_sig(id, &dir);
    let mut links = load_links(st, id);
    let ipath = index_path(st, id);
    let slug = id.slug().to_string();

    // 1) index of every music track (rebuilt when the packages change)
    let index = if links.index_sig == sig && ipath.is_file() {
        Index::load(&ipath)?
    } else {
        let list = wwise::scan_music(id, &dir);
        let next = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        let results = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for w in 0..worker_count() {
                let (list, tools, next, done, results, work, slug) = (&list, &tools, &next, &done, &results, work.join(w.to_string()), &slug);
                s.spawn(move || loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(t) = list.get(i) else { break };
                    if let Ok(r) = fingerprint::track_landmarks(t, tools, &work, &|| false) {
                        results.lock().push((i, r));
                    }
                    let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if d % 10 == 0 || d == list.len() {
                        emit(app, st, Progress { game: slug.clone(), phase: "index".into(), done: d, total: list.len() }, id);
                    }
                });
            }
        });
        let mut results = results.into_inner();
        results.sort_by_key(|r| r.0);
        let mut idx = Index::default();
        for (i, (marks, frames)) in results {
            idx.add(list[i].key.clone(), &marks, frames);
        }
        idx.finish();
        std::fs::create_dir_all(ipath.parent().unwrap())?;
        idx.save(&ipath)?;
        links = Links { version: FP_VERSION, index_sig: sig, cutscenes: BTreeMap::new() };
        save_links(st, id, &links)?;
        idx
    };

    // 2) cutscenes not analysed yet (or changed since)
    let files = st.games.read().get(&id).map(|g| g.files.clone()).unwrap_or_default();
    let todo: Vec<_> = files
        .iter()
        .filter(|f| links.cutscenes.get(&f.rel).map(|a| a.size != f.size || a.mtime != f.mtime).unwrap_or(true))
        .cloned()
        .collect();
    links.cutscenes.retain(|rel, _| files.iter().any(|f| &f.rel == rel));
    if todo.is_empty() {
        save_links(st, id, &links)?;
        return Ok(());
    }
    let keys = st.keys.read().clone();
    let next = AtomicUsize::new(0);
    let links = Mutex::new(links);
    let done = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for w in 0..worker_count().min(4) {
            let (todo, tools, keys, next, links, done, index, slug) = (&todo, &tools, &keys, &next, &links, &done, &index, &slug);
            let work = work.join(format!("c{w}"));
            s.spawn(move || loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(f) = todo.get(i) else { break };
                let matches = match fingerprint::cutscene_landmarks(&f.path, &f.stem, keys, tools, &work, &|| false) {
                    Ok(tracks) => tracks.first().map(|(_, q)| index.search(q, MIN_SCORE)).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                {
                    let mut l = links.lock();
                    l.cutscenes.insert(f.rel.clone(), Analyzed { size: f.size, mtime: f.mtime, matches });
                    if d % 25 == 0 {
                        let _ = save_links(st, id, &l);
                    }
                }
                if d % 5 == 0 || d == todo.len() {
                    emit(app, st, Progress { game: slug.clone(), phase: "match".into(), done: d, total: todo.len() }, id);
                }
            });
        }
    });
    save_links(st, id, &links.into_inner())?;
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}

fn worker_count() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8)
}

pub fn label_key(id: GameId, key: &str) -> String {
    format!("{}:{key}", id.slug())
}

pub fn list(st: &AppState, id: GameId) -> MusicList {
    let links = load_links(st, id);
    let names: HashMap<String, String> = st
        .games
        .read()
        .get(&id)
        .map(|g| g.files.iter().map(|f| (f.rel.clone(), games::display_name(id, &f.stem))).collect())
        .unwrap_or_default();
    let mut used: HashMap<&str, Vec<UsedIn>> = HashMap::new();
    for (rel, a) in &links.cutscenes {
        for m in &a.matches {
            used.entry(m.track.as_str()).or_default().push(UsedIn {
                rel: rel.clone(),
                name: names.get(rel).cloned().unwrap_or_else(|| rel.clone()),
                at: m.at,
                until: m.until,
                track_at: m.track_at,
            });
        }
    }
    let labels = st.settings.read().music_labels.clone();
    let tracks = tracks(st, id)
        .into_iter()
        .map(|t| MusicItem {
            label: labels.get(&label_key(id, &t.key)).cloned().filter(|l| !l.trim().is_empty()),
            used_in: used.remove(t.key.as_str()).unwrap_or_default(),
            pck: t.pck_name(),
            id: t.entry.id,
            seconds: t.info.seconds(),
            channels: t.info.channels,
            key: t.key,
        })
        .collect();
    let cutscenes = st.games.read().get(&id).map_or(0, |g| g.files.len());
    MusicList { tracks, analyzed: links.cutscenes.len().min(cutscenes), cutscenes, busy: st.music_busy.get(id) }
}

/// Music matched in one cutscene.
pub fn for_cutscene(links: &Links, rel: &str) -> Vec<Match> {
    links.cutscenes.get(rel).map(|a| a.matches.clone()).unwrap_or_default()
}

fn find(st: &AppState, id: GameId, key: &str) -> Result<MusicTrack> {
    tracks(st, id).into_iter().find(|t| t.key == key).ok_or_else(|| anyhow::anyhow!("track {key} not found"))
}

fn safe(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() || "-_.() ".contains(c) { c } else { '_' }).collect::<String>().trim().to_string()
}

/// Decode a track to WAV with vgmstream.
fn decode_wav(t: &MusicTrack, tools: &media::Tools, out: &Path, cancel: &dyn Fn() -> bool) -> Result<()> {
    let dir = out.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let wem = dir.join(format!("{}.wem", t.entry.id));
    std::fs::write(&wem, wwise::read_entry(&t.pck, &t.entry)?)?;
    let mut cmd = Command::new(&tools.vgmstream);
    cmd.arg("-o").arg(out).arg(&wem);
    let r = media::run(&mut cmd, cancel);
    let _ = std::fs::remove_file(&wem);
    r?;
    if !out.is_file() {
        bail!("vgmstream could not decode {}", t.key);
    }
    Ok(())
}

/// A small Opus file for in-app playback (cached).
pub fn prepare(st: &AppState, id: GameId, key: &str) -> Result<PathBuf> {
    let t = find(st, id, key)?;
    let out = st.data_dir.join("cache").join(format!("music_{}", id.slug())).join(format!("{}.webm", safe(&t.key.replace('/', "_"))));
    if out.is_file() {
        return Ok(out);
    }
    let tools = st.tools();
    let wav = out.with_extension("wav");
    decode_wav(&t, &tools, &wav, &|| false)?;
    let part = out.with_extension("part.webm");
    let mut cmd = Command::new(&tools.ffmpeg);
    cmd.args(["-y", "-nostdin", "-v", "error", "-i"]).arg(&wav).args(["-c:a", "libopus", "-b:a", "160k"]).arg(&part);
    let r = media::run(&mut cmd, &|| false);
    let _ = std::fs::remove_file(&wav);
    r?;
    std::fs::rename(&part, &out)?;
    Ok(out)
}

/// Export one track as WAV or FLAC; returns the written path (None = skipped).
pub fn export(st: &AppState, id: GameId, key: &str, out_dir: &Path, format: &str, skip_existing: bool, cancel: &dyn Fn() -> bool) -> Result<Option<PathBuf>> {
    let t = find(st, id, key)?;
    let label = st.settings.read().music_labels.get(&label_key(id, key)).cloned().filter(|l| !l.trim().is_empty());
    let base = match label {
        Some(l) => format!("{} [{}]", safe(&l), t.entry.id),
        None => format!("{}_{}", t.pck.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), t.entry.id),
    };
    let ext = if format == "flac" { "flac" } else { "wav" };
    let out = out_dir.join(format!("{base}.{ext}"));
    if skip_existing && out.is_file() {
        return Ok(None);
    }
    let tools = st.tools();
    let wav = if ext == "wav" { out.with_extension("part.wav") } else { out.with_extension("tmp.wav") };
    decode_wav(&t, &tools, &wav, cancel)?;
    if ext == "flac" {
        let part = out.with_extension("part.flac");
        let mut cmd = Command::new(&tools.ffmpeg);
        cmd.args(["-y", "-nostdin", "-v", "error", "-i"]).arg(&wav).args(["-c:a", "flac"]).arg(&part);
        let r = media::run(&mut cmd, cancel);
        let _ = std::fs::remove_file(&wav);
        r?;
        std::fs::rename(&part, &out)?;
    } else {
        std::fs::rename(&wav, &out)?;
    }
    Ok(Some(out))
}

/// Audio "channel" number the UI uses for the clean BGM track.
pub const BGM_CHANNEL: u8 = 255;

/// Build the clean BGM track of a cutscene into `out_wav` (None = no music found).
pub fn bgm_track(st: &AppState, id: GameId, rel: &str, work: &Path, out_wav: &Path, cancel: &dyn Fn() -> bool) -> Result<Option<(PathBuf, media::AudioOut)>> {
    let matches = for_cutscene(&load_links(st, id), rel);
    if matches.is_empty() {
        return Ok(None);
    }
    let tracks = tracks(st, id);
    if !fingerprint::build_bgm(&matches, &tracks, &st.tools(), work, out_wav, cancel)? {
        return Ok(None);
    }
    Ok(Some((out_wav.to_path_buf(), media::AudioOut { channel: BGM_CHANNEL, lang: "zxx".into(), title: "BGM".into() })))
}

/// Save the clean music heard in a cutscene next to its exported video.
/// Returns how many files were written.
pub fn export_cutscene_music(st: &AppState, id: GameId, rel: &str, stem: &str, out_dir: &Path, skip_existing: bool, cancel: &dyn Fn() -> bool) -> Result<usize> {
    let matches = fingerprint::distinct_segments(&for_cutscene(&load_links(st, id), rel));
    let tracks = tracks(st, id);
    let labels = st.settings.read().music_labels.clone();
    let tools = st.tools();
    let mut n = 0;
    for m in matches {
        let Some(t) = tracks.iter().find(|t| t.key == m.track) else { continue };
        let name = labels.get(&label_key(id, &t.key)).map(|l| safe(l)).unwrap_or_else(|| format!("BGM {}", t.entry.id));
        let out = out_dir.join(format!("{stem} - {name}.flac"));
        if skip_existing && out.is_file() {
            continue;
        }
        let wav = out.with_extension("tmp.wav");
        decode_wav(t, &tools, &wav, cancel)?;
        let part = out.with_extension("part.flac");
        let mut cmd = Command::new(&tools.ffmpeg);
        cmd.args(["-y", "-nostdin", "-v", "error", "-i"]).arg(&wav).args(["-c:a", "flac"]).arg(&part);
        let r = media::run(&mut cmd, cancel);
        let _ = std::fs::remove_file(&wav);
        r?;
        std::fs::rename(&part, &out)?;
        n += 1;
    }
    Ok(n)
}
