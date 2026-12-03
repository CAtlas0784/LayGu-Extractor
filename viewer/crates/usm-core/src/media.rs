//! Decryption planning (key selection + probes) and the ffmpeg / vgmstream
//! pipeline: thumbnails, playback files, exports.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;

use crate::crypto;
use crate::keys::{KeyStore, Resolution};
use crate::usm::{self, Decryption, DemuxOptions, DemuxResult, VideoCipher, VideoCodec};

#[derive(Debug, Clone, Default, Serialize)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub vgmstream: PathBuf,
}

impl Tools {
    pub fn ok(&self) -> bool {
        self.ffmpeg.is_file() && self.vgmstream.is_file()
    }
}

pub const H264_ERROR_PATTERNS: &[&str] = &[
    "error while decoding MB",
    "top block unavailable",
    "non-existing SPS",
    "Invalid NAL unit",
    "decode_slice_header error",
    "reference picture missing during reorder",
    "Reference ",
    "concealing",
    "SEI type",
];

fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

pub struct CmdOutput {
    pub status: i32,
    pub stderr: String,
}

/// Run a tool to completion, killing it if `cancel()` turns true.
pub fn run(cmd: &mut Command, cancel: &dyn Fn() -> bool) -> Result<CmdOutput> {
    hide_window(cmd);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn().with_context(|| format!("spawn {:?}", cmd.get_program()))?;
    let mut err = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = err.read_to_end(&mut s);
        String::from_utf8_lossy(&s).into_owned()
    });
    loop {
        if let Some(st) = child.try_wait()? {
            let stderr = reader.join().unwrap_or_default();
            return Ok(CmdOutput { status: st.code().unwrap_or(-1), stderr });
        }
        if cancel() {
            let _ = child.kill();
            let _ = child.wait();
            bail!("cancelled");
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn never() -> bool {
    false
}

/// What the scanner/UI shows for a file's key situation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyStatus {
    /// No encryption needed (plain stream).
    Plain,
    /// Legacy mask key available.
    Legacy,
    /// AES key available.
    Aes,
    /// Encrypted (AES nonce) but no key.
    MissingKey,
}

/// Cheap, I/O-light status for the grid (no ffmpeg).
pub fn quick_status(info: &usm::UsmInfo, res: &Resolution) -> KeyStatus {
    if info.encryption == "videoaes" {
        if res.aes.iter().any(|a| a.validated != Some(false)) {
            KeyStatus::Aes
        } else {
            KeyStatus::MissingKey
        }
    } else if !res.legacy.is_empty() {
        KeyStatus::Legacy
    } else {
        KeyStatus::Plain
    }
}

#[derive(Clone)]
pub struct Plan {
    pub dec: Decryption,
    pub hca_key: Option<u64>,
    pub label: String,
}

/// AES oracle on the first video packet: Some(true) if an H.264 start code
/// appears in the first 192 bytes after decrypt, Some(false) if not, None if
/// the stream is not H.264 (VP9/IVF cannot be judged this way).
pub fn aes_oracle(path: &Path, key: &[u8; 16], nonce: &[u8; 8]) -> Option<bool> {
    let mut r = usm::ChunkReader::open(path).ok()?;
    while let Ok(Some(c)) = r.next_chunk() {
        if c.is_video() && c.payload_type() == 0 {
            let range = c.payload_range();
            let counter = c.counter();
            let mut body = c.body;
            let p = &mut body[range];
            if VideoCodec::sniff(p) == VideoCodec::Ivf {
                return None;
            }
            crypto::decrypt_video_aes(p, key, nonce, counter);
            let w = &p[..p.len().min(192)];
            return Some(memchr::memmem::find(w, &[0, 0, 1]).is_some());
        }
    }
    None
}

/// Strictly decode the first `n` video packets with one legacy key.
pub fn probe_legacy_key(path: &Path, key: u64, tools: &Tools, n: usize) -> bool {
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(_) => return false,
    };
    let dec = Decryption { video: VideoCipher::Mask(crypto::generate_keys(key).0), adx_mask: None };
    let res = match usm::demux_to_dir(path, dir.path(), "probe", &dec, DemuxOptions { max_video_packets: Some(n), skip_audio: true }, &never) {
        Ok(r) => r,
        Err(_) => return false,
    };
    let (Some(v), Some(codec)) = (res.video_path, res.video_codec) else { return false };
    if codec == VideoCodec::Ivf {
        return true; // no rolling-XOR probe for VP9: keep candidate order
    }
    let mut cmd = Command::new(&tools.ffmpeg);
    cmd.args(["-nostdin", "-v", "error", "-err_detect", "explode", "-xerror", "-i"])
        .arg(&v)
        .args(["-map", "0:v:0", "-frames:v", "4", "-f", "null", "-"]);
    match run(&mut cmd, &never) {
        Ok(o) => o.status == 0 && !H264_ERROR_PATTERNS.iter().any(|p| o.stderr.contains(p)),
        Err(_) => false,
    }
}

