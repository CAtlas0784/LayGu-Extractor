//! Wwise sound packages (`.pck`, AKPK) and the music tracks inside them.
//!
//! A package is a header with lookup tables (banks, streamed files and
//! "external" files) followed by the data. Streamed entries are `.wem` RIFF
//! files that vgmstream decodes directly. Neither game ships names for them,
//! so a track is identified by its package file name and numeric Wwise id.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::games::GameId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Bank,
    Stream,
    External,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PckEntry {
    pub kind: EntryKind,
    pub id: u64,
    pub offset: u64,
    pub size: u64,
    pub lang: u32,
}

fn u32le(b: &[u8], at: usize) -> Result<u32> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())).context("AKPK header truncated")
}

/// List the entries of an AKPK package (reads only the header).
pub fn read_pck(path: &Path) -> Result<Vec<PckEntry>> {
    let mut f = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut head = [0u8; 8];
    f.read_exact(&mut head)?;
    if &head[..4] != b"AKPK" {
        bail!("{} is not a Wwise package", path.display());
    }
    let hsize = u32::from_le_bytes(head[4..8].try_into().unwrap()) as usize;
    if hsize > 64 << 20 {
        bail!("AKPK header too large");
    }
    let mut body = vec![0u8; hsize];
    f.read_exact(&mut body)?;
    let lang_sz = u32le(&body, 4)? as usize;
    let bank_sz = u32le(&body, 8)? as usize;
    let stm_sz = u32le(&body, 12)? as usize;
    // Newer packages carry a fourth table (external files) and its size field.
    let (ext_sz, mut off) = if 20 + lang_sz + bank_sz + stm_sz < hsize { (u32le(&body, 16)? as usize, 20) } else { (0, 16) };
    off += lang_sz;
    let mut out = Vec::new();
    for (kind, size, wide_hint) in [(EntryKind::Bank, bank_sz, false), (EntryKind::Stream, stm_sz, false), (EntryKind::External, ext_sz, true)] {
        let tbl = body.get(off..off + size).context("AKPK table truncated")?;
        off += size;
        if size < 4 {
            continue;
        }
        let n = u32le(tbl, 0)? as usize;
        if n == 0 {
            continue;
        }
        let rec = (size - 4) / n;
        let wide = match rec {
            20 => false,
            24 => true,
            _ if wide_hint => true,
            _ => bail!("unexpected AKPK record size {rec}"),
        };
        for i in 0..n {
            let r = &tbl[4 + i * rec..4 + (i + 1) * rec];
            let (id, rest) = if wide { (u64::from_le_bytes(r[..8].try_into().unwrap()), &r[8..]) } else { (u32le(r, 0)? as u64, &r[4..]) };
            let block = u32le(rest, 0)?.max(1) as u64;
            let size = u32le(rest, 4)? as u64;
            let start = u32le(rest, 8)? as u64;
            let lang = u32le(rest, 12)?;
            out.push(PckEntry { kind, id, offset: start * block, size, lang });
        }
    }
    Ok(out)
}

/// Read one entry's bytes.
pub fn read_entry(path: &Path, e: &PckEntry) -> Result<Vec<u8>> {
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(e.offset))?;
    let mut buf = vec![0u8; e.size as usize];
    f.read_exact(&mut buf)?;
    Ok(buf)
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct WemInfo {
    pub channels: u16,
    pub sample_rate: u32,
    pub samples: u64,
}

impl WemInfo {
    pub fn seconds(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.samples as f64 / self.sample_rate as f64
        }
    }
}

/// Channel count, rate and length from a `.wem` RIFF header.
pub fn wem_info(head: &[u8]) -> Option<WemInfo> {
    if head.len() < 12 || &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return None;
    }
    let mut p = 12;
    let mut info: Option<WemInfo> = None;
    let mut fmt_tag = 0u16;
    let mut abps = 0u32;
    let mut block_align = 0u16;
    while p + 8 <= head.len() {
        let id = &head[p..p + 4];
        let size = u32::from_le_bytes(head[p + 4..p + 8].try_into().ok()?) as usize;
        let d = head.get(p + 8..(p + 8 + size).min(head.len()))?;
        if id == b"fmt " && d.len() >= 16 {
            fmt_tag = u16::from_le_bytes(d[0..2].try_into().ok()?);
            let channels = u16::from_le_bytes(d[2..4].try_into().ok()?);
            let sample_rate = u32::from_le_bytes(d[4..8].try_into().ok()?);
            abps = u32::from_le_bytes(d[8..12].try_into().ok()?);
            block_align = u16::from_le_bytes(d[12..14].try_into().ok()?);
            // Wwise Vorbis (0xFFFF) keeps the sample count inside the extended fmt.
            let samples = if fmt_tag == 0xFFFF && d.len() >= 0x1C { u32::from_le_bytes(d[0x18..0x1C].try_into().ok()?) as u64 } else { 0 };
            info = Some(WemInfo { channels, sample_rate, samples });
        } else if id == b"data" {
            if let Some(i) = info.as_mut() {
                if i.samples == 0 {
                    i.samples = match fmt_tag {
                        0x0001 | 0xFFFE if block_align > 0 => size as u64 / block_align as u64,
                        _ if abps > 0 => size as u64 * i.sample_rate as u64 / abps as u64,
                        _ => 0,
                    };
                }
            }
            break;
        }
        p += 8 + size + (size & 1);
    }
    info
}

