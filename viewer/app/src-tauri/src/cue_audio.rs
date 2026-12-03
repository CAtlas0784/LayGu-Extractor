//! Keeps the list of sounds that go with Zenless Zone Zero videos (which are
//! silent files) and turns them into audio tracks for playback and export.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use usm_core::cue_audio::{self, CueAudio};
use usm_core::fingerprint::Match;
use usm_core::games::GameId;
use usm_core::media::{AudioOut, Tools};
use usm_core::wwise;

use crate::state::AppState;

type Map = HashMap<String, CueAudio>;
static LOADED: RwLock<Option<(String, Arc<Map>)>> = RwLock::new(None);
/// stem (lowercase) -> the music tracks among its sounds
static MUSIC: RwLock<Option<Arc<HashMap<String, Vec<Match>>>>> = RwLock::new(None);
static BUILDING: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
struct Saved {
    sig: String,
    map: Map,
}

/// Bring the list up to date with the installed packages; true if it changed.
pub fn refresh(st: &AppState, id: GameId, on_sound: impl FnOnce()) -> bool {
    if id != GameId::Zzz {
        return false;
    }
    let _one = BUILDING.lock();
    let (dir, mut stems) = {
        let games = st.games.read();
        let Some(g) = games.get(&id) else { return false };
        let Some(i) = &g.install else { return false };
        (i.data_dir.clone(), g.files.iter().map(|f| f.stem.clone()).collect::<Vec<_>>())
    };
    stems.sort();
    let mut h = Sha1::new();
    h.update(b"cue-v2");
    for (_, p) in cue_audio::packages(&dir) {
        let m = std::fs::metadata(&p).ok();
        let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        h.update(format!("{}|{}|{t}\n", p.display(), m.map_or(0, |m| m.len())).as_bytes());
    }
    for s in &stems {
        h.update(s.as_bytes());
    }
    let sig = hex::encode(&h.finalize()[..8]);
    if LOADED.read().as_ref().is_some_and(|(s, _)| *s == sig) {
        return false;
    }
    let path = st.data_dir.join("audio").join("zzz.json");
    let saved = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Saved>(&b).ok()).filter(|s| s.sig == sig);
    let map = match saved {
        Some(s) => s.map,
        None => {
            let s = Saved { sig: sig.clone(), map: cue_audio::build(&dir, &stems) };
            if let Ok(b) = serde_json::to_vec(&s) {
                let _ = std::fs::create_dir_all(path.parent().unwrap());
                let _ = std::fs::write(&path, b);
            }
            s.map
        }
    };
    // the sound first; naming its music takes longer
    let map = Arc::new(map);
    *LOADED.write() = Some((sig, map.clone()));
    on_sound();
    *MUSIC.write() = Some(Arc::new(music(&dir, &map)));
    true
}

/// The game's data says which sound files a video plays, so linking music to
/// cutscenes needs no listening.
fn music(dir: &Path, map: &Map) -> HashMap<String, Vec<Match>> {
    let tracks: HashMap<u64, (String, f64)> = wwise::scan_music(GameId::Zzz, dir).into_iter().map(|t| (t.entry.id, (t.key, t.info.seconds()))).collect();
    map.iter()
        .map(|(stem, c)| {
            let found = c.base.iter().filter_map(|s| {
                let (key, seconds) = tracks.get(&(s.id as u64))?;
                Some(Match { track: key.clone(), score: u32::MAX, at: s.delay as f64, until: s.delay as f64 + seconds, track_at: 0.0 })
            });
            (stem.clone(), found.collect())
        })
        .collect()
}

/// Music of every video by stem, for games whose data lists it; `None` for the
/// games whose music is mixed into the video.
pub fn music_by_stem(id: GameId) -> Option<Arc<HashMap<String, Vec<Match>>>> {
    (id == GameId::Zzz).then(|| MUSIC.read().clone().unwrap_or_default())
}

fn cue(id: GameId, stem: &str) -> Option<CueAudio> {
    if id != GameId::Zzz {
        return None;
    }
    let map = LOADED.read().as_ref().map(|(_, m)| m.clone())?;
    map.get(&stem.to_lowercase()).cloned()
}

pub fn channels(id: GameId, stem: &str) -> Vec<u8> {
    cue(id, stem).map(|c| c.channels()).unwrap_or_default()
}

/// Whether a channel can be played, including the parts of a mix.
pub fn playable(id: GameId, stem: &str, channel: u8) -> bool {
    cue(id, stem).is_some_and(|c| c.playable(channel))
}

/// Mixed audio tracks for the chosen channels (all if `None`).
pub fn tracks(id: GameId, stem: &str, only: Option<u8>, tools: &Tools, work: &Path, label: &dyn Fn(u8) -> (String, String), cancel: &dyn Fn() -> bool) -> Result<Vec<(PathBuf, AudioOut)>> {
    let Some(c) = cue(id, stem) else { return Ok(vec![]) };
    let mut out = Vec::new();
    let wanted = only.map_or_else(|| c.channels(), |o| vec![o]);
    for ch in wanted.into_iter().filter(|ch| c.playable(*ch)) {
        let wav = work.join(format!("cue_{ch}.wav"));
        cue_audio::mix(&c.sources(ch), tools, work, &wav, cancel)?;
        let (lang, title) = label(ch);
        out.push((wav, AudioOut { channel: ch, lang, title }));
    }
    Ok(out)
}