/// Choose the decryption for a file exactly like `UsmConverter.convert_usm`.
pub fn plan(path: &Path, stem: &str, keys: &KeyStore, tools: &Tools) -> Result<Plan> {
    let res = keys.resolve_file(path);
    let nonce = usm::read_nonce(path);
    let is_aes = matches!(nonce, Some(n) if n.iter().any(|&b| b != 0));

    // Legacy choice (also feeds the ADX mask / HCA fallback for AES files).
    let legacy: Option<(u64, String)> = match res.legacy.len() {
        0 => None,
        1 => Some((res.legacy[0].key, res.legacy[0].source.clone())),
        _ if is_aes => Some((res.legacy[0].key, res.legacy[0].source.clone())),
        _ => {
            let pick = res
                .legacy
                .iter()
                .find(|c| probe_legacy_key(path, c.key, tools, 4))
                .unwrap_or(&res.legacy[0]);
            Some((pick.key, format!("{}{}", pick.source, pick.detail)))
        }
    };
    let legacy = legacy.filter(|(k, _)| *k != 0);

    if is_aes {
        let nonce = nonce.unwrap();
        let mut chosen = None;
        for c in &res.aes {
            if c.validated == Some(false) {
                continue;
            }
            let ok = match c.validated {
                Some(true) => true,
                _ => aes_oracle(path, &c.key, &nonce) != Some(false),
            };
            if ok {
                chosen = Some(c.clone());
                break;
            }
        }
        let c = chosen.ok_or_else(|| anyhow!("VideoAES-encrypted; no verified key for {stem} (import or refresh the key catalog)"))?;
        let mut dec = Decryption { video: VideoCipher::Aes { key: c.key, nonce }, adx_mask: None };
        if let Some((k, _)) = &legacy {
            dec.adx_mask = Some(crypto::generate_keys(*k).1);
        }
        return Ok(Plan {
            dec,
            hca_key: res.audio_key.or(legacy.as_ref().map(|l| l.0)),
            label: format!("AES-128 ({})", c.source),
        });
    }
    match legacy {
        Some((k, src)) => Ok(Plan { dec: Decryption::legacy(k), hca_key: res.audio_key.or(Some(k)), label: format!("legacy mask ({src})") }),
        None => Ok(Plan { dec: Decryption::plain(), hca_key: res.audio_key, label: "plain".into() }),
    }
}

