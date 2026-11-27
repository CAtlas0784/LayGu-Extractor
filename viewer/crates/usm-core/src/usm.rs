//! CRI USM container reading and demuxing (with decryption).

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::crypto;

pub const NONCE_MARKER: &[u8] = b"<NULL>\x00VIDEO_HDRINFO\x00";

/// One raw USM chunk (`magic` + body, 8-byte header excluded).
pub struct Chunk {
    pub magic: [u8; 4],
    pub body: Vec<u8>,
}

impl Chunk {
    pub fn is_video(&self) -> bool {
        &self.magic == b"@SFV"
    }
    pub fn is_audio(&self) -> bool {
        &self.magic == b"@SFA"
    }
    pub fn payload_type(&self) -> u8 {
        self.body.get(7).copied().unwrap_or(0xFF) & 3
    }
    pub fn channel(&self) -> u8 {
        self.body.get(4).copied().unwrap_or(0)
    }
    pub fn counter(&self) -> u32 {
        if self.body.len() >= 12 {
            u32::from_be_bytes([self.body[8], self.body[9], self.body[10], self.body[11]])
        } else {
            0
        }
    }
    /// Stream payload: `body[off .. size - padding]` (empty if malformed).
    pub fn payload_range(&self) -> std::ops::Range<usize> {
        if self.body.len() < 4 {
            return 0..0;
        }
        let off = self.body[1] as usize;
        let pad = u16::from_be_bytes([self.body[2], self.body[3]]) as usize;
        let end = self.body.len().saturating_sub(pad);
        if off > end {
            0..0
        } else {
            off..end
        }
    }
}

pub struct ChunkReader<R: Read> {
    inner: R,
    pub truncated: bool,
}

impl ChunkReader<BufReader<File>> {
    pub fn open(path: &Path) -> Result<Self> {
        let f = File::open(path).with_context(|| format!("open {}", path.display()))?;
        Ok(Self::new(BufReader::with_capacity(1 << 20, f)))
    }
}

impl<R: Read> ChunkReader<R> {
    pub fn new(inner: R) -> Self {
        Self { inner, truncated: false }
    }

    pub fn next_chunk(&mut self) -> Result<Option<Chunk>> {
        let mut hdr = [0u8; 8];
        let mut got = 0;
        while got < 8 {
            let n = self.inner.read(&mut hdr[got..])?;
            if n == 0 {
                return Ok(None);
            }
            got += n;
        }
        let size = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
        let mut body = vec![0u8; size];
        let mut read = 0;
        while read < size {
            let n = self.inner.read(&mut body[read..])?;
            if n == 0 {
                self.truncated = true;
                return Ok(None);
            }
            read += n;
        }
        Ok(Some(Chunk { magic: [hdr[0], hdr[1], hdr[2], hdr[3]], body }))
    }
}

