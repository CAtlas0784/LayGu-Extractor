#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod media_protocol;
mod music;
mod state;
mod subtitles;
mod workers;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use usm_core::games::GameId;
use usm_core::media::{self, Container};

use state::{parse_game, AppState, Item, Settings};
use workers::{flag_fn, scan_and_emit, WatchHub};

type St<'a> = State<'a, Arc<AppState>>;
type Hub<'a> = State<'a, Arc<WatchHub>>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[derive(Serialize)]
struct GameInfo {
    id: String,
    title: String,
    installed: bool,
    root: Option<String>,
    version: Option<String>,
    video_dirs: Vec<String>,
    count: usize,
    new_count: usize,
    last_new: usize,
    last_changed: usize,
    version_changed: bool,
}

#[tauri::command]
fn list_games(st: St) -> Vec<GameInfo> {
    let games = st.games.read();
    GameId::ALL
        .iter()
        .map(|id| {
            let g = games.get(id);
            let inst = g.and_then(|g| g.install.as_ref());
            let new_count = g.map(|g| g.files.iter().filter(|f| g.library.is_new(&f.rel)).count()).unwrap_or(0);
            let sum = g.and_then(|g| g.last_summary.as_ref());
            GameInfo {
                id: id.slug().into(),
                title: id.title().into(),
                installed: inst.is_some(),
                root: inst.map(|i| i.root.to_string_lossy().into_owned()),
                version: inst.and_then(|i| i.version.clone()),
                video_dirs: inst.map(|i| i.video_dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect()).unwrap_or_default(),
                count: g.map(|g| g.files.len()).unwrap_or(0),
                new_count,
                last_new: sum.map(|s| s.new.len()).unwrap_or(0),
                last_changed: sum.map(|s| s.changed.len()).unwrap_or(0),
                version_changed: sum.map(|s| s.version_changed).unwrap_or(false),
            }
        })
        .collect()
}

#[tauri::command]
async fn scan(app: AppHandle, st: St<'_>, hub: Hub<'_>, game: Option<String>) -> Result<(), String> {
    let ids: Vec<GameId> = match game {
        Some(g) => vec![parse_game(&g)?],
        None => GameId::ALL.to_vec(),
    };
    let st = st.inner().clone();
    let hub = hub.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        for id in ids {
            scan_and_emit(&app, &st, id, "manual");
        }
        hub.rearm(&st);
    })
    .await
    .map_err(err)
}

#[tauri::command]
fn list_items(st: St, game: String) -> Result<Vec<Item>, String> {
    Ok(st.items(parse_game(&game)?))
}

#[tauri::command]
fn request_thumbs(st: St, game: String, rels: Vec<String>) -> Result<(), String> {
    st.enqueue_thumbs(parse_game(&game)?, rels, true);
    Ok(())
}

#[derive(Serialize)]
struct PlayInfo {
    path: String,
    codec: String,
    plan: String,
    channel: Option<u8>,
    cached: bool,
}