/// Decode one demuxed audio track to WAV via vgmstream (ffmpeg fallback for ADX).
pub fn decode_audio(track: &usm::AudioTrack, hca_key: Option<u64>, tools: &Tools, cancel: &dyn Fn() -> bool) -> Result<PathBuf> {
    let wav = track.path.with_extension("wav");
    if let (Some(k), usm::AudioFormat::Hca) = (hca_key, track.format) {
        if let Some(dir) = track.path.parent() {
            std::fs::write(dir.join(".hcakey"), k.to_be_bytes())?;
        }
    }
    let mut cmd = Command::new(&tools.vgmstream);
    cmd.arg("-o").arg(&wav).arg(&track.path);
    let _ = run(&mut cmd, cancel)?;
    let ok = |p: &Path| std::fs::metadata(p).map(|m| m.len() > 44).unwrap_or(false);
    if !ok(&wav) && track.format == usm::AudioFormat::Adx {
        let mut cmd = Command::new(&tools.ffmpeg);
        cmd.args(["-y", "-nostdin", "-i"]).arg(&track.path).arg(&wav);
        let _ = run(&mut cmd, cancel)?;
    }
    if ok(&wav) {
        Ok(wav)
    } else {
        bail!("audio channel {} ({:?}) failed to decode", track.channel, track.format)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioOut {
    pub channel: u8,
    pub lang: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    /// Browser-playable: MP4(H.264+AAC) or WebM(VP9+Opus), one audio track.
    Preview,
    /// MP4 with every audio track (AAC), video stream-copied.
    ExportMp4,
    /// MKV with every audio track (AAC), video stream-copied.
    ExportMkv,
}

pub fn output_ext(codec: VideoCodec, c: Container) -> &'static str {
    match (c, codec) {
        (Container::Preview, VideoCodec::H264) => "mp4",
        (Container::Preview, VideoCodec::Ivf) => "webm",
        (Container::ExportMp4, _) => "mp4",
        (Container::ExportMkv, _) => "mkv",
    }
}

/// Subtitle streams to put into an export.
#[derive(Debug, Clone, Default)]
pub struct Subs {
    /// (ASS or SRT file, ISO 639-2 language, title); the first is the default.
    pub tracks: Vec<(PathBuf, String, String)>,
    /// Fonts attached to MKV files so players render the ASS in them.
    pub fonts: Vec<PathBuf>,
    /// Pad or cut the audio to the length of the video.
    pub fit_audio: bool,
}

/// Mux demuxed video + decoded WAVs into `out` (written atomically via `.part`).
#[allow(clippy::too_many_arguments)]
pub fn mux(
    video: &Path,
    codec: VideoCodec,
    audio: &[(PathBuf, AudioOut)],
    out: &Path,
    container: Container,
    subs: &Subs,
    tools: &Tools,
    cancel: &dyn Fn() -> bool,
) -> Result<()> {
    let ext = out.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_string();
    let part = out.with_extension(format!("part.{ext}"));
    let mut cmd = Command::new(&tools.ffmpeg);
    cmd.args(["-y", "-nostdin", "-v", "error"]);
    if codec == VideoCodec::H264 {
        cmd.args(["-r", "30"]);
    }
    cmd.arg("-i").arg(video);
    for (wav, _) in audio {
        cmd.arg("-i").arg(wav);
    }
    for (path, _, _) in &subs.tracks {
        cmd.arg("-i").arg(path);
    }
    cmd.args(["-map", "0:v:0"]);
    for (i, (_, meta)) in audio.iter().enumerate() {
        cmd.args(["-map", &format!("{}:a:0", i + 1)]);
        cmd.arg(format!("-metadata:s:a:{i}")).arg(format!("language={}", meta.lang));
        cmd.arg(format!("-metadata:s:a:{i}")).arg(format!("title={}", meta.title));
    }
    for (i, (_, lang, title)) in subs.tracks.iter().enumerate() {
        cmd.args(["-map", &format!("{}:s:0", 1 + audio.len() + i)]);
        cmd.arg(format!("-metadata:s:s:{i}")).arg(format!("language={lang}"));
        cmd.arg(format!("-metadata:s:s:{i}")).arg(format!("title={title}"));
    }
    if !subs.tracks.is_empty() {
        cmd.args(["-disposition:s:0", "default"]);
        if container == Container::ExportMkv {
            cmd.args(["-c:s", "ass"]);
            for font in &subs.fonts {
                cmd.arg("-attach").arg(font);
            }
            if !subs.fonts.is_empty() {
                cmd.args(["-metadata:s:t", "mimetype=application/x-truetype-font"]);
            }
        } else {
            cmd.args(["-c:s", "mov_text"]);
        }
    }
    cmd.args(["-c:v", "copy"]);
    if subs.fit_audio && !audio.is_empty() {
        cmd.args(["-af", "apad", "-shortest", "-fflags", "+shortest", "-max_interleave_delta", "100M"]);
    }
    if !audio.is_empty() {
        match (container, codec) {
            (Container::Preview, VideoCodec::Ivf) => cmd.args(["-c:a", "libopus", "-b:a", "160k"]),
            _ => cmd.args(["-c:a", "aac", "-b:a", "192k"]),
        };
    }
    match (container, codec) {
        (Container::Preview, VideoCodec::H264) | (Container::ExportMp4, VideoCodec::H264) => {
            cmd.args(["-movflags", "+faststart"]);
        }
        (Container::ExportMp4, VideoCodec::Ivf) => {
            cmd.args(["-strict", "-2", "-movflags", "+faststart"]);
        }
        _ => {}
    }
    let fmt = match (container, codec) {
        (Container::Preview, VideoCodec::Ivf) => "webm",
        (Container::ExportMkv, _) => "matroska",
        _ => "mp4",
    };
    cmd.args(["-f", fmt]).arg(&part);
    let o = run(&mut cmd, cancel)?;
    let size = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if o.status != 0 || size == 0 {
        let _ = std::fs::remove_file(&part);
        bail!("ffmpeg mux failed (exit {}): {}", o.status, o.stderr.lines().take(3).collect::<Vec<_>>().join(" | "));
    }
    if out.exists() {
        std::fs::remove_file(out)?;
    }
    std::fs::rename(&part, out)?;
    Ok(())
}

/// Grab one JPEG frame from the first packets of a USM.
pub fn thumbnail(path: &Path, plan: &Plan, tools: &Tools, out_jpg: &Path, width: u32) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let res = usm::demux_to_dir(path, dir.path(), "t", &plan.dec, DemuxOptions { max_video_packets: Some(150), skip_audio: true }, &never)?;
    let (Some(v), Some(codec)) = (res.video_path, res.video_codec) else { bail!("no video stream") };
    if let Some(p) = out_jpg.parent() {
        std::fs::create_dir_all(p)?;
    }
    // Skip the fade-in, then let ffmpeg's `thumbnail` filter pick the most
    // representative frame of the next ~1s (avoids blank white/black frames).
    for (seek, filter) in [("2", format!("thumbnail=30,scale={width}:-2")), ("0", format!("scale={width}:-2"))] {
        let mut cmd = Command::new(&tools.ffmpeg);
        cmd.args(["-y", "-nostdin", "-v", "error"]);
        if codec == VideoCodec::H264 {
            cmd.args(["-r", "30"]);
        }
        cmd.arg("-i").arg(&v).args(["-ss", seek, "-frames:v", "1", "-vf", &filter, "-q:v", "4"]).arg(out_jpg);
        let _ = run(&mut cmd, &never)?;
        if std::fs::metadata(out_jpg).map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(());
        }
    }
    bail!("ffmpeg produced no frame")
}