/// 8-byte VideoAES nonce (None = no VIDEO_HDRINFO marker found).
pub fn read_nonce(path: &Path) -> Option<[u8; 8]> {
    let mut r = ChunkReader::open(path).ok()?;
    while let Ok(Some(c)) = r.next_chunk() {
        if c.is_video() {
            let start = (c.body.get(1).copied().unwrap_or(0) as usize).min(c.body.len());
            let payload = &c.body[start..];
            if let Some(at) = memchr::memmem::find(payload, NONCE_MARKER) {
                if at >= 8 {
                    let mut n = [0u8; 8];
                    n.copy_from_slice(&payload[at - 8..at]);
                    return Some(n);
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    Ivf,
    H264,
}

impl VideoCodec {
    pub fn ext(self) -> &'static str {
        match self {
            VideoCodec::Ivf => "ivf",
            VideoCodec::H264 => "264",
        }
    }
    pub fn sniff(payload: &[u8]) -> Self {
        let head = &payload[..payload.len().min(32)];
        if payload.starts_with(b"DKIF") || memchr::memmem::find(head, b"VP90").is_some() {
            VideoCodec::Ivf
        } else {
            VideoCodec::H264
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioFormat {
    Hca,
    Adx,
}

impl AudioFormat {
    pub fn ext(self) -> &'static str {
        match self {
            AudioFormat::Hca => "hca",
            AudioFormat::Adx => "adx",
        }
    }
    pub fn sniff(payload: &[u8]) -> Self {
        if payload.starts_with(b"HCA")
            || payload.starts_with(&[0xC8, 0xC3, 0xC1])
            || payload.starts_with(&[0xFF, 0xFF])
        {
            AudioFormat::Hca
        } else {
            AudioFormat::Adx
        }
    }
}

/// How video packets are decrypted.
#[derive(Clone)]
pub enum VideoCipher {
    None,
    Mask([u8; 0x40]),
    Aes { key: [u8; 16], nonce: [u8; 8] },
}

#[derive(Clone)]
pub struct Decryption {
    pub video: VideoCipher,
    /// ADX XOR mask (from the legacy key); never applied to HCA.
    pub adx_mask: Option<[u8; 0x20]>,
}

impl Decryption {
    pub fn plain() -> Self {
        Self { video: VideoCipher::None, adx_mask: None }
    }
    pub fn legacy(key: u64) -> Self {
        let (v, a) = crypto::generate_keys(key);
        Self { video: VideoCipher::Mask(v), adx_mask: Some(a) }
    }
}

#[derive(Default, Clone, Copy)]
pub struct DemuxOptions {
    /// Stop after this many video stream packets (thumbnails / probes).
    pub max_video_packets: Option<usize>,
    /// Skip audio entirely.
    pub skip_audio: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioTrack {
    pub channel: u8,
    pub format: AudioFormat,
    pub path: PathBuf,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DemuxResult {
    pub video_path: Option<PathBuf>,
    pub video_codec: Option<VideoCodec>,
    pub video_packets: usize,
    pub audio: Vec<AudioTrack>,
    /// H.264 sanity check of the first packet (start code within 64..256).
    pub first_packet_clean: bool,
}

fn has_start_code(p: &[u8]) -> bool {
    if p.len() <= 160 {
        return true;
    }
    let w = &p[64..p.len().min(256)];
    memchr::memmem::find(w, &[0, 0, 1]).is_some()
}

/// Demux (and decrypt) a USM into elementary streams in `out_dir`.
pub fn demux_to_dir(
    usm: &Path,
    out_dir: &Path,
    stem: &str,
    dec: &Decryption,
    opts: DemuxOptions,
    cancel: &dyn Fn() -> bool,
) -> Result<DemuxResult> {
    std::fs::create_dir_all(out_dir)?;
    let mut reader = ChunkReader::open(usm)?;
    let mut video: Option<(BufWriter<File>, PathBuf, VideoCodec)> = None;
    let mut audio: Vec<(u8, AudioFormat, BufWriter<File>, PathBuf, u64)> = Vec::new();
    let mut packets = 0usize;
    let mut first_clean = true;
    let mut n = 0usize;

    while let Some(chunk) = reader.next_chunk()? {
        n += 1;
        if n % 128 == 0 && cancel() {
            bail!("cancelled");
        }
        if chunk.payload_type() != 0 {
            continue;
        }
        if chunk.is_video() {
            if let Some(max) = opts.max_video_packets {
                if packets >= max {
                    if opts.skip_audio {
                        break;
                    }
                    continue;
                }
            }
            let range = chunk.payload_range();
            let counter = chunk.counter();
            let mut body = chunk.body;
            let payload = &mut body[range];
            let first = video.is_none();
            if first {
                let codec = VideoCodec::sniff(payload);
                let p = out_dir.join(format!("{stem}.{}", codec.ext()));
                let w = BufWriter::with_capacity(1 << 20, File::create(&p)?);
                video = Some((w, p, codec));
            }
            match &dec.video {
                VideoCipher::None => {}
                VideoCipher::Mask(vk) => crypto::decrypt_video_mask(payload, vk),
                VideoCipher::Aes { key, nonce } => crypto::decrypt_video_aes(payload, key, nonce, counter),
            }
            let (w, _, codec) = video.as_mut().unwrap();
            if first && *codec == VideoCodec::H264 && !has_start_code(payload) {
                first_clean = false;
            }
            w.write_all(payload)?;
            packets += 1;
        } else if chunk.is_audio() && !opts.skip_audio {
            let ch = chunk.channel();
            let range = chunk.payload_range();
            let mut body = chunk.body;
            let payload = &mut body[range];
            let idx = match audio.iter().position(|a| a.0 == ch) {
                Some(i) => i,
                None => {
                    let fmt = AudioFormat::sniff(payload);
                    let p = out_dir.join(format!("{stem}_track{ch}.{}", fmt.ext()));
                    let w = BufWriter::new(File::create(&p)?);
                    audio.push((ch, fmt, w, p, 0));
                    audio.len() - 1
                }
            };
            let entry = &mut audio[idx];
            if entry.1 == AudioFormat::Adx {
                if let Some(mask) = &dec.adx_mask {
                    crypto::decrypt_audio_mask(payload, mask);
                }
            }
            entry.2.write_all(payload)?;
            entry.4 += payload.len() as u64;
        }
    }
    if reader.truncated {
        bail!("USM is truncated or corrupt (container ends mid-packet)");
    }
    let (video_path, video_codec) = match video {
        Some((mut w, p, c)) => {
            w.flush()?;
            (Some(p), Some(c))
        }
        None => (None, None),
    };
    let mut tracks = Vec::new();
    audio.sort_by_key(|a| a.0);
    for (ch, fmt, mut w, p, bytes) in audio {
        w.flush()?;
        tracks.push(AudioTrack { channel: ch, format: fmt, path: p, bytes });
    }
    Ok(DemuxResult { video_path, video_codec, video_packets: packets, audio: tracks, first_packet_clean: first_clean })
}

/// Video length from the `@SFV` header table: (total_frames, framerate_n, framerate_d).
/// Present in every USM, with or without audio.
pub fn video_timing(path: &Path) -> Option<(u32, u32, u32)> {
    let mut r = ChunkReader::open(path).ok()?;
    for _ in 0..64 {
        let c = r.next_chunk().ok()??;
        if c.is_video() && c.payload_type() == 1 {
            let row = utf_first_row(&c.body[c.payload_range()])?;
            let get = |k: &str| row.iter().find(|(n, _)| n == k).map(|(_, v)| *v as u32);
            return Some((get("total_frames")?, get("framerate_n")?, get("framerate_d").unwrap_or(1)));
        }
    }
    None
}

/// Integer columns of the first row of a CRI `@UTF` table.
fn utf_first_row(b: &[u8]) -> Option<Vec<(String, u64)>> {
    if b.get(..4)? != b"@UTF" {
        return None;
    }
    let size = u32::from_be_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    let t = b.get(8..8 + size)?;
    let be16 = |o: usize| t.get(o..o + 2).map(|x| u16::from_be_bytes([x[0], x[1]]) as usize);
    let be32 = |o: usize| t.get(o..o + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]) as usize);
    let (rows_off, str_off) = (be16(2)?, be32(4)?);
    let ncol = be16(16)?;
    let name = |o: usize| -> Option<String> {
        let s = t.get(str_off + o..)?;
        Some(String::from_utf8_lossy(&s[..s.iter().position(|&c| c == 0)?]).into_owned())
    };
    let width = |ty: u8| match ty {
        0 | 1 => Some(1),
        2 | 3 => Some(2),
        4 | 5 | 8 | 0xA => Some(4),
        6 | 7 | 0xB => Some(8),
        _ => None,
    };
    let int = |raw: &[u8], ty: u8| -> Option<u64> {
        Some(match ty {
            0 | 1 => raw[0] as u64,
            2 | 3 => u16::from_be_bytes([raw[0], raw[1]]) as u64,
            4 | 5 => u32::from_be_bytes(raw.try_into().ok()?) as u64,
            6 | 7 => u64::from_be_bytes(raw.try_into().ok()?),
            _ => return None,
        })
    };
    let (mut p, mut q, mut out) = (24usize, rows_off, Vec::new());
    for _ in 0..ncol {
        let fl = *t.get(p)?;
        let col = name(be32(p + 1)?)?;
        p += 5;
        let (st, ty) = (fl & 0xF0, fl & 0x0F);
        let w = width(ty)?;
        let raw = match st {
            0x30 => {
                p += w;
                t.get(p - w..p)?
            }
            0x50 => {
                q += w;
                t.get(q - w..q)?
            }
            _ => continue,
        };
        if let Some(v) = int(raw, ty) {
            out.push((col, v));
        }
    }
    Some(out)
}

/// Cheap header facts used by the scanner (reads only the first chunks).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsmInfo {
    pub nonce: Option<String>,
    /// "videoaes" | "legacy-or-plain" | "unknown"
    pub encryption: String,
    pub video_codec: Option<VideoCodec>,
    pub audio_channels: Vec<u8>,
    pub audio_format: Option<AudioFormat>,
}

/// Reads only chunk headers + the first bytes of stream payloads (seeking past
/// the rest), so indexing a 1,000-file install stays fast even on HDDs.
/// Header chunks (type != 0) are small and read whole to find the nonce.
pub fn inspect(path: &Path) -> Result<UsmInfo> {
    use std::io::{Seek, SeekFrom};
    let mut info = UsmInfo { encryption: "unknown".into(), ..Default::default() };
    let mut f = BufReader::with_capacity(64 * 1024, File::open(path).with_context(|| format!("open {}", path.display()))?);
    let mut stream_chunks_after_video = 0usize;
    for _ in 0..400 {
        let mut hdr = [0u8; 8];
        if f.read_exact(&mut hdr).is_err() {
            break;
        }
        let magic = &hdr[..4];
        let size = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
        let is_v = magic == b"@SFV";
        let is_a = magic == b"@SFA";
        if !(is_v || is_a) || size < 8 {
            f.seek(SeekFrom::Current(size as i64))?;
            continue;
        }
        let mut head = [0u8; 8];
        f.read_exact(&mut head)?;
        let ptype = head[7] & 3;
        let off = head[1] as usize;
        let pad = u16::from_be_bytes([head[2], head[3]]) as usize;
        if ptype != 0 {
            // header/section chunk: read whole (small) to look for the nonce
            let mut rest = vec![0u8; size - 8];
            f.read_exact(&mut rest)?;
            if is_v && info.nonce.is_none() && size <= 1 << 20 {
                let mut body = head.to_vec();
                body.extend_from_slice(&rest);
                let start = off.min(body.len());
                if let Some(at) = memchr::memmem::find(&body[start..], NONCE_MARKER) {
                    if at >= 8 {
                        let n = &body[start + at - 8..start + at];
                        info.encryption = if n.iter().any(|&b| b != 0) { "videoaes" } else { "legacy-or-plain" }.into();
                        info.nonce = Some(hex::encode(n));
                    }
                }
            }
            continue;
        }
        // stream packet: peek the first 32 payload bytes, skip the rest
        let end = size.saturating_sub(pad);
        let mut consumed = 8usize;
        if off >= 8 && off < end {
            f.seek(SeekFrom::Current((off - 8) as i64))?;
            let want = (end - off).min(32);
            let mut peek = vec![0u8; want];
            f.read_exact(&mut peek)?;
            consumed = off + want;
            if is_v && info.video_codec.is_none() {
                info.video_codec = Some(VideoCodec::sniff(&peek));
            } else if is_a && !info.audio_channels.contains(&head[4]) {
                if info.audio_format.is_none() {
                    info.audio_format = Some(AudioFormat::sniff(&peek));
                }
                info.audio_channels.push(head[4]);
            }
        }
        f.seek(SeekFrom::Current((size - consumed) as i64))?;
        if info.video_codec.is_some() {
            stream_chunks_after_video += 1;
            if info.nonce.is_some() && stream_chunks_after_video > 24 {
                break;
            }
        }
    }
    info.audio_channels.sort();
    Ok(info)
}
