//! Zenless Zone Zero cutscene subtitles.
//!
//! Every cutscene has a Unity timeline called `<video>_Timeline` with one
//! subtitle track per voice language. A track places clips in time and each
//! clip names its line in the TextMap.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::blb::{classes, objects};
use crate::captions::xxh64;
use crate::mhy::Blk;

/// Timelines are under 1 MB; textures and models are not worth opening.
const MAX_BUNDLE: usize = 8 << 20;
const MONO_BEHAVIOUR: i32 = 114;
const TEXT_ASSET: i32 = 49;
/// Scripts are told apart by a hash of their class name, the same in every version.
const SUBTITLE_CLIP: [u8; 16] = [0x06, 0xcc, 0x37, 0x1f, 0xef, 0xc4, 0x83, 0xc1, 0xea, 0x02, 0x08, 0xd8, 0x93, 0x56, 0x8f, 0x0c];
const SUBTITLE_TRACK: [u8; 16] = [0x4c, 0xe7, 0xa2, 0xef, 0x61, 0x1f, 0x40, 0x46, 0x21, 0xc4, 0x4a, 0xae, 0x2d, 0xbc, 0xc5, 0x89];
const ROOTS: [&str; 2] = ["StreamingAssets/Blocks", "Persistent/Blocks"];

/// A timed line before its text is looked up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub start: f32,
    pub end: f32,
    pub key: String,
}

/// video stem (lowercase) -> voice language -> lines
pub type Timelines = HashMap<String, BTreeMap<u32, Vec<Line>>>;

/// TextMap language codes, ours and the game's.
const LANGS: [(&str, &str); 13] = [
    ("chs", ""),
    ("cht", "_cht"),
    ("en", "_en"),
    ("jp", "_ja"),
    ("kr", "_ko"),
    ("th", "_th"),
    ("de", "_de"),
    ("es", "_es"),
    ("fr", "_fr"),
    ("id", "_id"),
    ("pt", "_pt"),
    ("ru", "_ru"),
    ("vi", "_vi"),
];

fn u32_at(b: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?) as usize)
}

fn f64_at(b: &[u8], p: usize) -> Option<f64> {
    Some(f64::from_le_bytes(b.get(p..p + 8)?.try_into().ok()?))
}

/// A length-prefixed string and where the next (aligned) field starts.
fn string(b: &[u8], p: usize) -> Option<(&[u8], usize)> {
    let n = u32_at(b, p)?;
    Some((b.get(p + 4..p.checked_add(4 + n)?)?, (p + 4 + n).next_multiple_of(4)))
}

/// The subtitle tracks in one serialized file.
fn tracks(b: &[u8], out: &mut Timelines) -> Option<()> {
    let objs = objects(b).ok()?;
    let mut video = None;
    let mut clips: HashMap<i64, (&str, u32)> = HashMap::new();
    let mut found = Vec::new();
    for o in objs.iter().filter(|o| o.class == MONO_BEHAVIOUR) {
        let r = &b[o.offset..o.offset + o.size];
        // object header: owner (12), enabled (4), script (12), name
        let Some((name, next)) = string(r, 28) else { continue };
        if o.script == SUBTITLE_CLIP {
            // line key, voice language
            if let Some((key, at)) = string(r, next) {
                if let (Ok(key), Some(voice)) = (std::str::from_utf8(key), u32_at(r, at)) {
                    clips.insert(o.id, (key, voice as u32));
                }
            }
        } else if o.script == SUBTITLE_TRACK {
            found.push(r);
        } else if let Some(stem) = name.strip_suffix(b"_Timeline") {
            video = Some(String::from_utf8_lossy(stem).to_ascii_lowercase());
        }
    }
    let mut voices: BTreeMap<u32, Vec<Line>> = BTreeMap::new();
    for r in found {
        // a track lists its clips as: version, start, clip-in, asset, duration
        for p in (24..r.len().saturating_sub(16)).step_by(4) {
            let id = i64::from_le_bytes(r[p..p + 8].try_into().ok()?);
            let Some(&(key, voice)) = clips.get(&id) else { continue };
            let (Some(start), Some(len)) = (f64_at(r, p - 20), f64_at(r, p + 8)) else { continue };
            if (0.0..36000.0).contains(&start) && (0.0..3600.0).contains(&len) && len > 0.0 {
                voices.entry(voice).or_default().push(Line { start: start as f32, end: (start + len) as f32, key: key.to_string() });
            }
        }
    }
    for l in voices.values_mut() {
        l.sort_by(|a, b| a.start.total_cmp(&b.start));
        l.dedup();
    }
    if !voices.is_empty() {
        out.insert(video?, voices);
    }
    Some(())
}