/// Full pipeline: demux + decrypt + decode audio + mux.
/// `channels`: which audio channels to include (None = all).
pub fn render(
    path: &Path,
    stem: &str,
    plan: &Plan,
    tools: &Tools,
    out: &Path,
    container: Container,
    channels: Option<&[u8]>,
    labels: &dyn Fn(u8) -> (String, String),
    cancel: &dyn Fn() -> bool,
) -> Result<DemuxResult> {
    render_with(path, stem, plan, tools, out, container, channels, labels, &[], &Subs::default(), cancel)
}

/// `render` plus extra ready-made audio tracks appended after the game's own
/// (e.g. the clean BGM track).
#[allow(clippy::too_many_arguments)]
pub fn render_with(
    path: &Path,
    stem: &str,
    plan: &Plan,
    tools: &Tools,
    out: &Path,
    container: Container,
    channels: Option<&[u8]>,
    labels: &dyn Fn(u8) -> (String, String),
    extra: &[(PathBuf, AudioOut)],
    subs: &Subs,
    cancel: &dyn Fn() -> bool,
) -> Result<DemuxResult> {
    let work = tempfile::Builder::new().prefix("laygu-").tempdir()?;
    let res = usm::demux_to_dir(path, work.path(), stem, &plan.dec, DemuxOptions::default(), cancel)?;
    let (Some(video), Some(codec)) = (res.video_path.clone(), res.video_codec) else { bail!("no video stream in {stem}") };
    let mut wavs = Vec::new();
    for t in &res.audio {
        if let Some(sel) = channels {
            if !sel.contains(&t.channel) {
                continue;
            }
        }
        if cancel() {
            bail!("cancelled");
        }
        match decode_audio(t, plan.hca_key, tools, cancel) {
            Ok(w) => {
                let (lang, title) = labels(t.channel);
                wavs.push((w, AudioOut { channel: t.channel, lang, title }));
            }
            Err(e) if e.to_string() == "cancelled" => return Err(e),
            Err(_) => {}
        }
    }
    wavs.extend(extra.iter().cloned());
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p)?;
    }
    mux(&video, codec, &wavs, out, container, subs, tools, cancel)?;
    Ok(res)
}
