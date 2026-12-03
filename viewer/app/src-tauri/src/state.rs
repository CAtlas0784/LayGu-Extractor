//! Settings, shared state, scanning and item DTOs.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use parking_lot::{Condvar, Mutex, RwLock};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use usm_core::games::{self, GameId, GameInstall, VideoFile};
use usm_core::keys::KeyStore;
use usm_core::library::{Library, UpdateSummary};
use usm_core::media::{self, Tools};
use usm_core::usm;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// slug -> install root override
    pub game_roots: HashMap<String, String>,
    pub ffmpeg: Option<String>,
    pub vgmstream: Option<String>,
    pub extra_key_dirs: Vec<String>,
    /// slug -> channel -> label
    pub audio_labels: HashMap<String, HashMap<String, String>>,
    /// slug -> preferred audio channel for playback
    pub preferred_audio: HashMap<String, u8>,
    pub language: String,
    pub export_dir: Option<String>,
    /// "mp4" or "mkv"
    pub export_format: String,
    /// Leave files that already exist in the export folder untouched.
    pub export_skip_existing: bool,
    /// Add the clean BGM track (matched music) to exported videos.
    pub export_bgm_track: bool,
    /// Also save each cutscene's matched music as FLAC next to the video.
    pub export_music_files: bool,
    /// Subtitle languages to put into exported videos (first = default).
    pub export_subtitles: Vec<String>,
    /// Also save each of those languages as an .srt file.
    pub export_srt: bool,
    /// Analyse music <-> cutscene links in the background after each scan.
    pub auto_music: bool,
    /// "<game>:<track key>" -> name given by the user
    pub music_labels: HashMap<String, String>,
    pub auto_watch: bool,
    pub prefetch_thumbs: bool,
    pub cache_limit_gb: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            game_roots: HashMap::new(),
            ffmpeg: None,
            vgmstream: None,
            extra_key_dirs: Vec::new(),
            audio_labels: HashMap::new(),
            preferred_audio: HashMap::new(),
            language: "th".into(),
            export_dir: None,
            export_format: "mp4".into(),
            export_skip_existing: true,
            export_bgm_track: true,
            export_music_files: false,
            export_subtitles: Vec::new(),
            export_srt: false,
            auto_music: true,
            music_labels: HashMap::new(),
            auto_watch: true,
            prefetch_thumbs: true,
            cache_limit_gb: 6.0,
        }
    }
}

#[derive(Default)]
pub struct GameState {
    pub install: Option<GameInstall>,
    pub files: Vec<VideoFile>,
    pub library: Library,
    pub last_summary: Option<UpdateSummary>,
}

pub struct ThumbJob {
    pub game: GameId,
    pub rel: String,
}

#[derive(Default)]
pub struct ThumbQueue {
    pub queue: Mutex<VecDeque<ThumbJob>>,
    pub pending: Mutex<HashSet<(GameId, String)>>,
    pub failed: Mutex<HashSet<(GameId, String)>>,
    pub cv: Condvar,
}

pub struct AppState {
    pub data_dir: PathBuf,
    pub repo_root: Option<PathBuf>,
    pub settings: RwLock<Settings>,
    pub keys: RwLock<HashMap<GameId, KeyStore>>,
    pub games: RwLock<HashMap<GameId, GameState>>,
    pub thumbs: ThumbQueue,
    pub jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub play_cancel: Mutex<Arc<AtomicBool>>,
    pub video_config: RwLock<HashMap<String, (i64, String)>>,
    pub scan_lock: Mutex<()>,
    pub music_busy: crate::music::Busy,
}

pub fn parse_game(s: &str) -> Result<GameId, String> {
    GameId::ALL.into_iter().find(|g| g.slug() == s).ok_or_else(|| format!("unknown game {s}"))
}

/// Walk up from the exe looking for the Python project root (holds the key sets).
fn find_repo_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent();
    while let Some(d) = dir {
        if d.join("assets").join("usm_keys.json").is_file() {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    None
}

fn first_file(cands: &[PathBuf]) -> Option<PathBuf> {
    cands.iter().find(|p| p.is_file()).cloned()
}

/// `name` in any directory on PATH.
fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|v| std::env::split_paths(&v).map(|d| d.join(name)).find(|p| p.is_file()))
}

