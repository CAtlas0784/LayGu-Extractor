//! HSR cutscene subtitles, read from the installed game.
//!
//! The videos carry no subtitle stream. The game builds captions from:
//!
//! * `DesignData` tables: `VideoPath` -> `CaptionPath`
//!   (`Config/CutSceneCaption/CS_X_Caption.json`),
//! * `DesignV_*.bytes`: an index of `(key, size, offset)` per DesignData blob,
//!   where `key = xxh64("BakedConfig/" + CaptionPath with .json -> .bytes)`,
//! * the caption entry itself: timed lines pointing into the TextMap,
//! * the TextMap of the chosen language.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const ROOTS: [&str; 2] = ["Persistent/DesignData/Windows", "StreamingAssets/DesignData/Windows"];

/// One timed line before its text is looked up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub hash: u64,
    pub start: f32,
    pub end: f32,
}

/// One subtitle ready to show.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Cue {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

// ------------------------------------------------------------------ xxHash64
const P1: u64 = 0x9E3779B185EBCA87;
const P2: u64 = 0xC2B2AE3D27D4EB4F;
const P3: u64 = 0x165667B19E3779F9;
const P4: u64 = 0x85EBCA77C2B2AE63;
const P5: u64 = 0x27D4EB2F165667C5;

pub fn xxh64(data: &[u8]) -> u64 {
    let round = |acc: u64, v: u64| acc.wrapping_add(v.wrapping_mul(P2)).rotate_left(31).wrapping_mul(P1);
    let u64_at = |p: usize| u64::from_le_bytes(data[p..p + 8].try_into().unwrap());
    let (n, mut p) = (data.len(), 0usize);
    let mut h = if n >= 32 {
        let mut v = [P1.wrapping_add(P2), P2, 0, 0u64.wrapping_sub(P1)];
        while p + 32 <= n {
            for x in v.iter_mut() {
                *x = round(*x, u64_at(p));
                p += 8;
            }
        }
        let mut h = v[0].rotate_left(1).wrapping_add(v[1].rotate_left(7)).wrapping_add(v[2].rotate_left(12)).wrapping_add(v[3].rotate_left(18));
        for x in v {
            h = (h ^ round(0, x)).wrapping_mul(P1).wrapping_add(P4);
        }
        h
    } else {
        P5
    };
    h = h.wrapping_add(n as u64);
    while p + 8 <= n {
        h = (h ^ round(0, u64_at(p))).rotate_left(27).wrapping_mul(P1).wrapping_add(P4);
        p += 8;
    }
    if p + 4 <= n {
        let v = u32::from_le_bytes(data[p..p + 4].try_into().unwrap()) as u64;
        h = (h ^ v.wrapping_mul(P1)).rotate_left(23).wrapping_mul(P2).wrapping_add(P3);
        p += 4;
    }
    while p < n {
        h = (h ^ (data[p] as u64).wrapping_mul(P5)).rotate_left(11).wrapping_mul(P1);
        p += 1;
    }
    h ^= h >> 33;
    h = h.wrapping_mul(P2);
    h ^= h >> 29;
    h = h.wrapping_mul(P3);
    h ^ (h >> 32)
}

/// The DesignData key of a caption path from the video table.
pub fn caption_key(path: &str) -> u64 {
    let p = path.strip_suffix(".json").unwrap_or(path);
    xxh64(format!("BakedConfig/{p}.bytes").as_bytes())
}

// ------------------------------------------------------------------ reading
fn varint(b: &[u8], p: &mut usize) -> Option<u64> {
    let (mut r, mut s) = (0u64, 0u32);
    loop {
        let c = *b.get(*p)?;
        *p += 1;
        r |= ((c & 0x7F) as u64).checked_shl(s)?;
        if c < 0x80 {
            return Some(r);
        }
        s += 7;
        if s >= 70 {
            return None;
        }
    }
}

fn f32_at(b: &[u8], p: &mut usize) -> Option<f32> {
    let v = f32::from_le_bytes(b.get(*p..*p + 4)?.try_into().ok()?);
    *p += 4;
    Some(v)
}