/// Timelines in one block file. Only bundles that contain subtitle clips are
/// unpacked in full.
pub fn read(path: &Path) -> Timelines {
    let mut out = Timelines::new();
    let Ok(mut blk) = Blk::open(path) else { return out };
    for i in 0..blk.bundles.len() {
        let Some(&(first, _)) = blk.bundles[i].files.first() else { continue };
        if blk.size(i) > MAX_BUNDLE {
            continue;
        }
        let Ok(head) = blk.read(i, first + 4096) else { continue };
        let has = |h: &[u8]| memchr::memmem::find(h.get(first..).unwrap_or(&[]), &SUBTITLE_CLIP).is_some();
        if !has(&head) || classes(&head[first..]).is_ok_and(|(t, _)| !t.iter().any(|t| t.script == SUBTITLE_CLIP)) {
            continue;
        }
        let Ok(data) = blk.read(i, usize::MAX) else { continue };
        for &(at, size) in &blk.bundles[i].files {
            if let Some(b) = data.get(at..at + size) {
                tracks(b, &mut out);
            }
        }
    }
    out
}

fn blocks_in(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            blocks_in(&p, out);
        } else if p.extension().is_some_and(|x| x == "blk") {
            out.push(p);
        }
    }
}

/// Every block file, hot updates last.
pub fn blocks(data_dir: &Path) -> Vec<PathBuf> {
    ROOTS
        .iter()
        .flat_map(|r| {
            let mut v = Vec::new();
            blocks_in(&data_dir.join(r), &mut v);
            v.sort();
            v
        })
        .collect()
}

/// Read many block files at once; results keep the order of `files`.
pub fn read_all(files: &[PathBuf]) -> Vec<Timelines> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new(vec![Timelines::new(); files.len()]);
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 6);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(f) = files.get(i) else { return };
                let t = read(f);
                if !t.is_empty() {
                    out.lock().unwrap()[i] = t;
                }
            });
        }
    });
    out.into_inner().unwrap()
}

/// Put the timelines of many block files together. The same one may be in
/// several files: hot updates win, then the copy with the most lines (later
/// versions add voices and lines).
pub fn merge<'a>(files: impl IntoIterator<Item = (&'a Path, &'a Timelines)>) -> Timelines {
    let mut best: HashMap<&str, ((bool, usize), &BTreeMap<u32, Vec<Line>>)> = HashMap::new();
    for (path, timelines) in files {
        let update = path.components().any(|c| c.as_os_str() == "Persistent");
        for (stem, voices) in timelines {
            let rank = (update, voices.values().map(Vec::len).sum());
            if best.get(stem.as_str()).is_none_or(|(r, _)| rank >= *r) {
                best.insert(stem, (rank, voices));
            }
        }
    }
    best.into_iter().map(|(k, (_, v))| (k.to_string(), v.clone())).collect()
}

/// The timeline of a video: its own, else the plain name's or the other
/// sibling's version.
pub fn find<'a>(all: &'a Timelines, stem: &str) -> Option<&'a BTreeMap<u32, Vec<Line>>> {
    let s = stem.to_ascii_lowercase();
    let base = s.strip_suffix(['b', 'g']).filter(|b| b.ends_with(|c: char| c.is_ascii_digit())).unwrap_or(&s);
    all.get(&s).or_else(|| all.get(base)).or_else(|| all.get(&format!("{base}b"))).or_else(|| all.get(&format!("{base}g")))
}

/// Voice languages as the timelines number them (0 = not tied to a voice).
pub fn voice_code(lang: &str) -> u32 {
    match lang {
        "en" => 1,
        "cn" => 2,
        "jp" => 3,
        "kr" => 4,
        _ => 0,
    }
}

