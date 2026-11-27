//! Audio fingerprinting: find which music tracks play inside a cutscene.
//!
//! Neither game stores a "this cutscene uses that track" table we can read,
//! so the link is recovered from the sound itself. Both sides are reduced to
//! 8 kHz mono, turned into a spectrogram, and the strongest spectral peaks are
//! paired into hashes `(f1, f2, dt)` (the landmark scheme used by Shazam).
//! A music track matches a cutscene when many hashes agree on one time offset;
//! voice and effects mixed over the music only remove some of the hashes.

use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};
use rustfft::{num_complex::Complex32, FftPlanner};
use serde::{Deserialize, Serialize};

use crate::media::{run, Tools};

pub const SAMPLE_RATE: u32 = 8000;
const WIN: usize = 1024;
const HOP: usize = 256;
/// Frames per second of the spectrogram.
pub const FPS: f64 = SAMPLE_RATE as f64 / HOP as f64;
const F_LO: usize = 8; // ~60 Hz
const F_HI: usize = 400; // ~3.1 kHz
const PEAK_DF: usize = 12;
const PEAK_DT: usize = 3;
/// Peaks kept per second of audio (strongest first).
const PEAKS_PER_SEC: usize = 24;
const FANOUT: usize = 6;
const MAX_DT: u32 = 63;
const MAX_DF: i32 = 96;

/// Decode any audio file vgmstream/ffmpeg understands to 8 kHz mono i16.
pub fn pcm(input: &Path, tools: &Tools, work: &Path, cancel: &dyn Fn() -> bool) -> Result<Vec<i16>> {
    decode_raw(input, tools, work, 1, SAMPLE_RATE, cancel)
}

/// Decode to interleaved i16 at `rate` with `channels` channels.
pub fn decode_raw(input: &Path, tools: &Tools, work: &Path, channels: u32, rate: u32, cancel: &dyn Fn() -> bool) -> Result<Vec<i16>> {
    std::fs::create_dir_all(work)?;
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "a".into());
    let ext = input.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    // WAV goes straight to ffmpeg; game formats (wem, hca, adx) through vgmstream first.
    let wav = if ext == "wav" {
        input.to_path_buf()
    } else {
        let wav = work.join(format!("{stem}.fp.wav"));
        let mut cmd = Command::new(&tools.vgmstream);
        cmd.arg("-o").arg(&wav).arg(input);
        run(&mut cmd, cancel)?;
        if !wav.is_file() {
            bail!("vgmstream could not decode {}", input.display());
        }
        wav
    };
    let raw = work.join(format!("{stem}.fp.raw"));
    let mut cmd = Command::new(&tools.ffmpeg);
    cmd.args(["-y", "-nostdin", "-v", "error", "-i"])
        .arg(&wav)
        .args(["-ac", &channels.to_string(), "-ar", &rate.to_string(), "-f", "s16le"])
        .arg(&raw);
    let out = run(&mut cmd, cancel)?;
    if wav != input {
        let _ = std::fs::remove_file(&wav);
    }
    let bytes = std::fs::read(&raw).with_context(|| format!("ffmpeg resample failed: {}", out.stderr.trim()))?;
    let _ = std::fs::remove_file(&raw);
    Ok(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect())
}

/// Log-magnitude spectrogram, rows = frames, columns = bins F_LO..F_HI.
fn spectrogram(pcm: &[i16]) -> Vec<Vec<f32>> {
    if pcm.len() < WIN {
        return Vec::new();
    }
    let fft = FftPlanner::<f32>::new().plan_fft_forward(WIN);
    let hann: Vec<f32> = (0..WIN).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / WIN as f32).cos()).collect();
    let mut buf = vec![Complex32::new(0.0, 0.0); WIN];
    (0..=(pcm.len() - WIN) / HOP)
        .map(|fi| {
            let s = &pcm[fi * HOP..fi * HOP + WIN];
            for i in 0..WIN {
                buf[i] = Complex32::new(s[i] as f32 * hann[i], 0.0);
            }
            fft.process(&mut buf);
            buf[F_LO..F_HI].iter().map(|c| (c.norm_sqr() + 1.0).ln()).collect()
        })
        .collect()
}