/// Decode a baked caption entry. `None` unless the whole entry is understood.
///
/// Layout: `01`, zigzag line count, then per line a presence mask followed by
/// the present fields in order: text (hash32, hash64), a small number, start,
/// end, and two fade times.
pub fn decode(b: &[u8]) -> Option<Vec<Line>> {
    if b.first() != Some(&1) {
        return None;
    }
    let mut p = 1;
    let count = varint(b, &mut p)? >> 1;
    if count == 0 || count > 4000 {
        return None;
    }
    let mut out = Vec::new();
    for _ in 0..count {
        let mask = *b.get(p)?;
        p += 1;
        if mask & 0xC0 != 0 {
            return None;
        }
        let mut line = Line { hash: 0, start: 0.0, end: 0.0 };
        if mask & 1 != 0 {
            varint(b, &mut p)?;
            line.hash = varint(b, &mut p)?;
        }
        if mask & 2 != 0 {
            varint(b, &mut p)?; // a small enum, not needed for display
        }
        if mask & 4 != 0 {
            line.start = f32_at(b, &mut p)?;
        }
        if mask & 8 != 0 {
            line.end = f32_at(b, &mut p)?;
        }
        for bit in [16, 32] {
            if mask & bit != 0 {
                f32_at(b, &mut p)?;
            }
        }
        out.push(line);
    }
    (p == b.len()).then_some(out)
}

// ------------------------------------------------------------------ index
/// Where a DesignData entry lives.
#[derive(Debug, Clone)]
struct Slot {
    blob: PathBuf,
    offset: u64,
    size: u64,
}

fn blob_by_md5(data_dir: &Path, md5: &str) -> Option<PathBuf> {
    for root in ROOTS {
        let dir = data_dir.join(root);
        let p = dir.join(format!("{md5}.bytes"));
        if p.is_file() {
            return Some(p);
        }
        for sub in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = sub.path().join(format!("{md5}.bytes"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// `DesignV_*.bytes` (big-endian): header `-1, 4, files, entries`, then per
/// file `u64 key, md5, u64 size, u32 n, n x (u64 key, u32 size, u32 offset)`
/// and a trailer `0, len, name[len], flag`.
fn parse_design_index(b: &[u8], mut each: impl FnMut(&[u8], u64, u32, u32)) {
    let be32 = |p: usize| b.get(p..p + 4).map(|x| u32::from_be_bytes(x.try_into().unwrap()));
    let be64 = |p: usize| b.get(p..p + 8).map(|x| u64::from_be_bytes(x.try_into().unwrap()));
    let Some(files) = be32(8) else { return };
    let mut p = 16usize;
    for _ in 0..files {
        let Some(md5) = b.get(p + 8..p + 24) else { return };
        let Some(n) = be32(p + 32) else { return };
        p += 36;
        for _ in 0..n {
            let (Some(key), Some(size), Some(off)) = (be64(p), be32(p + 8), be32(p + 12)) else { return };
            each(md5, key, size, off);
            p += 16;
        }
        let Some(&len) = b.get(p + 1) else { return };
        p += 3 + len as usize;
    }
}

/// Look up the wanted keys; the hot-update (Persistent) index wins.
fn locate(data_dir: &Path, wanted: &HashSet<u64>) -> HashMap<u64, Slot> {
    let mut out = HashMap::new();
    let mut blobs: HashMap<Vec<u8>, Option<PathBuf>> = HashMap::new();
    for root in ROOTS {
        for e in std::fs::read_dir(data_dir.join(root)).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !(name.starts_with("DesignV_") && name.ends_with(".bytes")) {
                continue;
            }
            let Ok(b) = std::fs::read(e.path()) else { continue };
            parse_design_index(&b, |md5, key, size, offset| {
                if wanted.contains(&key) && !out.contains_key(&key) {
                    let blob = blobs.entry(md5.to_vec()).or_insert_with(|| blob_by_md5(data_dir, &hex::encode(md5)));
                    if let Some(blob) = blob {
                        out.insert(key, Slot { blob: blob.clone(), offset: offset as u64, size: size as u64 });
                    }
                }
            });
        }
    }
    out
}

fn read_slot(s: &Slot) -> Option<Vec<u8>> {
    let mut f = File::open(&s.blob).ok()?;
    f.seek(SeekFrom::Start(s.offset)).ok()?;
    let mut buf = vec![0u8; s.size as usize];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// Pull `<video>.usm` + `Config/CutSceneCaption/….json` rows out of a table.
fn scan_video_table(b: &[u8], out: &mut HashMap<String, String>) {
    const PREFIX: &[u8] = b"Config/CutSceneCaption/";
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    for at in memchr::memmem::find_iter(b, PREFIX) {
        let tail = &b[at..b.len().min(at + 200)];
        let Some(end) = memchr::memmem::find(tail, b".json") else { continue };
        let Ok(path) = std::str::from_utf8(&tail[..end + 5]) else { continue };
        // the video name sits just before, e.g. `<len>CS_X.usm <flags><len>Config/…`
        let from = at.saturating_sub(8);
        let Some(rel) = memchr::memmem::rfind(&b[from..at], b".usm") else { continue };
        let usm = from + rel;
        let mut start = usm;
        while start > 0 && ident(b[start - 1]) {
            start -= 1;
        }
        // the length byte may itself look like an identifier character
        let Some(s) = (start..usm).find(|&s| s > 0 && b[s - 1] as usize == usm - s + 4) else { continue };
        let video = String::from_utf8_lossy(&b[s..usm]).to_ascii_lowercase();
        out.insert(video, path.to_string());
    }
}

/// video stem (lowercase) -> caption path.
pub fn video_table(data_dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    // StreamingAssets first so that hot-update rows overwrite them
    for root in ROOTS.iter().rev() {
        for e in std::fs::read_dir(data_dir.join(root)).into_iter().flatten().flatten() {
            let big = e.metadata().map(|m| m.is_file() && m.len() >= 64 * 1024).unwrap_or(false);
            if big {
                if let Ok(b) = std::fs::read(e.path()) {
                    scan_video_table(&b, &mut out);
                }
            }
        }
    }
    out
}

/// The caption path for a video: its own row, or the row shared by `_f`/`_m`.
pub fn caption_path<'a>(table: &'a HashMap<String, String>, stem: &str) -> Option<&'a str> {
    let s = stem.to_ascii_lowercase();
    let base = s.strip_suffix("_f").or_else(|| s.strip_suffix("_m"));
    table.get(&s).or_else(|| base.and_then(|b| table.get(b))).map(|p| p.as_str())
}

/// Timed lines of several videos at once (the index is read only once).
pub fn lines(data_dir: &Path, caption_paths: &[&str]) -> HashMap<String, Vec<Line>> {
    let wanted: HashSet<u64> = caption_paths.iter().map(|p| caption_key(p)).collect();
    let slots = locate(data_dir, &wanted);
    caption_paths
        .iter()
        .filter_map(|p| {
            let lines = decode(&read_slot(slots.get(&caption_key(p))?)?)?;
            Some((p.to_string(), lines))
        })
        .collect()
}

// ------------------------------------------------------------------ TextMap
/// TextMap files per language folder installed by the game.
pub fn languages(data_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for root in ROOTS {
        for d in std::fs::read_dir(data_dir.join(root)).into_iter().flatten().flatten() {
            let lang = d.file_name().to_string_lossy().to_ascii_lowercase();
            if !d.path().is_dir() || out.iter().any(|(l, _)| *l == lang) {
                continue;
            }
            // the TextMap is by far the largest table in a language folder
            let biggest = std::fs::read_dir(d.path())
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".bytes"))
                .max_by_key(|e| e.metadata().map(|m| m.len()).unwrap_or(0));
            if let Some(f) = biggest.filter(|f| f.metadata().map(|m| m.len() > 1 << 20).unwrap_or(false)) {
                out.push((lang, f.path()));
            }
        }
    }
    out.sort();
    out
}