impl AppState {
    pub fn new(data_dir: PathBuf) -> Arc<Self> {
        std::fs::create_dir_all(data_dir.join("keys")).ok();
        let settings: Settings = std::fs::read_to_string(data_dir.join("settings.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let repo_root = find_repo_root();
        let st = Arc::new(AppState {
            data_dir,
            repo_root,
            settings: RwLock::new(settings),
            keys: RwLock::new(HashMap::new()),
            games: RwLock::new(HashMap::new()),
            thumbs: ThumbQueue::default(),
            jobs: Mutex::new(HashMap::new()),
            play_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
            video_config: RwLock::new(HashMap::new()),
            scan_lock: Mutex::new(()),
            music_busy: Default::default(),
        });
        st.reload_keys();
        st.pin_tools();
        let vc_paths: Vec<PathBuf> = [Some(st.data_dir.clone()), st.repo_root.clone()]
            .into_iter()
            .flatten()
            .flat_map(|d| [d.join("VideoConfig.json"), d.join("assets").join("VideoConfig.json")])
            .collect();
        *st.video_config.write() = games::load_video_config(&vc_paths);
        st
    }

    pub fn save_settings(&self) -> anyhow::Result<()> {
        let s = self.settings.read().clone();
        std::fs::write(self.data_dir.join("settings.json"), serde_json::to_vec_pretty(&s)?)?;
        Ok(())
    }

    pub fn key_dirs(&self) -> Vec<PathBuf> {
        let mut v = vec![self.data_dir.join("keys")];
        for d in &self.settings.read().extra_key_dirs {
            v.push(PathBuf::from(d));
        }
        if let Some(r) = &self.repo_root {
            v.push(r.clone());
        }
        v
    }

    /// Where the downloaded release history of a game's videos is kept.
    pub fn history_path(&self, id: GameId) -> Option<PathBuf> {
        let none = matches!(id, GameId::NexusAnima | GameId::Hi3);
        (!none).then(|| self.data_dir.join("keys").join(format!("{}_history.json", id.biz())))
    }

    pub fn history(&self, id: GameId) -> Option<usm_core::history::History> {
        self.history_path(id).and_then(|p| usm_core::history::History::load(&p)).filter(|h| !h.is_empty())
    }

    pub fn reload_keys(&self) {
        let dirs = self.key_dirs();
        *self.keys.write() = GameId::ALL.into_iter().map(|id| (id, KeyStore::load(id, dirs.clone()))).collect();
    }

    pub fn keys_of(&self, id: GameId) -> KeyStore {
        self.keys.read().get(&id).cloned().unwrap_or_default()
    }

    pub fn user_key_file(&self, id: GameId) -> PathBuf {
        self.data_dir.join("keys").join(format!("{}-user-keys.json", id.slug()))
    }

    /// Remember the ffmpeg/vgmstream that were found in settings.json, so the
    /// app keeps working even if the place it found them later moves (e.g. the
    /// repository's config.json). A saved path that no longer exists is dropped.
    fn pin_tools(&self) {
        let t = self.tools();
        let pin = |slot: &mut Option<String>, found: &Path| -> bool {
            let saved_ok = slot.as_deref().map(|p| Path::new(p).is_file()).unwrap_or(false);
            if !saved_ok && found.is_file() {
                *slot = Some(found.to_string_lossy().into_owned());
                return true;
            }
            false
        };
        let changed = {
            let mut s = self.settings.write();
            let a = pin(&mut s.ffmpeg, &t.ffmpeg);
            let b = pin(&mut s.vgmstream, &t.vgmstream);
            a || b
        };
        if changed {
            let _ = self.save_settings();
        }
    }

    pub fn tools(&self) -> Tools {
        let s = self.settings.read();
        let local = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
        let repo_cfg: Option<serde_json::Value> = self
            .repo_root
            .as_ref()
            .and_then(|r| {
                std::fs::read_to_string(r.join("legacy").join("config.json"))
                    .or_else(|_| std::fs::read_to_string(r.join("config.json")))
                    .ok()
            })
            .and_then(|t| serde_json::from_str(&t).ok());
        let cfg = |k: &str| repo_cfg.as_ref().and_then(|v| v.get(k)).and_then(|v| v.as_str()).map(PathBuf::from);
        let bundled = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("tools")));
        let mut ff = vec![];
        if let Some(p) = &s.ffmpeg {
            ff.push(PathBuf::from(p));
        }
        if let Some(b) = &bundled {
            ff.push(b.join("ffmpeg.exe"));
        }
        ff.push(local.join("LayguViewer").join("tools").join("ffmpeg.exe"));
        if let Some(p) = cfg("ffmpeg") {
            ff.push(p);
        }
        let mut vg = vec![];
        if let Some(p) = &s.vgmstream {
            vg.push(PathBuf::from(p));
        }
        if let Some(b) = &bundled {
            vg.push(b.join("vgmstream-cli.exe"));
        }
        vg.push(local.join("LayguViewer").join("tools").join("vgmstream-cli.exe"));
        if let Some(p) = cfg("vgmstream") {
            vg.push(p);
        }
        vg.push(local.join("PreloadPeeking").join("tools").join("vgmstream-r2168").join("vgmstream-cli.exe"));
        ff.extend(on_path("ffmpeg.exe"));
        vg.extend(on_path("vgmstream-cli.exe"));
        Tools {
            ffmpeg: first_file(&ff).unwrap_or_else(|| PathBuf::from("ffmpeg.exe")),
            vgmstream: first_file(&vg).unwrap_or_else(|| PathBuf::from("vgmstream-cli.exe")),
        }
    }

