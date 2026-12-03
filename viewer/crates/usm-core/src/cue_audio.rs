//! Sound for Zenless Zone Zero cutscenes.
//!
//! ZZZ videos carry no audio. When one starts, the game posts Wwise events
//! named after it: `Play_<video>` (music and effects) and `Play_VO_<video>`
//! (voice, one version per language pack). The `B`/`G` versions of a video
//! share the sound of the plain name. Wwise stores only hashes of event names,
//! so the names are built from the video, hashed and looked up.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::media::{self, Tools};
use crate::wwise::{read_pck, EntryKind};
use crate::wwise_names::fnv1;

/// One sound file inside a package.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub pck: PathBuf,
    pub offset: u64,
    pub size: u64,
    /// Wwise id of the file.
    pub id: u32,
    /// Seconds after the video starts.
    pub delay: f32,
    /// Volume change in dB set in the sound bank.
    pub gain: f32,
}

/// Everything the game plays with one video.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CueAudio {
    /// Music and effects.
    pub base: Vec<Source>,
    /// Voice by language folder ("en", "jp", …). When the video is the same for
    /// both leads but the voice is not: "en-b" (Wise) and "en-g" (Belle).
    pub voice: BTreeMap<String, Vec<Source>>,
}

/// Languages in the order the other games use for their audio channels.
pub const LANGS: [&str; 4] = ["cn", "en", "jp", "kr"];
/// Channel used when a video has sound but no voice.
pub const NO_VOICE: u8 = 9;
/// Added to a language's channel: which lead's voice.
pub const LEAD_B: u8 = 16;
pub const LEAD_G: u8 = 32;
/// Added to a channel to leave out music and effects.
pub const VOICE_ONLY: u8 = 64;
const LEADS: [(u8, &str); 3] = [(0, ""), (LEAD_B, "-b"), (LEAD_G, "-g")];

impl CueAudio {
    pub fn channels(&self) -> Vec<u8> {
        let v: Vec<u8> = (0..LANGS.len())
            .flat_map(|i| LEADS.map(|(add, end)| (i as u8 + add, format!("{}{end}", LANGS[i]))))
            .filter(|(_, key)| self.voice.contains_key(key))
            .map(|(c, _)| c)
            .collect();
        if v.is_empty() && !self.base.is_empty() {
            return vec![NO_VOICE];
        }
        v
    }

    /// Full mixes plus the voice-only and music-only versions of them.
    pub fn playable(&self, channel: u8) -> bool {
        let all = self.channels();
        all.contains(&channel) || (channel == NO_VOICE && !self.base.is_empty()) || (channel & VOICE_ONLY != 0 && all.contains(&(channel & !VOICE_ONLY)))
    }

    /// What to mix for a channel.
    pub fn sources(&self, channel: u8) -> Vec<&Source> {
        let lead = LEADS.iter().find(|(add, _)| *add == channel & (LEAD_B | LEAD_G)).map_or("", |l| l.1);
        let voice = LANGS.get((channel & 15) as usize).and_then(|l| self.voice.get(&format!("{l}{lead}")));
        let base: &[Source] = if channel & VOICE_ONLY != 0 { &[] } else { &self.base };
        base.iter().chain(voice.into_iter().flatten()).collect()
    }
}

// --------------------------------------------------------------- packages
/// Every package with its language folder ("" for shared sound), the newest
/// first: a patch replaces what shipped before it.
pub fn packages(data_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for root in ["Persistent/Audio/Windows/Full", "StreamingAssets/Audio/Windows/Full"] {
        let dir = data_dir.join(root);
        let mut found = Vec::new();
        let list = |d: &Path| -> Vec<PathBuf> {
            let mut v: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect();
            v.sort();
            v
        };
        for p in list(&dir) {
            if p.is_dir() {
                let lang = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                found.extend(list(&p).into_iter().map(|f| (lang.clone(), f)));
            } else {
                found.push((String::new(), p));
            }
        }
        found.retain(|(_, p)| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pck")));
        let rank = |p: &Path| match p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase().as_str() {
            "hotfix" => 0,
            "patch" => 1,
            _ => 2,
        };
        found.sort_by_key(|(_, p)| rank(p));
        out.extend(found);
    }
    out
}

#[derive(Clone, Copy)]
struct Loc {
    pck: usize,
    offset: u64,
    size: u64,
}

struct Node {
    kind: u8,
    parent: u32,
    gain: f32,
    /// Sound files (a music track may list several).
    files: Vec<u32>,
}

#[derive(Default)]
struct Bank {
    nodes: HashMap<u32, Node>,
    children: HashMap<u32, Vec<u32>>,
    /// action id -> (target, delay seconds), Play actions only
    plays: HashMap<u32, (u32, f32)>,
    events: HashMap<u32, Vec<u32>>,
    streamed: HashMap<u32, Loc>,
    embedded: HashMap<u32, Loc>,
}

fn u32_at(b: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?))
}