/// Spectral peaks `(frame, bin)`: local maxima, thinned to the strongest per second.
fn peaks(spec: &[Vec<f32>]) -> Vec<(u32, u16)> {
    let nt = spec.len();
    if nt == 0 {
        return Vec::new();
    }
    let nf = spec[0].len();
    // separable max filter: frequency then time
    let fmax: Vec<Vec<f32>> = spec
        .iter()
        .map(|row| (0..nf).map(|f| row[f.saturating_sub(PEAK_DF)..(f + PEAK_DF + 1).min(nf)].iter().cloned().fold(f32::MIN, f32::max)).collect())
        .collect();
    let mut cand: Vec<(u32, u16, f32)> = Vec::new();
    for t in 0..nt {
        let (a, b) = (t.saturating_sub(PEAK_DT), (t + PEAK_DT + 1).min(nt));
        for f in 0..nf {
            let v = spec[t][f];
            if v < 6.0 {
                continue; // near-silence
            }
            if (a..b).all(|u| fmax[u][f] <= v) {
                cand.push((t as u32, f as u16, v));
            }
        }
    }
    // keep the strongest PEAKS_PER_SEC in each one-second window
    let win = FPS.round() as u32;
    let mut out = Vec::new();
    let mut i = 0;
    while i < cand.len() {
        let w = cand[i].0 / win;
        let mut j = i;
        while j < cand.len() && cand[j].0 / win == w {
            j += 1;
        }
        let mut group = cand[i..j].to_vec();
        group.sort_by(|x, y| y.2.total_cmp(&x.2));
        group.truncate(PEAKS_PER_SEC);
        group.sort_by_key(|p| (p.0, p.1));
        out.extend(group.into_iter().map(|(t, f, _)| (t, f)));
        i = j;
    }
    out
}

/// `(hash, anchor frame)` landmarks of a mono 8 kHz signal.
pub fn landmarks(pcm: &[i16]) -> Vec<(u32, u32)> {
    let p = peaks(&spectrogram(pcm));
    let mut out = Vec::with_capacity(p.len() * FANOUT);
    for (i, &(t1, f1)) in p.iter().enumerate() {
        let mut n = 0;
        for &(t2, f2) in &p[i + 1..] {
            let dt = t2 - t1;
            if dt == 0 {
                continue;
            }
            if dt > MAX_DT {
                break;
            }
            if (f2 as i32 - f1 as i32).abs() > MAX_DF {
                continue;
            }
            let h = ((f1 as u32) << 15) | ((f2 as u32) << 6) | dt;
            out.push((h, t1));
            n += 1;
            if n == FANOUT {
                break;
            }
        }
    }
    out
}

/// Searchable landmarks of many tracks: packed `hash << 40 | track << 24 | frame`.
#[derive(Default, Serialize, Deserialize)]
pub struct Index {
    pub tracks: Vec<String>,
    /// Length of each track in frames.
    pub frames: Vec<u32>,
    entries: Vec<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Match {
    pub track: String,
    /// Aligned landmark hits (confidence).
    pub score: u32,
    /// Where the music plays in the cutscene (seconds).
    pub at: f64,
    pub until: f64,
    /// Where that part starts inside the music track (seconds).
    pub track_at: f64,
}

impl Index {
    pub fn add(&mut self, key: String, marks: &[(u32, u32)], frames: u32) {
        let id = self.tracks.len() as u64;
        assert!(id < 1 << 16, "too many tracks for the packed index");
        self.tracks.push(key);
        self.frames.push(frames);
        self.entries.extend(marks.iter().map(|&(h, t)| (h as u64) << 40 | id << 24 | (t.min(0xFF_FFFF) as u64)));
    }