    pub fn library_path(&self, id: GameId) -> PathBuf {
        self.data_dir.join(format!("library-{}.json", id.slug()))
    }

    pub fn file_key(f: &VideoFile) -> String {
        let mut h = Sha1::new();
        h.update(format!("{}|{}|{}", f.rel, f.size, f.mtime).as_bytes());
        hex::encode(&h.finalize()[..8])
    }

    pub fn thumb_path(&self, id: GameId, f: &VideoFile) -> PathBuf {
        self.data_dir.join("thumbs").join(id.slug()).join(format!("{}.jpg", Self::file_key(f)))
    }

    pub fn cache_path(&self, id: GameId, f: &VideoFile, channel: Option<u8>, ext: &str) -> PathBuf {
        let ch = channel.map(|c| c.to_string()).unwrap_or_else(|| "v".into());
        self.data_dir.join("cache").join(id.slug()).join(format!("{}_{ch}.{ext}", Self::file_key(f)))
    }

    pub fn find_file(&self, id: GameId, rel: &str) -> Option<VideoFile> {
        self.games.read().get(&id).and_then(|g| g.files.iter().find(|f| f.rel == rel).cloned())
    }

    pub fn audio_labels(&self, id: GameId) -> HashMap<String, String> {
        self.settings.read().audio_labels.get(id.slug()).cloned().unwrap_or_default()
    }

    /// Detect, scan, diff against the library, inspect new files, persist.
    pub fn scan_game(&self, id: GameId) -> anyhow::Result<Option<UpdateSummary>> {
        let _guard = self.scan_lock.lock();
        let root = self.settings.read().game_roots.get(id.slug()).cloned();
        let install = games::detect(id, root.as_deref().map(Path::new));
        let Some(install) = install else {
            self.games.write().insert(id, GameState::default());
            return Ok(None);
        };
        let files = games::scan(&install);
        let mut library = Library::load(&self.library_path(id));
        let summary = {
            let keys = self.keys_of(id);
            let kv = |stem: &str| if id == GameId::Hsr { keys.first_version(stem) } else { None };
            library.update(&files, install.version.as_deref(), &kv)
        };
        // Release history (hoyo-files) dates each file exactly, including the
        // versions the local evidence above cannot tell apart.
        if let Some(h) = self.history(id) {
            for f in &files {
                if let (Some(d), Some(e)) = (h.date(&f.rel, f.size), library.entries.get_mut(&f.rel)) {
                    e.first_seen_version = Some(d.first);
                    e.changed_version = d.changed;
                }
            }
        }
        // inspect files whose header facts are not cached yet (4 threads)
        let todo: Vec<&VideoFile> = files
            .iter()
            .filter(|f| library.entries.get(&f.rel).map(|e| e.info.is_none()).unwrap_or(true))
            .collect();
        if !todo.is_empty() {
            let results: Mutex<Vec<(String, usm::UsmInfo)>> = Mutex::new(Vec::new());
            let chunks: Vec<_> = todo.chunks(todo.len().div_ceil(4)).collect();
            std::thread::scope(|s| {
                for ch in chunks {
                    let results = &results;
                    s.spawn(move || {
                        for f in ch {
                            if let Ok(i) = usm::inspect(&f.path) {
                                results.lock().push((f.rel.clone(), i));
                            }
                        }
                    });
                }
            });
            for (rel, info) in results.into_inner() {
                if let Some(e) = library.entries.get_mut(&rel) {
                    e.info = Some(info);
                }
            }
        }
        library.save(&self.library_path(id))?;
        let mut games = self.games.write();
        games.insert(id, GameState { install: Some(install), files, library, last_summary: Some(summary.clone()) });
        Ok(Some(summary))
    }