/// One music track found in a game's packages.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicTrack {
    /// Stable id: `<package file name>/<wwise id>`.
    pub key: String,
    pub pck: PathBuf,
    pub entry: PckEntry,
    pub info: WemInfo,
}

impl MusicTrack {
    pub fn pck_name(&self) -> String {
        self.pck.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// Shortest streamed file counted as music (stingers and one-shots are shorter).
pub const MIN_MUSIC_SECONDS: f64 = 20.0;

fn is_voice_package(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["english", "chinese", "japanese", "korean"].iter().any(|l| n.starts_with(l))
}

/// Packages that hold music for a game, found under its data folder.
pub fn music_packages(game: GameId, data_dir: &Path) -> Vec<PathBuf> {
    let dirs: &[&str] = match game {
        GameId::Hsr => &["StreamingAssets/Audio/AudioPackage/Windows", "Persistent/Audio/AudioPackage/Windows"],
        GameId::NexusAnima => &["PersistentAssets/Audio/Pck", "StreamingAssets/Audio/Pck"],
        GameId::Genshin => &["StreamingAssets/AudioAssets", "Persistent/AudioAssets"],
        GameId::Zzz => &["StreamingAssets/Audio/Windows/Full", "Persistent/Audio/Windows/Full"],
        GameId::Hi3 | GameId::PetitPlanet => &[],
    };
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(data_dir.join(d)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.to_ascii_lowercase().ends_with(".pck") || is_voice_package(&name) {
                continue;
            }
            let keep = match game {
                // HSR splits music into its own Music<N>.pck packages; music
                // shipped in a patch lands in Persistent/Extra.pck.
                GameId::Hsr => name.starts_with("Music") || name.eq_ignore_ascii_case("Extra.pck"),
                // Nexus Anima mixes music into its streamed packages.
                GameId::NexusAnima => name.contains("Stream"),
                GameId::Genshin => name.starts_with("Music"),
                GameId::Zzz => name.starts_with("Streamed_SFX"),
                GameId::Hi3 | GameId::PetitPlanet => false,
            };
            if keep {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Every streamed track of at least `MIN_MUSIC_SECONDS` in the game's music packages.
pub fn scan_music(game: GameId, data_dir: &Path) -> Vec<MusicTrack> {
    let mut out = Vec::new();
    for pck in music_packages(game, data_dir) {
        let Ok(entries) = read_pck(&pck) else { continue };
        let Ok(mut f) = File::open(&pck) else { continue };
        let pck_name = pck.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for e in entries.into_iter().filter(|e| e.kind != EntryKind::Bank) {
            let mut head = vec![0u8; e.size.min(512) as usize];
            if f.seek(SeekFrom::Start(e.offset)).is_err() || f.read_exact(&mut head).is_err() {
                continue;
            }
            let Some(info) = wem_info(&head) else { continue };
            if info.seconds() < MIN_MUSIC_SECONDS {
                continue;
            }
            out.push(MusicTrack { key: format!("{pck_name}/{}", e.id), pck: pck.clone(), entry: e, info });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vorbis_wem_header() {
        // fmt chunk of a real HSR music track (Wwise Vorbis, 2ch 48 kHz).
        let fmt = hex::decode("ffff020080bb0000e753000000000000300000000231000087637400d9000000771234000000670024070000fd070000cf023900d03e0000b040000018cb69ec080b").unwrap();
        let mut riff = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        riff.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
        riff.extend_from_slice(&fmt);
        let i = wem_info(&riff).unwrap();
        assert_eq!((i.channels, i.sample_rate, i.samples), (2, 48000, 7_627_655));
        assert!((i.seconds() - 158.909).abs() < 0.01);
    }
}
