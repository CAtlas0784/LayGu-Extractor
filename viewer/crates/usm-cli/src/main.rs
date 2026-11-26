//! Headless CLI for the Laygu Viewer core (scan / inspect / demux / export / thumb).
//!
//!   usm scan <hsr|nexus_anima> [root]
//!   usm inspect <file.usm>
//!   usm demux <file.usm> <out_dir> [--keys DIR]...        (prints sha1 of each stream)
//!   usm export <file.usm> <out.mp4|.mkv|.webm> [--keys DIR]... [--game hsr|nexus_anima]
//!   usm thumb <file.usm> <out.jpg> [--keys DIR]...
//!   usm keystat [--keys DIR]...
//!
//! Tools come from env LAYGU_FFMPEG / LAYGU_VGMSTREAM.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use sha1::{Digest, Sha1};
use usm_core::{games, keys::KeyStore, media, usm};

fn tools() -> media::Tools {
    media::Tools {
        ffmpeg: std::env::var("LAYGU_FFMPEG").map(PathBuf::from).unwrap_or_else(|_| "ffmpeg".into()),
        vgmstream: std::env::var("LAYGU_VGMSTREAM").map(PathBuf::from).unwrap_or_else(|_| "vgmstream-cli".into()),
    }
}

fn parse_game(s: &str) -> Result<games::GameId> {
    Ok(match s {
        "hsr" => games::GameId::Hsr,
        "nexus_anima" | "na" => games::GameId::NexusAnima,
        _ => bail!("unknown game {s}"),
    })
}

fn sha1_file(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut key_dirs = Vec::new();
    let mut game = games::GameId::Hsr;
    let mut pos = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--keys" => {
                key_dirs.push(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--game" => {
                game = parse_game(&args[i + 1])?;
                i += 2;
            }
            _ => {
                pos.push(args[i].clone());
                i += 1;
            }
        }
    }
    let never = || false;
    match pos.first().map(String::as_str) {
        Some("scan") => {
            let id = parse_game(pos.get(1).context("game")?)?;
            let inst = games::detect(id, pos.get(2).map(Path::new)).context("game not found")?;
            let files = games::scan(&inst);
            println!("{} root={} version={:?} dirs={:?} files={}", inst.title, inst.root.display(), inst.version, inst.video_dirs, files.len());
            for f in files.iter().take(5) {
                println!("  {} {}", f.rel, f.size);
            }
        }
        Some("index") => {
            let id = parse_game(pos.get(1).context("game")?)?;
            let inst = games::detect(id, pos.get(2).map(Path::new)).context("game not found")?;
            let ks = KeyStore::load(key_dirs);
            let t0 = std::time::Instant::now();
            let files = games::scan(&inst);
            let mut enc: HashMap<String, usize> = HashMap::new();
            let mut status: HashMap<String, usize> = HashMap::new();
            let mut codecs: HashMap<String, usize> = HashMap::new();
            for f in &files {
                let info = usm::inspect(&f.path)?;
                *enc.entry(info.encryption.clone()).or_default() += 1;
                *codecs.entry(format!("{:?}/{:?}x{}", info.video_codec, info.audio_format, info.audio_channels.len())).or_default() += 1;
                let st = media::quick_status(&info, &ks.resolve(&f.stem));
                *status.entry(format!("{st:?}")).or_default() += 1;
            }
            println!("{} files in {:.2}s", files.len(), t0.elapsed().as_secs_f32());
            println!("encryption {enc:?}\nstatus {status:?}\ncodecs {codecs:?}");
        }
        Some("inspect") => {
            let p = PathBuf::from(pos.get(1).context("file")?);
            println!("{}", serde_json::to_string_pretty(&usm::inspect(&p)?)?);
        }
        Some("keystat") => {
            let ks = KeyStore::load(key_dirs);
            println!("{}", serde_json::to_string_pretty(&ks.counts())?);
        }
        Some("demux") => {
            let p = PathBuf::from(pos.get(1).context("file")?);
            let out = PathBuf::from(pos.get(2).context("out")?);
            let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
            let ks = KeyStore::load(key_dirs);
            let plan = media::plan(&p, &stem, &ks, &tools())?;
            println!("plan: {}", plan.label);
            let r = usm::demux_to_dir(&p, &out, &stem, &plan.dec, Default::default(), &never)?;
            if let Some(v) = &r.video_path {
                println!("video {:?} packets={} clean={} sha1={}", r.video_codec, r.video_packets, r.first_packet_clean, sha1_file(v)?);
            }
            for a in &r.audio {
                println!("audio ch{} {:?} bytes={} sha1={}", a.channel, a.format, a.bytes, sha1_file(&a.path)?);
            }
        }
        Some("export") => {
            let p = PathBuf::from(pos.get(1).context("file")?);
            let out = PathBuf::from(pos.get(2).context("out")?);
            let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
            let ks = KeyStore::load(key_dirs);
            let t = tools();
            let plan = media::plan(&p, &stem, &ks, &t)?;
            println!("plan: {}", plan.label);
            let container = match out.extension().and_then(|e| e.to_str()) {
                Some("mkv") => media::Container::ExportMkv,
                Some("webm") => media::Container::Preview,
                _ => media::Container::ExportMp4,
            };
            let empty = HashMap::new();
            let labels = |c: u8| game.audio_label(c, &empty);
            let t0 = std::time::Instant::now();
            let r = media::render(&p, &stem, &plan, &t, &out, container, None, &labels, &never)?;
            println!("ok {:?} audio={} in {:.1}s", r.video_codec, r.audio.len(), t0.elapsed().as_secs_f32());
        }
        Some("thumb") => {
            let p = PathBuf::from(pos.get(1).context("file")?);
            let out = PathBuf::from(pos.get(2).context("out")?);
            let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
            let ks = KeyStore::load(key_dirs);
            let t = tools();
            let plan = media::plan(&p, &stem, &ks, &t)?;
            media::thumbnail(&p, &plan, &t, &out, 480)?;
            println!("ok {}", out.display());
        }
        _ => {
            eprintln!("usage: usm scan|inspect|demux|export|thumb|keystat ...");
        }
    }
    Ok(())
}