#[tauri::command]
async fn prepare_play(st: St<'_>, game: String, rel: String, channel: Option<u8>) -> Result<PlayInfo, String> {
    let id = parse_game(&game)?;
    let st = st.inner().clone();
    // cancel whichever preview is still being prepared
    let flag = Arc::new(AtomicBool::new(false));
    {
        let mut cur = st.play_cancel.lock();
        cur.store(true, Ordering::SeqCst);
        *cur = flag.clone();
    }
    tauri::async_runtime::spawn_blocking(move || -> Result<PlayInfo, String> {
        let f = st.find_file(id, &rel).ok_or("file not in library (rescan)")?;
        let info = st.games.read().get(&id).and_then(|g| g.library.entries.get(&rel).and_then(|e| e.info.clone())).unwrap_or_default();
        let codec = info.video_codec.unwrap_or(usm_core::usm::VideoCodec::H264);
        let ext = media::output_ext(codec, Container::Preview);
        let ch = if info.audio_channels.is_empty() {
            None
        } else {
            Some(channel.filter(|c| info.audio_channels.contains(c)).unwrap_or(info.audio_channels[0]))
        };
        let out = st.cache_path(id, &f, ch, ext);
        if out.is_file() {
            // touch for LRU
            let _ = std::fs::File::options().append(true).open(&out).and_then(|fh| fh.set_modified(std::time::SystemTime::now()));
            return Ok(PlayInfo { path: out.to_string_lossy().into_owned(), codec: ext.into(), plan: "cached".into(), channel: ch, cached: true });
        }
        let tools = st.tools();
        if !tools.ok() {
            return Err(format!("ffmpeg / vgmstream not found (ffmpeg: {}, vgmstream: {}) — set them in Settings", tools.ffmpeg.display(), tools.vgmstream.display()));
        }
        let keys = st.keys.read().clone();
        let plan = media::plan(&f.path, &f.stem, &keys, &tools).map_err(err)?;
        let labels = st.audio_labels(id);
        let label_fn = |c: u8| id.audio_label(c, &labels);
        let cancel = flag_fn(&flag);
        let chans: Vec<u8> = ch.into_iter().collect();
        media::render(&f.path, &f.stem, &plan, &tools, &out, Container::Preview, Some(&chans), &label_fn, &cancel).map_err(err)?;
        st.prune_cache();
        Ok(PlayInfo { path: out.to_string_lossy().into_owned(), codec: ext.into(), plan: plan.label, channel: ch, cached: false })
    })
    .await
    .map_err(err)?
}

