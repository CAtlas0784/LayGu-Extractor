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
use usm_core::games::GameId;
use usm_core::media::{AudioOut, Tools};

use crate::state::AppState;

type Map = HashMap<String, CueAudio>;
static LOADED: RwLock<Option<(String, Arc<Map>)>> = RwLock::new(None);
static BUILDING: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
struct Saved {
    sig: String,
    map: Map,
}

/// Bring the list up to date with the installed packages; true if it changed.
pub fn refresh(st: &AppState, id: GameId) -> bool {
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
    h.update(b"cue-v1");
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
    *LOADED.write() = Some((sig, Arc::new(map)));
    true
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

/// Mixed audio tracks for the chosen channels (all if `None`).
pub fn tracks(id: GameId, stem: &str, only: Option<u8>, tools: &Tools, work: &Path, label: &dyn Fn(u8) -> (String, String), cancel: &dyn Fn() -> bool) -> Result<Vec<(PathBuf, AudioOut)>> {
    let Some(c) = cue(id, stem) else { return Ok(vec![]) };
    let mut out = Vec::new();
    for ch in c.channels().into_iter().filter(|ch| only.is_none_or(|o| o == *ch)) {
        let wav = work.join(format!("cue_{ch}.wav"));
        cue_audio::mix(&c.sources(ch), tools, work, &wav, cancel)?;
        let (lang, title) = label(ch);
        out.push((wav, AudioOut { channel: ch, lang, title }));
    }
    Ok(out)
}
