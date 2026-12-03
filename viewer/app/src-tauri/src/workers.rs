//! Background work: thumbnail workers, the folder watcher, scans.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use usm_core::games::GameId;
use usm_core::media;

use crate::state::AppState;

#[derive(Clone, Serialize)]
pub struct ThumbEvent {
    pub game: String,
    pub rel: String,
    pub path: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct LibraryEvent {
    pub game: String,
    pub reason: String,
    pub new: usize,
    pub changed: usize,
    pub removed: usize,
    pub version: Option<String>,
    pub version_changed: bool,
}

pub fn spawn_thumb_workers(app: AppHandle, st: Arc<AppState>, n: usize) {
    for _ in 0..n {
        let app = app.clone();
        let st = st.clone();
        std::thread::spawn(move || loop {
            let job = {
                let mut q = st.thumbs.queue.lock();
                while q.is_empty() {
                    st.thumbs.cv.wait(&mut q);
                }
                q.pop_front().unwrap()
            };
            let file = st.find_file(job.game, &job.rel);
            let mut ev = ThumbEvent { game: job.game.slug().into(), rel: job.rel.clone(), path: None, error: None };
            if let Some(f) = file {
                let out = st.thumb_path(job.game, &f);
                if out.is_file() {
                    ev.path = Some(out.to_string_lossy().into_owned());
                } else {
                    let tools = st.tools();
                    let plan = {
                        let keys = st.keys_of(job.game);
                        media::plan(&f.path, &f.stem, &keys, &tools)
                    };
                    let r = plan.and_then(|p| media::thumbnail(&f.path, &p, &tools, &out, 480));
                    match r {
                        Ok(()) => ev.path = Some(out.to_string_lossy().into_owned()),
                        Err(e) => {
                            ev.error = Some(e.to_string());
                            st.thumbs.failed.lock().insert((job.game, job.rel.clone()));
                        }
                    }
                }
            }
            st.thumbs.pending.lock().remove(&(job.game, job.rel.clone()));
            let _ = app.emit("thumb", ev);
        });
    }
}

/// Scan one game and broadcast the result.
pub fn scan_and_emit(app: &AppHandle, st: &Arc<AppState>, id: GameId, reason: &str) {
    match st.scan_game(id) {
        Ok(summary) => {
            let s = summary.unwrap_or_default();
            let _ = app.emit(
                "library-updated",
                LibraryEvent {
                    game: id.slug().into(),
                    reason: reason.into(),
                    new: s.new.len(),
                    changed: s.changed.len(),
                    removed: s.removed.len(),
                    version: s.version.clone(),
                    version_changed: s.version_changed,
                },
            );
            if st.settings.read().prefetch_thumbs {
                let missing: Vec<String> = {
                    let games = st.games.read();
                    games
                        .get(&id)
                        .map(|g| g.files.iter().filter(|f| !st.thumb_path(id, f).is_file()).map(|f| f.rel.clone()).collect())
                        .unwrap_or_default()
                };
                st.enqueue_thumbs(id, missing, false);
            }
            if reason != "catalog" && st.games.read().get(&id).is_some_and(|g| g.install.is_some()) {
                // new videos need new keys right away; otherwise once a day is enough
                let hours = if s.new.is_empty() && s.changed.is_empty() { 24 } else { 1 };
                let (app, st) = (app.clone(), st.clone());
                std::thread::spawn(move || match crate::catalog::sync(&st, id, Duration::from_secs(hours * 3600)) {
                    Ok(true) => {
                        st.thumbs.failed.lock().retain(|(g, _)| *g != id);
                        scan_and_emit(&app, &st, id, "catalog");
                    }
                    Ok(false) => {}
                    Err(e) => {
                        let _ = app.emit("log", format!("key update {} failed: {e}", id.slug()));
                    }
                });
            }
            {
                let (app, st) = (app.clone(), st.clone());
                std::thread::spawn(move || {
                    crate::subtitles::refresh(&st, id);
                    let _ = app.emit("subtitles-updated", id.slug());
                });
            }
            if id == GameId::Zzz {
                let (app, st) = (app.clone(), st.clone());
                std::thread::spawn(move || {
                    let reload = || {
                        let _ = app.emit("music-updated", id.slug());
                    };
                    if crate::cue_audio::refresh(&st, id, reload) {
                        let _ = app.emit("music-updated", id.slug()); // reloads the list
                    }
                });
            }
            if st.settings.read().auto_music {
                let (app, st) = (app.clone(), st.clone());
                std::thread::spawn(move || {
                    if let Err(e) = crate::music::analyze(&app, &st, id) {
                        let _ = app.emit("log", format!("music analysis {} failed: {e}", id.slug()));
                    }
                });
            }
        }
        Err(e) => {
            let _ = app.emit("log", format!("scan {} failed: {e}", id.slug()));
        }
    }
}

/// Watches every game's video folders (+ install root for config.ini) and
/// rescans a game 3 s after its files stop changing. Re-armed by `rearm`.
pub struct WatchHub {
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    dirty: Arc<Mutex<Vec<(GameId, Instant)>>>,
}

impl WatchHub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { watcher: Mutex::new(None), dirty: Arc::new(Mutex::new(Vec::new())) })
    }

    pub fn start(self: &Arc<Self>, app: AppHandle, st: Arc<AppState>) {
        let hub = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(1000));
            let ready: Vec<GameId> = {
                let mut d = hub.dirty.lock();
                let now = Instant::now();
                let r: Vec<GameId> = d.iter().filter(|(_, t)| now.duration_since(*t) > Duration::from_secs(3)).map(|(g, _)| *g).collect();
                d.retain(|(g, _)| !r.contains(g));
                r
            };
            for g in ready {
                scan_and_emit(&app, &st, g, "watcher");
                hub.rearm(&st);
            }
        });
    }

    pub fn rearm(&self, st: &Arc<AppState>) {
        if !st.settings.read().auto_watch {
            *self.watcher.lock() = None;
            return;
        }
        let targets: Vec<(GameId, PathBuf, RecursiveMode)> = {
            let games = st.games.read();
            let mut t = Vec::new();
            for (id, g) in games.iter() {
                if let Some(inst) = &g.install {
                    t.push((*id, inst.root.clone(), RecursiveMode::NonRecursive));
                    for d in &inst.video_dirs {
                        t.push((*id, d.clone(), RecursiveMode::Recursive));
                    }
                    // a Video dir that does not exist yet may appear after an update
                    for rel in id.video_rel_dirs() {
                        let p = inst.data_dir.join(rel);
                        if !p.is_dir() {
                            if let Some(parent) = p.parent().filter(|pp| pp.is_dir()) {
                                t.push((*id, parent.to_path_buf(), RecursiveMode::NonRecursive));
                            }
                        }
                    }
                }
            }
            t
        };
        let map: Vec<(GameId, PathBuf)> = targets.iter().map(|(g, p, _)| (*g, p.clone())).collect();
        let dirty = self.dirty.clone();
        let handler = move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            if matches!(ev.kind, notify::EventKind::Access(_)) {
                return;
            }
            for path in &ev.paths {
                let lower = path.to_string_lossy().to_lowercase();
                let relevant = lower.ends_with(".usm") || lower.ends_with("config.ini") || lower.ends_with("video");
                if !relevant {
                    continue;
                }
                if let Some((g, _)) = map.iter().find(|(_, root)| path.starts_with(root)) {
                    let mut d = dirty.lock();
                    d.retain(|(x, _)| x != g);
                    d.push((*g, Instant::now()));
                }
            }
        };
        match notify::recommended_watcher(handler) {
            Ok(mut w) => {
                for (_, p, mode) in &targets {
                    let _ = w.watch(p, *mode);
                }
                *self.watcher.lock() = Some(w);
            }
            Err(_) => *self.watcher.lock() = None,
        }
    }
}

pub fn flag_fn(flag: &Arc<AtomicBool>) -> impl Fn() -> bool + '_ {
    move || flag.load(Ordering::SeqCst)
}