// ------------------------------------------------------------------ TextMap
/// Rows of a FlatBuffers table file whose rows start with two strings.
fn table_rows<'a>(b: &'a [u8], mut each: impl FnMut(&'a [u8], &'a [u8])) -> Option<()> {
    let i16_at = |p: usize| Some(u16::from_le_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize);
    let table = |t: usize| -> Option<usize> {
        let rel = i32::from_le_bytes(b.get(t..t + 4)?.try_into().ok()?);
        usize::try_from(t as i64 - rel as i64).ok()
    };
    let root = u32_at(b, 0)?;
    let v = root + i16_at(table(root)? + 4)?;
    let list = v + u32_at(b, v)?;
    for i in 0..u32_at(b, list)? {
        let at = list + 4 + i * 4;
        let row = at + u32_at(b, at)?;
        let vt = table(row)?;
        if i16_at(vt)? < 8 {
            continue;
        }
        let field = |n: usize| -> Option<&'a [u8]> {
            let off = i16_at(vt + 4 + n * 2)?;
            let p = row + off;
            let p = p + u32_at(b, p)?;
            (off != 0).then_some(())?;
            b.get(p + 4..p + 4 + u32_at(b, p)?).map(|s| s.strip_suffix(b"\0").unwrap_or(s))
        };
        if let (Some(key), Some(text)) = (field(0), field(1)) {
            each(key, text);
        }
    }
    Some(())
}

/// Block files with the game's tables.
pub fn table_files(data_dir: &Path) -> Vec<PathBuf> {
    blocks(data_dir).into_iter().filter(|p| p.parent().and_then(|d| d.file_name()).is_some_and(|n| n == "Data")).collect()
}

/// Hashed table name -> language, and whether it holds the newer lines that
/// override the main table's.
fn text_tables() -> HashMap<String, (&'static str, bool)> {
    let hash = |s: String| xxh64(s.as_bytes()).to_string();
    LANGS.iter().flat_map(|(ours, game)| [(hash(format!("textmap{game}templatetb")), (*ours, false)), (hash(format!("textmap{game}overwritetemplatetb")), (*ours, true))]).collect()
}

/// language -> line key -> text, for the wanted keys.
pub fn texts(files: &[PathBuf], wanted: &HashSet<&str>) -> BTreeMap<String, HashMap<String, String>> {
    let names = text_tables();
    let mut out: BTreeMap<String, HashMap<String, String>> = BTreeMap::new();
    let mut newer: HashSet<(&str, String)> = HashSet::new();
    for f in files {
        let Ok(mut blk) = Blk::open(f) else { continue };
        for i in 0..blk.bundles.len() {
            let Ok(data) = blk.read(i, usize::MAX) else { continue };
            for &(at, size) in &blk.bundles[i].files {
                let Some(b) = data.get(at..at + size) else { continue };
                for o in objects(b).unwrap_or_default().iter().filter(|o| o.class == TEXT_ASSET) {
                    let r = &b[o.offset..o.offset + o.size];
                    let Some((name, next)) = string(r, 0) else { continue };
                    let Some(&(lang, overrides)) = std::str::from_utf8(name).ok().and_then(|n| names.get(n)) else { continue };
                    let Some((table, _)) = string(r, next) else { continue };
                    let texts = out.entry(lang.to_string()).or_default();
                    table_rows(table, |key, text| {
                        if let Some(k) = std::str::from_utf8(key).ok().filter(|k| wanted.contains(k)) {
                            if overrides {
                                newer.insert((lang, k.to_string()));
                            } else if newer.contains(&(lang, k.to_string())) {
                                return;
                            }
                            texts.insert(k.to_string(), String::from_utf8_lossy(text).into_owned());
                        }
                    });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start: f32) -> Line {
        Line { start, end: start + 1.0, key: "K".into() }
    }

    #[test]
    fn table_names() {
        let t = text_tables();
        assert_eq!(t.get("501126128122510872"), Some(&("th", false)));
        assert_eq!(t.get("2366822732072592959"), Some(&("th", true)));
        assert_eq!(t.len(), 26);
    }

    #[test]
    fn fuller_copies_and_updates_win() {
        let one = |n: usize| Timelines::from([("a".to_string(), BTreeMap::from([(1, (0..n).map(|i| line(i as f32)).collect())]))]);
        let (full, part, update) = (one(3), one(1), one(2));
        let merged = merge([(Path::new("StreamingAssets/x"), &full), (Path::new("StreamingAssets/y"), &part)]);
        assert_eq!(merged["a"][&1].len(), 3);
        let merged = merge([(Path::new("Persistent/z"), &update), (Path::new("StreamingAssets/x"), &full)]);
        assert_eq!(merged["a"][&1].len(), 2);
    }

    #[test]
    fn shared_timelines() {
        let t = Timelines::from([("c1_ep010b".to_string(), BTreeMap::from([(0, vec![line(1.0)])]))]);
        assert!(find(&t, "C1_EP010G").is_some() && find(&t, "C1_EP010").is_some());
        assert!(find(&t, "C1_EP020").is_none());
    }
}