    pub fn items(&self, id: GameId) -> Vec<Item> {
        // takes the games lock itself
        let music = crate::music::load_links(self, id);
        let games = self.games.read();
        let Some(g) = games.get(&id) else { return vec![] };
        let all_keys = self.keys.read();
        let Some(keys) = all_keys.get(&id) else { return vec![] };
        let vc = self.video_config.read();
        let labels = self.audio_labels(id);
        g.files
            .iter()
            .map(|f| {
                let e = g.library.entries.get(&f.rel);
                let info = e.and_then(|e| e.info.clone()).unwrap_or_default();
                let res = keys.resolve_file(&f.path);
                let status = media::quick_status(&info, &res);
                let thumb = self.thumb_path(id, f);
                Item {
                    rel: f.rel.clone(),
                    stem: f.stem.clone(),
                    name: games::display_name(id, &f.stem),
                    category: games::category(id, f).into(),
                    chapter: games::chapter(id, f),
                    size: f.size,
                    mtime: f.mtime,
                    first_seen_version: e.and_then(|e| e.first_seen_version.clone()),
                    changed_version: e.and_then(|e| e.changed_version.clone()),
                    baseline: e.map(|e| e.baseline).unwrap_or(false),
                    is_new: g.library.is_new(&f.rel),
                    encryption: info.encryption.clone(),
                    key_status: status,
                    key_source: res.provenance(),
                    codec: info.video_codec.map(|c| format!("{c:?}").to_lowercase()),
                    audio: info
                        .audio_channels
                        .iter()
                        .copied()
                        .chain(if info.audio_channels.is_empty() { crate::cue_audio::channels(id, &f.stem) } else { vec![] })
                        .map(|c| {
                            let (lang, title) = id.audio_label(c, &labels);
                            AudioChannel { channel: c, lang, title }
                        })
                        .collect(),
                    video_id: vc.get(&f.stem.to_lowercase()).filter(|_| id == GameId::Hsr).map(|v| v.0),
                    caption: vc.get(&f.stem.to_lowercase()).filter(|_| id == GameId::Hsr).map(|v| v.1.clone()).filter(|c| !c.is_empty()),
                    thumb: thumb.is_file().then(|| thumb.to_string_lossy().into_owned()),
                    thumb_failed: self.thumbs.failed.lock().contains(&(id, f.rel.clone())),
                    music: crate::music::for_cutscene(&music, &f.rel),
                    music_possible: crate::music::possible_for(&music, &f.rel),
                    music_analyzed: music.cutscenes.get(&f.rel).is_some_and(|a| a.size == f.size && a.mtime == f.mtime),
                }
            })
            .collect()
    }

    // ---- thumbnails ----
    pub fn enqueue_thumbs(&self, id: GameId, rels: Vec<String>, front: bool) {
        let mut pending = self.thumbs.pending.lock();
        let failed = self.thumbs.failed.lock();
        let mut q = self.thumbs.queue.lock();
        let mut added = 0;
        for rel in rels.into_iter().rev() {
            let k = (id, rel.clone());
            if failed.contains(&k) {
                continue;
            }
            if pending.contains(&k) {
                if front {
                    // bump priority: move to the front
                    if let Some(pos) = q.iter().position(|j| j.game == id && j.rel == rel) {
                        let j = q.remove(pos).unwrap();
                        q.push_front(j);
                    }
                }
                continue;
            }
            pending.insert(k);
            let job = ThumbJob { game: id, rel };
            if front {
                q.push_front(job);
            } else {
                q.push_back(job);
            }
            added += 1;
        }
        if added > 0 || front {
            self.thumbs.cv.notify_all();
        }
    }

    pub fn new_job(&self) -> (String, Arc<AtomicBool>) {
        let id = format!("job{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
        let flag = Arc::new(AtomicBool::new(false));
        self.jobs.lock().insert(id.clone(), flag.clone());
        (id, flag)
    }

    pub fn cancel_job(&self, id: &str) {
        if let Some(f) = self.jobs.lock().get(id) {
            f.store(true, Ordering::SeqCst);
        }
    }

    /// Keep the preview cache under the configured size (LRU by mtime).
    pub fn prune_cache(&self) {
        let limit = (self.settings.read().cache_limit_gb * 1024.0 * 1024.0 * 1024.0) as u64;
        let root = self.data_dir.join("cache");
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
        for g in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            for f in std::fs::read_dir(g.path()).into_iter().flatten().flatten() {
                if let Ok(m) = f.metadata() {
                    files.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), f.path()));
                }
            }
        }
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        files.sort_by_key(|f| f.0);
        for (_, len, p) in files {
            if total <= limit {
                break;
            }
            if std::fs::remove_file(&p).is_ok() {
                total -= len;
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioChannel {
    pub channel: u8,
    pub lang: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub rel: String,
    pub stem: String,
    pub name: String,
    pub category: String,
    pub chapter: Option<String>,
    pub size: u64,
    pub mtime: u64,
    pub first_seen_version: Option<String>,
    pub changed_version: Option<String>,
    pub baseline: bool,
    pub is_new: bool,
    pub encryption: String,
    pub key_status: media::KeyStatus,
    pub key_source: String,
    pub codec: Option<String>,
    pub audio: Vec<AudioChannel>,
    pub video_id: Option<i64>,
    pub caption: Option<String>,
    pub thumb: Option<String>,
    pub thumb_failed: bool,
    /// Music tracks heard in this cutscene (from the music analysis).
    pub music: Vec<usm_core::fingerprint::Match>,
    /// Track keys that only match the video length (a guess, see music.rs).
    pub music_possible: Vec<String>,
    pub music_analyzed: bool,
}