/// Parent and volume from NodeBaseParams (bank version 135).
fn node_base(b: &[u8], mut p: usize) -> Option<(u32, f32)> {
    let fx = *b.get(p + 1)? as usize;
    p += 2;
    if fx > 8 {
        return None;
    }
    if fx > 0 {
        p += 1 + 7 * fx;
    }
    let parent = u32_at(b, p + 5)?;
    p += 10; // attachment flag, bus, parent, flags
    let n = *b.get(p)? as usize;
    let mut gain = 0.0;
    for i in 0..n {
        if b.get(p + 1 + i) == Some(&0) {
            gain = f32::from_bits(u32_at(b, p + 1 + n + 4 * i)?);
        }
    }
    Some((parent, if gain.is_finite() && gain.abs() <= 96.0 { gain } else { 0.0 }))
}

fn music_track(b: &[u8]) -> Option<(Vec<u32>, usize)> {
    let n = u32_at(b, 5)? as usize;
    let mut p = 9;
    let mut files = Vec::new();
    for _ in 0..n.min(4096) {
        let plugin = u32_at(b, p)?;
        let id = u32_at(b, p + 5)?;
        p += 14;
        if plugin & 0x0F == 2 {
            p += 4 + u32_at(b, p)? as usize;
        } else {
            files.push(id);
        }
    }
    let items = u32_at(b, p)? as usize;
    p += 4 + items.checked_mul(44)? + if items > 0 { 4 } else { 0 };
    let autos = u32_at(b, p)? as usize;
    p += 4;
    for _ in 0..autos.min(65536) {
        p += 12 + 12 * u32_at(b, p + 8)? as usize;
    }
    Some((files, p))
}

fn parse_object(kind: u8, b: &[u8], bank: &mut Bank) -> Option<()> {
    let id = u32_at(b, 0)?;
    match kind {
        3 => {
            // a Play action: type, target, bus flag, properties (15 = delay in ms)
            if *b.get(5)? != 0x04 || bank.plays.contains_key(&id) {
                return None;
            }
            let n = *b.get(11)? as usize;
            let mut delay = 0.0;
            for i in 0..n {
                if b.get(12 + i) == Some(&15) {
                    delay = u32_at(b, 12 + n + 4 * i)? as f32 / 1000.0;
                }
            }
            bank.plays.insert(id, (u32_at(b, 6)?, if delay < 600.0 { delay } else { 0.0 }));
        }
        4 => {
            let n = *b.get(4)? as usize;
            let actions = (0..n).filter_map(|i| u32_at(b, 5 + 4 * i)).collect();
            bank.events.entry(id).or_insert(actions);
        }
        2 | 5 | 6 | 7 | 9..=13 => {
            if bank.nodes.contains_key(&id) {
                return None;
            }
            let (files, base) = match kind {
                2 => {
                    let plugin = u32_at(b, 4)?;
                    let extra = if plugin & 0x0F == 2 { 4 + u32_at(b, 18)? as usize } else { 0 };
                    (if plugin & 0x0F == 1 { vec![u32_at(b, 9)?] } else { vec![] }, 18 + extra)
                }
                11 => music_track(b)?,
                10 | 12 | 13 => (vec![], 5),
                _ => (vec![], 4),
            };
            let (parent, gain) = node_base(b, base)?;
            bank.nodes.insert(id, Node { kind, parent, gain, files });
            bank.children.entry(parent).or_default().push(id);
        }
        _ => {}
    }
    Some(())
}

fn read_bank(f: &mut File, pck: usize, start: u64, size: u64, bank: &mut Bank) -> Result<()> {
    let end = start + size;
    let mut p = start;
    let mut index: Vec<(u32, u32, u32)> = Vec::new();
    let mut version_ok = false;
    while p + 8 <= end {
        let mut h = [0u8; 8];
        f.seek(SeekFrom::Start(p))?;
        f.read_exact(&mut h)?;
        let len = u32::from_le_bytes(h[4..].try_into().unwrap()) as u64;
        let body = p + 8;
        if body + len > end {
            break;
        }
        match &h[..4] {
            b"BKHD" | b"DIDX" | b"HIRC" => {
                let mut b = vec![0u8; len as usize];
                f.read_exact(&mut b)?;
                if &h[..4] == b"BKHD" {
                    version_ok = u32_at(&b, 0) == Some(135);
                } else if &h[..4] == b"DIDX" {
                    index = b.chunks_exact(12).map(|c| (u32_at(c, 0).unwrap(), u32_at(c, 4).unwrap(), u32_at(c, 8).unwrap())).collect();
                } else if version_ok {
                    let mut q = 4;
                    for _ in 0..u32_at(&b, 0).unwrap_or(0) {
                        let (Some(&kind), Some(n)) = (b.get(q), u32_at(&b, q + 1)) else { break };
                        let Some(o) = b.get(q + 5..q + 5 + n as usize) else { break };
                        parse_object(kind, o, bank);
                        q += 5 + n as usize;
                    }
                }
            }
            b"DATA" => {
                for (id, off, n) in index.drain(..) {
                    bank.embedded.entry(id).or_insert(Loc { pck, offset: body + off as u64, size: n as u64 });
                }
            }
            _ => {}
        }
        p = body + len;
    }
    Ok(())
}