#[derive(Clone, Serialize)]
struct ExportProgress {
    job: String,
    done: usize,
    total: usize,
    current: String,
    ok: usize,
    /// Already present in the destination and left untouched.
    skipped: usize,
    failed: Vec<String>,
    finished: bool,
    out_dir: String,
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn export_items(
    app: AppHandle,
    st: St,
    game: String,
    rels: Vec<String>,
    out_dir: String,
    format: String,
    skip_existing: bool,
    include_bgm: bool,
    music_files: bool,
    subtitle_langs: Vec<String>,
    subtitle_files: bool,
) -> Result<String, String> {
    let id = parse_game(&game)?;
    let st = st.inner().clone();
    let (job, flag) = st.new_job();
    let job_id = job.clone();
    std::thread::spawn(move || {
        let container = if format == "mkv" { Container::ExportMkv } else { Container::ExportMp4 };
        let ext = if format == "mkv" { "mkv" } else { "mp4" };
        let tools = st.tools();
        let labels = st.audio_labels(id);
        let label_fn = |c: u8| id.audio_label(c, &labels);
        let cancel = flag_fn(&flag);
        let subs = (!subtitle_langs.is_empty()).then(|| subtitles::refresh(&st, id));
        let font = subs.as_ref().and_then(|_| subtitles::font(&st, id));
        let mut p = ExportProgress { job: job.clone(), done: 0, total: rels.len(), current: String::new(), ok: 0, skipped: 0, failed: vec![], finished: false, out_dir: out_dir.clone() };
        for rel in &rels {
            if cancel() {
                break;
            }
            p.current = rel.clone();
            let _ = app.emit("export-progress", p.clone());
            // Files go straight into the folder the user picked (no hidden
            // per-game subfolder), named by the game's own file stem.
            let r = (|| -> anyhow::Result<bool> {
                let f = st.find_file(id, rel).ok_or_else(|| anyhow::anyhow!("not in library"))?;
                let out = Path::new(&out_dir).join(format!("{}.{ext}", f.stem));
                if music_files {
                    music::export_cutscene_music(&st, id, rel, &f.stem, Path::new(&out_dir), skip_existing, &cancel)?;
                }
                if let Some(c) = subs.as_ref().filter(|_| subtitle_files) {
                    subtitles::export_sidecars(c, &f.stem, &subtitle_langs, Path::new(&out_dir), skip_existing)?;
                }
                if skip_existing && out.is_file() {
                    return Ok(false);
                }
                let keys = st.keys.read().clone();
                let plan = media::plan(&f.path, &f.stem, &keys, &tools)?;
                let work = st.data_dir.join("music").join("work").join(format!("export-{}", id.slug()));
                let extra: Vec<_> = if include_bgm { music::bgm_track(&st, id, rel, &work, &work.join("bgm.wav"), &cancel)?.into_iter().collect() } else { vec![] };
                let tracks = match &subs {
                    Some(c) => subtitles::export_tracks(c, &f.stem, &subtitle_langs, container == Container::ExportMkv, font.clone(), &work)?,
                    None => Default::default(),
                };
                let r = media::render_with(&f.path, &f.stem, &plan, &tools, &out, container, None, &label_fn, &extra, &tracks, &cancel);
                let _ = std::fs::remove_dir_all(&work);
                r?;
                Ok(true)
            })();
            match r {
                Ok(true) => p.ok += 1,
                Ok(false) => p.skipped += 1,
                Err(e) => p.failed.push(format!("{rel}: {e}")),
            }
            p.done += 1;
        }
        p.finished = true;
        p.current.clear();
        let _ = app.emit("export-progress", p);
        st.jobs.lock().remove(&job);
    });
    Ok(job_id)
}

#[tauri::command]
async fn list_music(st: St<'_>, game: String) -> Result<music::MusicList, String> {
    let id = parse_game(&game)?;
    let st = st.inner().clone();
    tauri::async_runtime::spawn_blocking(move || music::list(&st, id)).await.map_err(err)
}

/// Start (or continue) the music analysis for a game in the background.
#[tauri::command]
fn analyze_music(app: AppHandle, st: St, game: String) -> Result<(), String> {
    let id = parse_game(&game)?;
    let st = st.inner().clone();
    std::thread::spawn(move || {
        if let Err(e) = music::analyze(&app, &st, id) {
            let _ = app.emit("log", format!("music analysis {} failed: {e}", id.slug()));
        }
    });
    Ok(())
}

#[tauri::command]
async fn prepare_music(st: St<'_>, game: String, key: String) -> Result<String, String> {
    let id = parse_game(&game)?;
    let st = st.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let p = music::prepare(&st, id, &key).map_err(err)?;
        st.prune_cache();
        Ok(p.to_string_lossy().into_owned())
    })
    .await
    .map_err(err)?
}

/// Clean BGM of a cutscene as an audio file, played in sync with the preview.
#[tauri::command]
async fn prepare_bgm(st: St<'_>, game: String, rel: String) -> Result<String, String> {
    let id = parse_game(&game)?;
    let st = st.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let f = st.find_file(id, &rel).ok_or("file not in library (rescan)")?;
        let out = st.cache_path(id, &f, Some(music::BGM_CHANNEL), "webm");
        if out.is_file() {
            return Ok(out.to_string_lossy().into_owned());
        }
        let work = st.data_dir.join("music").join("work").join(format!("play-{}", id.slug()));
        let r = (|| -> Result<(), String> {
            let (wav, _) = music::bgm_track(&st, id, &rel, &work, &work.join("bgm.wav"), &|| false).map_err(err)?.ok_or("no music found for this cutscene")?;
            let tools = st.tools();
            std::fs::create_dir_all(out.parent().unwrap()).map_err(err)?;
            let part = out.with_extension("part.webm");
            let mut cmd = std::process::Command::new(&tools.ffmpeg);
            cmd.args(["-y", "-nostdin", "-v", "error", "-i"]).arg(&wav).args(["-c:a", "libopus", "-b:a", "160k"]).arg(&part);
            media::run(&mut cmd, &|| false).map_err(err)?;
            std::fs::rename(&part, &out).map_err(err)
        })();
        let _ = std::fs::remove_dir_all(&work);
        r?;
        st.prune_cache();
        Ok(out.to_string_lossy().into_owned())
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn get_subtitles(st: St<'_>, game: String, rel: Option<String>, lang: Option<String>) -> Result<subtitles::Subtitles, String> {
    let id = parse_game(&game)?;
    let st = st.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // without a video this only lists the languages (export dialog)
        let stem = rel.and_then(|r| st.find_file(id, &r)).map(|f| f.stem).unwrap_or_default();
        subtitles::get(&st, id, &stem, lang.as_deref())
    })
    .await
    .map_err(err)
}