/// Rows are `mask, hash32, hash64, [text], [flag]`; keep only the wanted ones.
pub fn lookup_text(textmap: &[u8], wanted: &HashSet<u64>) -> HashMap<u64, String> {
    let mut out = HashMap::new();
    let mut p = 0usize;
    if varint(textmap, &mut p).is_none() {
        return out;
    }
    while p < textmap.len() && out.len() < wanted.len() {
        let mask = textmap[p];
        p += 1;
        if mask == 0 || mask > 7 || mask & 1 == 0 {
            break;
        }
        if varint(textmap, &mut p).is_none() {
            break;
        }
        let Some(hash) = varint(textmap, &mut p) else { break };
        if mask & 2 != 0 {
            let Some(len) = varint(textmap, &mut p) else { break };
            let Some(text) = textmap.get(p..p + len as usize) else { break };
            p += len as usize;
            if wanted.contains(&hash) {
                out.insert(hash, String::from_utf8_lossy(text).into_owned());
            }
        }
        if mask & 4 != 0 && varint(textmap, &mut p).is_none() {
            break;
        }
    }
    out
}

/// Turn TextMap markup into what the player reads: pick the gendered words,
/// fill the nickname, drop ruby notes and style tags.
pub fn clean(text: &str, female: bool, player: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(['{', '<']) {
        out.push_str(&rest[..i]);
        let close = if rest.as_bytes()[i] == b'{' { '}' } else { '>' };
        let Some(j) = rest[i..].find(close) else {
            rest = &rest[i..];
            break;
        };
        let token = &rest[i + 1..i + j];
        if close == '}' {
            if let Some(word) = token.strip_prefix(if female { "F#" } else { "M#" }) {
                out.push_str(word);
            } else if token == "NICKNAME" {
                out.push_str(player);
            } else if token == "NON_BREAK_SPACE" {
                out.push(' ');
            }
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out.replace("\\n", "\n").trim().to_string()
}

/// Join timed lines with their text. Gendered words follow the video: `_f`
/// files are the female Trailblazer, everything else the male one.
pub fn build_cues(lines: &[Line], text: &HashMap<u64, String>, stem: &str) -> Vec<Cue> {
    let female = stem.to_ascii_lowercase().ends_with("_f");
    let mut out: Vec<Cue> = lines
        .iter()
        .filter_map(|l| {
            let t = clean(text.get(&l.hash)?, female, "Trailblazer");
            (!t.is_empty() && l.end > l.start).then_some(Cue { start: l.start, end: l.end, text: t })
        })
        .collect();
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// Subtitles of one video in one language (empty if it has none).
pub fn cues(data_dir: &Path, table: &HashMap<String, String>, textmap: &[u8], stem: &str) -> Vec<Cue> {
    let Some(path) = caption_path(table, stem) else { return Vec::new() };
    let Some(lines) = lines(data_dir, &[path]).remove(path) else { return Vec::new() };
    let text = lookup_text(textmap, &lines.iter().map(|l| l.hash).collect());
    build_cues(&lines, &text, stem)
}

/// Every DesignData file, for cache invalidation.
pub fn design_files(data_dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = ROOTS.iter().flat_map(|r| std::fs::read_dir(data_dir.join(r)).into_iter().flatten().flatten()).map(|e| e.path()).filter(|p| p.is_file()).collect();
    out.sort();
    out
}

/// The game's own UI font for a text language. Some games ship one file per
/// language; in the others `zh-cn.ttf` covers everything.
pub fn game_font(data_dir: &Path, lang: &str) -> Option<PathBuf> {
    let dir = data_dir.join("StreamingAssets/MiHoYoSDKRes/HttpServerResources/font");
    let same = format!("{lang}-{lang}");
    let own = match lang {
        "cn" | "chs" => "zh-cn",
        "cht" => "zh-tw",
        "jp" => "ja-jp",
        "kr" => "ko-kr",
        "en" => "en-us",
        "vi" => "vi-vn",
        _ => &same,
    };
    let files = [own, "zh-cn"].map(|n| dir.join(format!("{n}.ttf")));
    files.into_iter().find(|p| p.is_file())
}

/// Family name inside a TTF file, as subtitle renderers look it up.
pub fn font_family(ttf: &Path) -> Option<String> {
    let mut f = File::open(ttf).ok()?;
    let mut at = |p: u64, n: usize| -> Option<Vec<u8>> {
        let mut b = vec![0u8; n];
        f.seek(SeekFrom::Start(p)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let be16 = |b: &[u8], p: usize| Some(u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize);
    let be32 = |b: &[u8], p: usize| Some(u32::from_be_bytes(b.get(p..p + 4)?.try_into().ok()?) as usize);
    let count = be16(&at(0, 12)?, 4)?;
    let dir = at(12, count * 16)?;
    let entry = dir.chunks_exact(16).find(|e| &e[..4] == b"name")?;
    let t = at(be32(entry, 8)? as u64, be32(entry, 12)?.min(1 << 20))?;
    let (names, strings) = (be16(&t, 2)?, be16(&t, 4)?);
    (0..names).find_map(|i| {
        let r = t.get(6 + i * 12..18 + i * 12)?;
        // Windows platform, family name
        if be16(r, 0)? != 3 || be16(r, 6)? != 1 {
            return None;
        }
        let start = strings + be16(r, 10)?;
        let raw = t.get(start..start + be16(r, 8)?)?;
        let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16(&units).ok().filter(|s| !s.is_empty())
    })
}

fn timestamp(seconds: f32, sep: char, hour_width: usize, decimals: u32) -> String {
    let scale = 10u64.pow(decimals);
    let total = (seconds.max(0.0) as f64 * scale as f64).round() as u64;
    let s = total / scale;
    format!("{:0hour_width$}:{:02}:{:02}{sep}{:0w$}", s / 3600, s / 60 % 60, s % 60, total % scale, w = decimals as usize)
}

/// SubRip text.
pub fn to_srt(cues: &[Cue]) -> String {
    cues.iter()
        .enumerate()
        .map(|(i, c)| format!("{}\n{} --> {}\n{}\n\n", i + 1, timestamp(c.start, ',', 2, 3), timestamp(c.end, ',', 2, 3), c.text))
        .collect()
}

/// ASS script styled like the game: white text with a dark outline, bottom
/// centre, using `font` (attach the file so players can render it).
pub fn to_ass(cues: &[Cue], font: &str, width: u32, height: u32) -> String {
    let size = height * 46 / 1000;
    let mut s = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\nWrapStyle: 0\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,{font},{size},&H00FFFFFF,&H00FFFFFF,&H64000000,&H96000000,0,0,0,0,100,100,0,0,1,{outline},1,2,{side},{side},{bottom},1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        outline = (height / 540).max(1),
        side = width / 12,
        bottom = height / 16,
    );
    for c in cues {
        let text = c.text.replace('\n', "\\N").replace('{', "(").replace('}', ")");
        s.push_str(&format!("Dialogue: 0,{},{},Default,,0,0,0,,{}\n", timestamp(c.start, '.', 1, 2), timestamp(c.end, '.', 1, 2), text));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_varint(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let c = (v & 0x7F) as u8;
            v >>= 7;
            out.push(c | if v > 0 { 0x80 } else { 0 });
            if v == 0 {
                return;
            }
        }
    }

    #[test]
    fn xxh64_reference_values() {
        assert_eq!(xxh64(b""), 0xEF46DB3751D8E999);
        assert_eq!(xxh64(b"abc"), 0x44BC2CF5AD770999);
    }

    #[test]
    fn decodes_plain_and_extended_lines() {
        let mut b = vec![1u8, 4]; // two lines
        for (mask, hash, start, end) in [(0x0Du8, 77u64, 0.5f32, 1.5f32), (0x3F, 88, 2.0, 3.0)] {
            b.push(mask);
            put_varint(&mut b, 123);
            put_varint(&mut b, hash);
            if mask & 2 != 0 {
                b.push(2);
            }
            b.extend_from_slice(&start.to_le_bytes());
            b.extend_from_slice(&end.to_le_bytes());
            if mask & 16 != 0 {
                b.extend_from_slice(&0.3f32.to_le_bytes());
                b.extend_from_slice(&0.3f32.to_le_bytes());
            }
        }
        let l = decode(&b).unwrap();
        assert_eq!(l, vec![Line { hash: 77, start: 0.5, end: 1.5 }, Line { hash: 88, start: 2.0, end: 3.0 }]);
        b.push(0);
        assert_eq!(decode(&b), None, "trailing bytes mean it is not a caption");
    }

    #[test]
    fn reads_textmap_rows_and_markup() {
        let mut tm = vec![2u8];
        for (h, t) in [(10u64, "skip"), (20, "{F#she}{M#he} <unbreak>83</unbreak> {NICKNAME}{RUBY_B#note}x{RUBY_E#}")] {
            tm.push(3);
            put_varint(&mut tm, 1);
            put_varint(&mut tm, h);
            put_varint(&mut tm, t.len() as u64);
            tm.extend_from_slice(t.as_bytes());
        }
        let got = lookup_text(&tm, &HashSet::from([20]));
        assert_eq!(got.len(), 1);
        assert_eq!(clean(&got[&20], true, "Trailblazer"), "she 83 Trailblazerx");
        assert_eq!(clean(&got[&20], false, "Trailblazer"), "he 83 Trailblazerx");
    }

    #[test]
    fn video_table_rows() {
        let mut b = vec![0u8, 3];
        let video = "CS_Chap05_Act640.usm";
        let path = "Config/CutSceneCaption/CS_Chap05_Act640_Caption.json";
        b.push(video.len() as u8);
        b.extend_from_slice(video.as_bytes());
        b.extend_from_slice(&[1, path.len() as u8]);
        b.extend_from_slice(path.as_bytes());
        let mut t = HashMap::new();
        scan_video_table(&b, &mut t);
        assert_eq!(caption_path(&t, "CS_Chap05_Act640_m"), Some(path));
    }

    #[test]
    fn subtitle_formats() {
        let c = [Cue { start: 61.5, end: 3723.25, text: "a\nb".into() }];
        assert!(to_srt(&c).contains("00:01:01,500 --> 01:02:03,250"));
        let ass = to_ass(&c, "SDK_SC_Web", 1920, 1080);
        assert!(ass.contains("Dialogue: 0,0:01:01.50,1:02:03.25,Default,,0,0,0,,a\\Nb"));
        assert!(ass.contains("Style: Default,SDK_SC_Web,"));
    }
}