// --------------------------------------------------------------- resolving
fn shared_name(stem: &str) -> &str {
    let b = stem.as_bytes();
    let n = b.len();
    if n >= 2 && matches!(b[n - 1], b'B' | b'G') && b[n - 2].is_ascii_digit() {
        &stem[..n - 1]
    } else {
        stem
    }
}

fn base_events(stem: &str) -> Vec<String> {
    let s = shared_name(stem);
    vec![format!("play_{stem}"), format!("play_{s}"), format!("play_{stem}_sfx"), format!("play_sfx_{stem}_2d")]
}

fn voice_events(stem: &str) -> Vec<String> {
    vec![format!("play_vo_{stem}"), format!("play_vo_{}", shared_name(stem))]
}

/// Sound files below a node. Blends play every child; switches and random
/// containers play one, so the first stands for them.
fn collect(banks: &[&Bank], node: u32, depth: u32, out: &mut Vec<(u32, f32)>) {
    let Some(n) = banks.iter().find_map(|b| b.nodes.get(&node)) else { return };
    let mut gain = n.gain;
    let (mut up, mut left) = (n.parent, 16);
    while let Some(p) = banks.iter().find_map(|b| b.nodes.get(&up)).filter(|_| left > 0) {
        gain += p.gain;
        up = p.parent;
        left -= 1;
    }
    out.extend(n.files.iter().map(|f| (*f, gain)));
    if depth == 0 {
        return;
    }
    let mut kids: Vec<u32> = banks.iter().filter_map(|b| b.children.get(&node)).flatten().copied().collect();
    if matches!(n.kind, 5 | 6 | 12 | 13) {
        kids.truncate(1);
    }
    for k in kids {
        collect(banks, k, depth - 1, out);
    }
}