#[tauri::command]
async fn subtitle_font(st: St<'_>, game: String) -> Result<Option<String>, String> {
    let id = parse_game(&game)?;
    let st = st.inner().clone();
    tauri::async_runtime::spawn_blocking(move || subtitles::font(&st, id).map(|p| p.to_string_lossy().into_owned())).await.map_err(err)
}

#[tauri::command]
fn set_music_label(st: St, game: String, key: String, label: String) -> Result<(), String> {
    let id = parse_game(&game)?;
    {
        let mut s = st.settings.write();
        let k = music::label_key(id, &key);
        if label.trim().is_empty() {
            s.music_labels.remove(&k);
        } else {
            s.music_labels.insert(k, label.trim().to_string());
        }
    }
    st.save_settings().map_err(err)
}

#[tauri::command]
fn export_music(app: AppHandle, st: St, game: String, keys: Vec<String>, out_dir: String, format: String, skip_existing: bool) -> Result<String, String> {
    let id = parse_game(&game)?;
    let st = st.inner().clone();
    let (job, flag) = st.new_job();
    let job_id = job.clone();
    std::thread::spawn(move || {
        let cancel = flag_fn(&flag);
        let mut p = ExportProgress { job: job.clone(), done: 0, total: keys.len(), current: String::new(), ok: 0, skipped: 0, failed: vec![], finished: false, out_dir: out_dir.clone() };
        let _ = std::fs::create_dir_all(&out_dir);
        for key in &keys {
            if cancel() {
                break;
            }
            p.current = key.clone();
            let _ = app.emit("export-progress", p.clone());
            match music::export(&st, id, key, Path::new(&out_dir), &format, skip_existing, &cancel) {
                Ok(Some(_)) => p.ok += 1,
                Ok(None) => p.skipped += 1,
                Err(e) => p.failed.push(format!("{key}: {e}")),
            }
            p.done += 1;
        }
        p.finished = true;
        p.current.clear();
        let _ = app.emit("export-progress", p);
        st.jobs.lock().remove(&job);
    });
    Ok(job_id)
}

#[tauri::command]
fn cancel_job(st: St, job: String) {
    st.cancel_job(&job);
}

#[tauri::command]
fn get_settings(st: St) -> Settings {
    st.settings.read().clone()
}

#[derive(Serialize)]
struct ToolsInfo {
    ffmpeg: String,
    vgmstream: String,
    ffmpeg_ok: bool,
    vgmstream_ok: bool,
    data_dir: String,
    repo_root: Option<String>,
    key_dirs: Vec<String>,
}

#[tauri::command]
fn tools_info(st: St) -> ToolsInfo {
    let t = st.tools();
    ToolsInfo {
        ffmpeg_ok: t.ffmpeg.is_file(),
        vgmstream_ok: t.vgmstream.is_file(),
        ffmpeg: t.ffmpeg.to_string_lossy().into_owned(),
        vgmstream: t.vgmstream.to_string_lossy().into_owned(),
        data_dir: st.data_dir.to_string_lossy().into_owned(),
        repo_root: st.repo_root.as_ref().map(|p| p.to_string_lossy().into_owned()),
        key_dirs: st.key_dirs().iter().map(|p| p.to_string_lossy().into_owned()).collect(),
    }
}