    pub fn finish(&mut self) {
        self.entries.sort_unstable();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut b = Vec::with_capacity(self.entries.len() * 8 + 1024);
        let meta = serde_json::to_vec(&(&self.tracks, &self.frames))?;
        b.extend_from_slice(b"LGFP1\0");
        b.extend_from_slice(&(meta.len() as u64).to_le_bytes());
        b.extend_from_slice(&meta);
        for e in &self.entries {
            b.extend_from_slice(&e.to_le_bytes());
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, b)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self> {
        let b = std::fs::read(path)?;
        if b.len() < 14 || &b[..6] != b"LGFP1\0" {
            bail!("not a fingerprint index");
        }
        let n = u64::from_le_bytes(b[6..14].try_into().unwrap()) as usize;
        let (tracks, frames): (Vec<String>, Vec<u32>) = serde_json::from_slice(&b[14..14 + n])?;
        let entries = b[14 + n..].chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect();
        Ok(Index { tracks, frames, entries })
    }

    /// Music tracks heard in a query (a cutscene's audio).
    pub fn search(&self, query: &[(u32, u32)], min_score: u32) -> Vec<Match> {
        use std::collections::HashMap;
        // (track, offset) -> query frames that agreed on it
        let mut votes: HashMap<(u32, i64), Vec<u32>> = HashMap::new();
        for &(h, tq) in query {
            let lo = (h as u64) << 40;
            let start = self.entries.partition_point(|&e| e < lo);
            for &e in self.entries[start..].iter().take_while(|&&e| e >> 40 == h as u64) {
                let track = ((e >> 24) & 0xFFFF) as u32;
                let tt = (e & 0xFF_FFFF) as i64;
                votes.entry((track, tt - tq as i64)).or_default().push(tq);
            }
        }
        // best offset per track, letting the two neighbouring offsets count too
        let mut best: HashMap<u32, (u32, i64)> = HashMap::new();
        for (&(track, off), v) in &votes {
            let n = v.len() as u32 + [off - 1, off + 1].iter().map(|o| votes.get(&(track, *o)).map_or(0, |x| x.len() as u32)).sum::<u32>();
            let e = best.entry(track).or_insert((0, off));
            if n > e.0 {
                *e = (n, off);
            }
        }
        let mut out: Vec<Match> = best
            .into_iter()
            .filter(|(_, (n, _))| *n >= min_score)
            .map(|(track, (score, off))| {
                let mut ts: Vec<u32> = (off - 1..=off + 1).filter_map(|o| votes.get(&(track, o))).flatten().copied().collect();
                ts.sort_unstable();
                // span covered by the agreeing hits, ignoring stray outliers at either end
                let k = ts.len() / 20;
                let (a, b) = (ts[k], ts[ts.len() - 1 - k]);
                Match {
                    track: self.tracks[track as usize].clone(),
                    score,
                    at: a as f64 / FPS,
                    until: b as f64 / FPS,
                    track_at: ((a as i64 + off).max(0)) as f64 / FPS,
                }
            })
            .collect();
        out.sort_by(|a, b| b.score.cmp(&a.score));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone_mix(seconds: f64, seed: u64) -> Vec<i16> {
        // a few drifting sine partials: deterministic "music"
        let n = (seconds * SAMPLE_RATE as f64) as usize;
        let mut x = seed;
        let mut freqs = vec![];
        for _ in 0..6 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            freqs.push(150.0 + (x >> 40) as f64 % 2500.0);
        }
        (0..n)
            .map(|i| {
                let t = i as f64 / SAMPLE_RATE as f64;
                // notes change every 0.5 s in a sequence that never repeats
                let seg = (t * 2.0) as u64;
                let step = |k: usize| {
                    let mut h = seg.wrapping_add((k as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ seed;
                    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                    ((h ^ (h >> 31)) % 17) as f64
                };
                let v: f64 = freqs.iter().enumerate().map(|(k, f)| (2.0 * std::f64::consts::PI * f * (1.0 + 0.03 * step(k)) * t).sin()).sum();
                (v / 6.0 * 12000.0) as i16
            })
            .collect()
    }

    #[test]
    fn finds_music_inside_a_noisy_mix_at_the_right_offset() {
        let song = tone_mix(60.0, 1);
        let other = tone_mix(60.0, 2);
        let mut idx = Index::default();
        idx.add("song".into(), &landmarks(&song), 0);
        idx.add("other".into(), &landmarks(&other), 0);
        idx.finish();
        // cutscene: 5 s of noise, then song from 20 s for 15 s, with noise on top
        let mut x = 7u64;
        let mut noise = || {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((x >> 33) as i32 % 3000 - 1500) as i16
        };
        let mut q: Vec<i16> = (0..5 * SAMPLE_RATE).map(|_| noise()).collect();
        q.extend(song[20 * SAMPLE_RATE as usize..35 * SAMPLE_RATE as usize].iter().map(|&s| s.saturating_add(noise())));
        let m = idx.search(&landmarks(&q), 20);
        assert_eq!(m.first().map(|m| m.track.as_str()), Some("song"), "{m:?}");
        let m = &m[0];
        assert!((m.at - 5.0).abs() < 1.0 && (m.track_at - 20.0).abs() < 1.0, "{m:?}");
        assert!(m.until > 15.0, "{m:?}");
    }
}

/// Landmarks of one music track and its length in frames.
pub fn track_landmarks(t: &crate::wwise::MusicTrack, tools: &Tools, work: &Path, cancel: &dyn Fn() -> bool) -> Result<(Vec<(u32, u32)>, u32)> {
    std::fs::create_dir_all(work)?;
    let wem = work.join(format!("{}.wem", t.entry.id));
    std::fs::write(&wem, crate::wwise::read_entry(&t.pck, &t.entry)?)?;
    let r = pcm(&wem, tools, work, cancel);
    let _ = std::fs::remove_file(&wem);
    let pcm = r?;
    Ok((landmarks(&pcm), (pcm.len() / HOP) as u32))
}

/// Landmarks of each audio track of a cutscene, keyed by channel.
pub fn cutscene_landmarks(
    usm_path: &Path,
    stem: &str,
    keys: &crate::keys::KeyStore,
    tools: &Tools,
    work: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<Vec<(u8, Vec<(u32, u32)>)>> {
    let plan = crate::media::plan(usm_path, stem, keys, tools)?;
    let dir = work.join(format!("fp-{stem}"));
    let opts = crate::usm::DemuxOptions { max_video_packets: Some(0), skip_audio: false };
    let res = crate::usm::demux_to_dir(usm_path, &dir, stem, &plan.dec, opts, cancel);
    let out = (|| -> Result<Vec<(u8, Vec<(u32, u32)>)>> {
        let mut v = Vec::new();
        for track in &res?.audio {
            let wav = crate::media::decode_audio(track, plan.hca_key, tools, cancel)?;
            v.push((track.channel, landmarks(&pcm(&wav, tools, &dir, cancel)?)));
        }
        Ok(v)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// Matches that do not overlap in the cutscene, best score first: identical
/// copies of a track (or rival guesses for one passage) keep only the best.
pub fn distinct_segments(matches: &[Match]) -> Vec<Match> {
    let mut sorted = matches.to_vec();
    sorted.sort_by(|a, b| b.score.cmp(&a.score));
    let mut keep: Vec<Match> = Vec::new();
    for m in sorted {
        let len = (m.until - m.at).max(0.1);
        let clash = keep.iter().any(|k| (m.until.min(k.until) - m.at.max(k.at)).max(0.0) > 0.5 * len);
        if !clash {
            keep.push(m);
        }
    }
    keep.sort_by(|a, b| a.at.total_cmp(&b.at));
    keep
}

/// Build a clean "BGM" track for a cutscene: each matched music passage is
/// placed at the time it plays in the cutscene (48 kHz stereo WAV).
/// Returns false when there is nothing to place.
pub fn build_bgm(
    matches: &[Match],
    tracks: &[crate::wwise::MusicTrack],
    tools: &Tools,
    work: &Path,
    out_wav: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<bool> {
    const R: f64 = 48_000.0;
    // the fingerprint span is trimmed to where peaks agreed; real passages run a little longer
    const PAD: f64 = 1.0;
    const FADE: usize = 2400; // 50 ms
    let segs = distinct_segments(matches);
    let mut out: Vec<i32> = Vec::new();
    std::fs::create_dir_all(work)?;
    for m in &segs {
        let Some(t) = tracks.iter().find(|t| t.key == m.track) else { continue };
        let wem = work.join(format!("{}.wem", t.entry.id));
        std::fs::write(&wem, crate::wwise::read_entry(&t.pck, &t.entry)?)?;
        let music = decode_raw(&wem, tools, work, 2, 48_000, cancel);
        let _ = std::fs::remove_file(&wem);
        let music = music?;
        let frames = music.len() / 2;
        let lead = PAD.min(m.at).min(m.track_at);
        let src0 = ((m.track_at - lead) * R) as usize;
        let dst0 = ((m.at - lead) * R) as usize;
        let n = (((m.until - m.at) + lead + PAD) * R) as usize;
        let n = n.min(frames.saturating_sub(src0));
        if n == 0 {
            continue;
        }
        if out.len() < (dst0 + n) * 2 {
            out.resize((dst0 + n) * 2, 0);
        }
        for i in 0..n {
            let fade = (i.min(n - 1 - i) as f32 / FADE as f32).min(1.0);
            for c in 0..2 {
                out[(dst0 + i) * 2 + c] += (music[(src0 + i) * 2 + c] as f32 * fade) as i32;
            }
        }
    }
    if out.is_empty() {
        return Ok(false);
    }
    let raw = out_wav.with_extension("raw");
    let bytes: Vec<u8> = out.iter().flat_map(|&s| (s.clamp(-32768, 32767) as i16).to_le_bytes()).collect();
    std::fs::write(&raw, bytes)?;
    let mut cmd = Command::new(&tools.ffmpeg);
    cmd.args(["-y", "-nostdin", "-v", "error", "-f", "s16le", "-ar", "48000", "-ac", "2", "-i"]).arg(&raw).arg(out_wav);
    let r = run(&mut cmd, cancel);
    let _ = std::fs::remove_file(&raw);
    r?;
    Ok(out_wav.is_file())
}