fn resolve(names: &[String], own: &Bank, shared: &Bank, pcks: &[(String, PathBuf)]) -> Vec<Source> {
    let banks: Vec<&Bank> = if std::ptr::eq(own, shared) { vec![own] } else { vec![own, shared] };
    let find = |id: u32| banks.iter().find_map(|b| b.streamed.get(&id)).or_else(|| banks.iter().find_map(|b| b.embedded.get(&id)));
    for name in names {
        let Some(actions) = own.events.get(&fnv1(name.as_bytes())) else { continue };
        let mut out: Vec<Source> = Vec::new();
        for (target, delay) in actions.iter().filter_map(|a| banks.iter().find_map(|b| b.plays.get(a))) {
            let mut files = Vec::new();
            collect(&banks, *target, 8, &mut files);
            for (id, gain) in files {
                let Some(l) = find(id).filter(|_| !out.iter().any(|s| s.id == id)) else { continue };
                out.push(Source { pck: pcks[l.pck].1.clone(), offset: l.offset, size: l.size, id, delay: *delay, gain });
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

/// Find the sound of every video: stem (lowercase) -> sound. Reads the headers
/// of all sound banks, so keep the result.
pub fn build(data_dir: &Path, stems: &[String]) -> HashMap<String, CueAudio> {
    let pcks = packages(data_dir);
    let mut banks: BTreeMap<String, Bank> = BTreeMap::new();
    banks.insert(String::new(), Bank::default());
    for (i, (lang, path)) in pcks.iter().enumerate() {
        let (Ok(entries), Ok(mut f)) = (read_pck(path), File::open(path)) else { continue };
        let bank = banks.entry(lang.clone()).or_default();
        for e in entries {
            match e.kind {
                EntryKind::Bank => {
                    let _ = read_bank(&mut f, i, e.offset, e.size, bank);
                }
                _ => {
                    bank.streamed.entry(e.id as u32).or_insert(Loc { pck: i, offset: e.offset, size: e.size });
                }
            }
        }
    }
    let shared = &banks[""];
    let unique: HashSet<&String> = stems.iter().collect();
    let mut out = HashMap::new();
    for stem in unique {
        let mut c = CueAudio { base: resolve(&base_events(stem), shared, shared, &pcks), ..Default::default() };
        for (lang, bank) in banks.iter().filter(|(l, _)| !l.is_empty()) {
            let v = resolve(&voice_events(stem), bank, shared, &pcks);
            if !v.is_empty() {
                c.voice.insert(lang.clone(), v);
                continue;
            }
            for (end, lead) in [("-b", "B"), ("-g", "G")] {
                let v = resolve(&[format!("play_vo_{stem}{lead}")], bank, shared, &pcks);
                if !v.is_empty() {
                    c.voice.insert(format!("{lang}{end}"), v);
                }
            }
        }
        if c != CueAudio::default() {
            out.insert(stem.to_lowercase(), c);
        }
    }
    out
}

/// Decode the sources and mix them into one stereo WAV.
pub fn mix(sources: &[&Source], tools: &Tools, work: &Path, out: &Path, cancel: &dyn Fn() -> bool) -> Result<()> {
    std::fs::create_dir_all(work)?;
    let mut wavs = Vec::new();
    for s in sources {
        let wem = work.join(format!("{}.wem", s.id));
        let wav = work.join(format!("{}.wav", s.id));
        if !wav.is_file() {
            let mut f = File::open(&s.pck)?;
            f.seek(SeekFrom::Start(s.offset))?;
            let mut b = vec![0u8; s.size as usize];
            f.read_exact(&mut b)?;
            std::fs::write(&wem, b)?;
            let mut cmd = Command::new(&tools.vgmstream);
            cmd.args(["-i", "-o"]).arg(&wav).arg(&wem); // -i: play once, ignore loops
            media::run(&mut cmd, cancel)?;
            let _ = std::fs::remove_file(&wem);
        }
        if wav.is_file() {
            wavs.push((wav, *s));
        }
    }
    if wavs.is_empty() {
        bail!("no sound could be decoded");
    }
    let mut cmd = Command::new(&tools.ffmpeg);
    cmd.args(["-y", "-nostdin", "-v", "error"]);
    let mut graph = String::new();
    for (i, (wav, s)) in wavs.iter().enumerate() {
        cmd.arg("-i").arg(wav);
        graph += &format!("[{i}:a]aformat=sample_rates=48000:channel_layouts=stereo,volume={:.2}dB,adelay={d}|{d}[s{i}];", s.gain, d = (s.delay * 1000.0) as u32);
    }
    for i in 0..wavs.len() {
        graph += &format!("[s{i}]");
    }
    // amix divides by the input count; undo that and keep peaks below clipping
    graph += &format!("amix=inputs={n}:duration=longest:dropout_transition=100000,volume={n},alimiter=limit=0.97:level=false[m]", n = wavs.len());
    cmd.args(["-filter_complex", &graph, "-map", "[m]", "-c:a", "pcm_s16le"]).arg(out);
    let r = media::run(&mut cmd, cancel)?;
    if r.status != 0 || !out.is_file() {
        bail!("mixing failed: {}", r.stderr.lines().next().unwrap_or(""));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_share_the_sound_of_both_leads() {
        assert_eq!(shared_name("C230_EP060B"), "C230_EP060");
        assert_eq!(shared_name("C230_EP060"), "C230_EP060");
        assert_eq!(shared_name("Gacha_WEB"), "Gacha_WEB");
        assert!(base_events("C058_EP010G").contains(&"play_C058_EP010".to_string()));
    }

    #[test]
    fn channels_follow_installed_voices() {
        let s = Source { pck: "a".into(), offset: 0, size: 1, id: 1, delay: 0.0, gain: 0.0 };
        let mut c = CueAudio { base: vec![s.clone()], ..Default::default() };
        assert_eq!(c.channels(), vec![NO_VOICE]);
        c.voice.insert("jp".into(), vec![Source { id: 2, ..s }]);
        assert_eq!(c.channels(), vec![2]);
        assert_eq!(c.sources(2).len(), 2);
        assert_eq!(c.sources(NO_VOICE).len(), 1);
        assert_eq!(c.sources(2 + VOICE_ONLY).len(), 1);
        assert!(c.playable(NO_VOICE) && c.playable(2 + VOICE_ONLY) && !c.playable(1));
        let voice = c.voice.remove("jp").unwrap();
        c.voice.insert("jp-b".into(), voice.clone());
        c.voice.insert("jp-g".into(), voice);
        assert_eq!(c.channels(), vec![2 + LEAD_B, 2 + LEAD_G]);
        assert_eq!(c.sources(2 + LEAD_G).len(), 2);
    }

    #[test]
    fn reads_play_action_delay() {
        let mut b = 7u32.to_le_bytes().to_vec();
        b.extend([0x03, 0x04]);
        b.extend(99u32.to_le_bytes());
        b.extend([0, 1, 15]);
        b.extend(1500u32.to_le_bytes());
        let mut bank = Bank::default();
        parse_object(3, &b, &mut bank);
        assert_eq!(bank.plays.get(&7), Some(&(99, 1.5)));
    }
}