#[tauri::command]
async fn save_settings(app: AppHandle, st: St<'_>, hub: Hub<'_>, settings: Settings) -> Result<(), String> {
    let roots_changed = st.settings.read().game_roots != settings.game_roots;
    let keys_changed = st.settings.read().extra_key_dirs != settings.extra_key_dirs;
    *st.settings.write() = settings;
    st.save_settings().map_err(err)?;
    let st = st.inner().clone();
    let hub = hub.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if keys_changed {
            st.reload_keys();
        }
        if roots_changed {
            for id in GameId::ALL {
                scan_and_emit(&app, &st, id, "settings");
            }
        }
        hub.rearm(&st);
    })
    .await
    .map_err(err)
}

#[derive(Serialize)]
struct KeyInfo {
    counts: usm_core::keys::KeyCounts,
    catalog_file: Option<String>,
    catalog_updated: Option<u64>,
}

fn key_info_of(st: &AppState) -> KeyInfo {
    let p = st.data_dir.join("keys").join("hkrpg_keys.json");
    let updated = std::fs::metadata(&p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
    KeyInfo { counts: st.keys.read().counts(), catalog_file: p.is_file().then(|| p.to_string_lossy().into_owned()), catalog_updated: updated }
}

#[tauri::command]
fn key_info(st: St) -> KeyInfo {
    key_info_of(&st)
}

#[tauri::command]
fn import_keys(st: St, path: String) -> Result<String, String> {
    let store = st.user_key_file();
    let mut ks = st.keys.write();
    let (acc, off) = ks.import_user_keys(Path::new(&path), &store).map_err(err)?;
    drop(ks);
    st.reload_keys();
    Ok(format!("{acc}/{off}"))
}

const CATALOG_URLS: &[&str] = &[
    "https://raw.githubusercontent.com/Furina1027/hoyo-files/main/pkg_version/usm/hkrpg_keys.json",
    "https://raw.githubusercontent.com/Furina1027/hoyo-files/master/pkg_version/usm/hkrpg_keys.json",
];

/// Download the community HSR key table. Accepted only if it parses as a
/// `{stem: "16hex" | {aes, audio}}` object; AES entries are still verified
/// per file by the playback oracle before use.
pub fn refresh_catalog(st: &AppState) -> Result<usize, String> {
    let mut last = String::new();
    for url in CATALOG_URLS {
        match ureq::get(url).timeout(std::time::Duration::from_secs(30)).call() {
            Ok(resp) => {
                let body = resp.into_string().map_err(err)?;
                let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("catalog is not JSON: {e}"))?;
                let obj = v.as_object().ok_or("catalog is not an object")?;
                let valid = obj
                    .values()
                    .filter(|e| match e {
                        serde_json::Value::String(s) => s.len() == 16 && u64::from_str_radix(s, 16).is_ok(),
                        serde_json::Value::Object(o) => o.get("aes").and_then(|a| a.as_str()).map(|a| a.len() == 32).unwrap_or(false),
                        _ => false,
                    })
                    .count();
                if valid < obj.len() / 2 || valid == 0 {
                    return Err("catalog shape not recognised; kept the old one".into());
                }
                let dst = st.data_dir.join("keys").join("hkrpg_keys.json");
                let tmp = dst.with_extension("json.tmp");
                std::fs::write(&tmp, body).map_err(err)?;
                std::fs::rename(&tmp, &dst).map_err(err)?;
                st.reload_keys();
                return Ok(valid);
            }
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("download failed: {last}"))
}

const HISTORY_URLS: &[(&str, bool)] = &[
    ("https://raw.githubusercontent.com/Furina1027/hoyo-files/main/pkg_version/usm/hkrpg_history.json", false),
    ("https://api.github.com/repos/Furina1027/hoyo-files/contents/pkg_version/usm/hkrpg_history.json", true),
];

/// Download the per-file release history used for version labels. Kept only
/// if it parses and covers a real install's worth of files.
pub fn refresh_history(st: &AppState) -> Result<usize, String> {
    let dst = st.history_path(GameId::Hsr).ok_or("no history for this game")?;
    let mut last = String::new();
    for (url, api) in HISTORY_URLS {
        let mut req = ureq::get(url).timeout(std::time::Duration::from_secs(60)).set("User-Agent", "laygu-viewer");
        if *api {
            req = req.set("Accept", "application/vnd.github.raw");
        }
        match req.call() {
            Ok(resp) => {
                let body = resp.into_string().map_err(err)?;
                let n = usm_core::history::History::parse(&body).map_or(0, |h| h.len());
                if n < 200 {
                    last = format!("{url}: history shape not recognised");
                    continue;
                }
                std::fs::create_dir_all(dst.parent().unwrap()).map_err(err)?;
                let tmp = dst.with_extension("json.tmp");
                std::fs::write(&tmp, body).map_err(err)?;
                std::fs::rename(&tmp, &dst).map_err(err)?;
                return Ok(n);
            }
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("download failed: {last}"))
}

/// Refresh the history when missing or a day old; true if it changed.
fn history_stale(st: &AppState) -> bool {
    let Some(p) = st.history_path(GameId::Hsr) else { return false };
    let age = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    age.map_or(true, |a| a > std::time::Duration::from_secs(24 * 3600))
}

#[tauri::command]
async fn refresh_keys(st: St<'_>) -> Result<KeyInfo, String> {
    let st = st.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        refresh_catalog(&st)?;
        let _ = refresh_history(&st);
        // keys changed: allow failed thumbnails to retry
        st.thumbs.failed.lock().clear();
        Ok(key_info_of(&st))
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn reveal(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    let mut cmd = std::process::Command::new("explorer");
    if p.is_file() {
        cmd.arg(format!("/select,{}", p.display()));
    } else {
        cmd.arg(&p);
    }
    cmd.spawn().map(|_| ()).map_err(err)
}

#[tauri::command]
fn ui_log(st: St, msg: String) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(st.data_dir.join("ui.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

#[tauri::command]
fn clear_cache(st: St, what: String) -> Result<(), String> {
    let dir = match what.as_str() {
        "thumbs" => st.data_dir.join("thumbs"),
        _ => st.data_dir.join("cache"),
    };
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(err)?;
    }
    st.thumbs.failed.lock().clear();
    Ok(())
}

fn main() {
    tauri::Builder::default()
        // a second launch focuses the running window instead of starting a
        // competing instance that would write the same library files
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("media", |ctx, req, responder| {
            let root = ctx.app_handle().state::<Arc<AppState>>().data_dir.clone();
            std::thread::spawn(move || responder.respond(media_protocol::handle(&root, req)));
        })
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let st = AppState::new(data_dir);
            let hub = WatchHub::new();
            app.manage(st.clone());
            app.manage(hub.clone());
            let handle = app.handle().clone();
            workers::spawn_thumb_workers(handle.clone(), st.clone(), 2);
            hub.start(handle.clone(), st.clone());
            // initial scan of every game, then start watching
            std::thread::spawn(move || {
                for id in GameId::ALL {
                    scan_and_emit(&handle, &st, id, "startup");
                }
                hub.rearm(&st);
                // version labels: fetch the release history in the background,
                // then re-label without waiting for the next file change
                if history_stale(&st) && refresh_history(&st).is_ok() {
                    scan_and_emit(&handle, &st, GameId::Hsr, "history");
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_games,
            scan,
            list_items,
            request_thumbs,
            prepare_play,
            export_items,
            get_subtitles,
            subtitle_font,
            cancel_job,
            get_settings,
            save_settings,
            tools_info,
            key_info,
            import_keys,
            refresh_keys,
            reveal,
            ui_log,
            clear_cache,
            list_music,
            analyze_music,
            prepare_music,
            set_music_label,
            prepare_bgm,
            export_music
        ])
        .run(tauri::generate_context!())
        .expect("error while running Laygu Viewer");
}
