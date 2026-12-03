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

use anyhow::{Context, Result};
use sha1::{Digest, Sha1};
use usm_core::{games, keys::KeyStore, media, usm};

fn tools() -> media::Tools {
    media::Tools {
        ffmpeg: std::env::var("LAYGU_FFMPEG").map(PathBuf::from).unwrap_or_else(|_| "ffmpeg".into()),
        vgmstream: std::env::var("LAYGU_VGMSTREAM").map(PathBuf::from).unwrap_or_else(|_| "vgmstream-cli".into()),
    }
}

fn tempfile_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("usm-{name}-{}", std::process::id()))
}

fn parse_game(s: &str) -> Result<games::GameId> {
    Ok(match s {
        "na" => games::GameId::NexusAnima,
        _ => games::GameId::ALL.into_iter().find(|g| g.slug() == s).with_context(|| format!("unknown game {s}"))?,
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
    let mut subs_lang = None;
    let mut pos = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--keys" => {
                key_dirs.push(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--subs" => {
                subs_lang = Some(args.get(i + 1).context("--subs <lang>")?.clone());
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
            let ks = KeyStore::load(id, key_dirs);
            let t0 = std::time::Instant::now();
            let files = games::scan(&inst);
            let mut enc: HashMap<String, usize> = HashMap::new();
            let mut status: HashMap<String, usize> = HashMap::new();
            let mut codecs: HashMap<String, usize> = HashMap::new();
            for f in &files {
                let info = usm::inspect(&f.path)?;
                *enc.entry(info.encryption.clone()).or_default() += 1;
                *codecs.entry(format!("{:?}/{:?}x{}", info.video_codec, info.audio_format, info.audio_channels.len())).or_default() += 1;
                let st = media::quick_status(&info, &ks.resolve_file(&f.path));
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
            let ks = KeyStore::load(game, key_dirs);
            println!("{}", serde_json::to_string_pretty(&ks.counts())?);
        }
        Some("demux") => {
            let p = PathBuf::from(pos.get(1).context("file")?);
            let out = PathBuf::from(pos.get(2).context("out")?);
            let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
            let ks = KeyStore::load(game, key_dirs);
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
            let ks = KeyStore::load(game, key_dirs);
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
            // --subs <lang>: put the HSR subtitles into the export
            let work = std::env::temp_dir().join(format!("usm-subs-{}", std::process::id()));
            let mut subs = media::Subs::default();
            if let Some(lang) = &subs_lang {
                use usm_core::captions;
                let inst = games::detect(games::GameId::Hsr, None).context("game not found")?;
                let (_, textmap) = captions::languages(&inst.data_dir).into_iter().find(|(l, _)| l == lang).context("language not installed")?;
                let cues = captions::cues(&inst.data_dir, &captions::video_table(&inst.data_dir), &std::fs::read(textmap)?, &stem);
                anyhow::ensure!(!cues.is_empty(), "no subtitles for {stem}");
                let mkv = container == media::Container::ExportMkv;
                let font = captions::game_font(&inst.data_dir, lang);
                let family = font.as_deref().and_then(captions::font_family).unwrap_or_else(|| "Arial".into());
                std::fs::create_dir_all(&work)?;
                let file = work.join(if mkv { "sub.ass" } else { "sub.srt" });
                std::fs::write(&file, if mkv { captions::to_ass(&cues, &family, 1920, 1080) } else { captions::to_srt(&cues) })?;
                subs.tracks.push((file, "und".into(), lang.clone()));
                subs.fonts.extend(font.filter(|_| mkv));
            }
            let r = media::render_with(&p, &stem, &plan, &t, &out, container, None, &labels, &[], &subs, &never);
            let _ = std::fs::remove_dir_all(&work);
            let r = r?;
            println!("ok {:?} audio={} in {:.1}s", r.video_codec, r.audio.len(), t0.elapsed().as_secs_f32());
        }
        Some("music") => {
            // usm music <game> [root]  -> list music tracks
            let id = parse_game(pos.get(1).context("game")?)?;
            let inst = games::detect(id, pos.get(2).map(Path::new)).context("game not found")?;
            let tracks = usm_core::wwise::scan_music(id, &inst.data_dir);
            let total: f64 = tracks.iter().map(|t| t.info.seconds()).sum();
            for t in tracks.iter().take(10) {
                println!("{:<40} {:>7.1}s {}ch", t.key, t.info.seconds(), t.info.channels);
            }
            println!("{} tracks, {:.1} hours", tracks.len(), total / 3600.0);
        }
        Some("music-index") => {
            // usm music-index <game> <out.fp>
            let id = parse_game(pos.get(1).context("game")?)?;
            let out = PathBuf::from(pos.get(2).context("out file")?);
            let inst = games::detect(id, None).context("game not found")?;
            let tracks = usm_core::wwise::scan_music(id, &inst.data_dir);
            let tools = tools();
            let work = std::env::temp_dir().join("laygu-fp");
            let next = std::sync::atomic::AtomicUsize::new(0);
            let results = std::sync::Mutex::new(Vec::new());
            let t0 = std::time::Instant::now();
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(12);
            std::thread::scope(|s| {
                for w in 0..threads {
                    let (tracks, tools, next, results) = (&tracks, &tools, &next, &results);
                    let work = work.join(w.to_string());
                    s.spawn(move || loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(t) = tracks.get(i) else { break };
                        match usm_core::fingerprint::track_landmarks(t, tools, &work, &|| false) {
                            Ok(r) => results.lock().unwrap().push((i, r)),
                            Err(e) => eprintln!("{}: {e}", t.key),
                        }
                        if i % 100 == 0 {
                            eprintln!("{i}/{}", tracks.len());
                        }
                    });
                }
            });
            let mut results = results.into_inner().unwrap();
            results.sort_by_key(|r| r.0);
            let mut idx = usm_core::fingerprint::Index::default();
            for (i, (marks, frames)) in results {
                idx.add(tracks[i].key.clone(), &marks, frames);
            }
            idx.finish();
            idx.save(&out)?;
            println!("{} tracks, {} landmarks, {:.1}s", idx.tracks.len(), idx.len(), t0.elapsed().as_secs_f64());
        }
        Some("music-match") => {
            // usm music-match <file.usm> <index.fp> [--keys DIR]
            let p = PathBuf::from(pos.get(1).context("usm")?);
            let idx = usm_core::fingerprint::Index::load(Path::new(pos.get(2).context("index")?))?;
            let stem = usm_core::keys::stem_of(&p.to_string_lossy()).to_string();
            let ks = KeyStore::load(game, key_dirs);
            let t0 = std::time::Instant::now();
            let q = usm_core::fingerprint::cutscene_landmarks(&p, &stem, &ks, &tools(), &std::env::temp_dir().join("laygu-fp"), &|| false)?;
            if q.is_empty() {
                println!("no audio");
            }
            println!("{:.1}s", t0.elapsed().as_secs_f64());
            for (ch, q) in &q {
                println!("-- channel {ch}: {} landmarks", q.len());
                for m in idx.search(q, 15).iter().take(4) {
                    println!("   {:<40} score {:>5}  cutscene {:>6.1}-{:>6.1}s  track @ {:>6.1}s", m.track, m.score, m.at, m.until, m.track_at);
                }
            }
        }
        Some("music-scan") => {
            // usm music-scan <game> <index.fp> [min_score] --keys DIR : match every cutscene
            let id = parse_game(pos.get(1).context("game")?)?;
            let idx = usm_core::fingerprint::Index::load(Path::new(pos.get(2).context("index")?))?;
            let min: u32 = pos.get(3).and_then(|s| s.parse().ok()).unwrap_or(80);
            let inst = games::detect(id, None).context("game not found")?;
            let files = games::scan(&inst);
            let ks = KeyStore::load(game, key_dirs);
            let tools = tools();
            let next = std::sync::atomic::AtomicUsize::new(0);
            let (mut hits, mut silent, mut done) = (0usize, 0usize, 0usize);
            let stats = std::sync::Mutex::new((&mut hits, &mut silent, &mut done));
            std::thread::scope(|s| {
                for w in 0..6 {
                    let (files, idx, ks, tools, next, stats) = (&files, &idx, &ks, &tools, &next, &stats);
                    s.spawn(move || loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(f) = files.get(i) else { break };
                        let work = std::env::temp_dir().join(format!("laygu-fp-scan{w}"));
                        let r = usm_core::fingerprint::cutscene_landmarks(&f.path, &f.stem, ks, tools, &work, &|| false);
                        let mut st = stats.lock().unwrap();
                        *st.2 += 1;
                        match r {
                            Ok(tracks) if tracks.is_empty() => *st.1 += 1,
                            Ok(tracks) => {
                                if let Some((_, q)) = tracks.first() {
                                    for m in idx.search(q, min).iter().take(3) {
                                        *st.0 += 1;
                                        println!("{:<44} {:<36} score {:>5}  {:>6.1}-{:>6.1}s  track @ {:>6.1}s", f.stem, m.track, m.score, m.at, m.until, m.track_at);
                                    }
                                }
                            }
                            Err(e) => eprintln!("{}: {e}", f.stem),
                        }
                        if *st.2 % 100 == 0 {
                            eprintln!("{}/{}", st.2, files.len());
                        }
                    });
                }
            });
            println!("{} cutscenes, {} without audio, {} matches >= {min}", files.len(), silent, hits);
        }
        Some("voice-test") => {
            // usm voice-test <game> <file.usm> <index.fp> <out_dir> --keys DIR
            use usm_core::{fingerprint, separate};
            let id = parse_game(pos.get(1).context("game")?)?;
            let p = PathBuf::from(pos.get(2).context("usm")?);
            let idx = fingerprint::Index::load(Path::new(pos.get(3).context("index")?))?;
            let out = PathBuf::from(pos.get(4).context("out dir")?);
            std::fs::create_dir_all(&out)?;
            let inst = games::detect(id, None).context("game not found")?;
            let stem = usm_core::keys::stem_of(&p.to_string_lossy()).to_string();
            let ks = KeyStore::load(game, key_dirs);
            let tools = tools();
            let work = std::env::temp_dir().join("laygu-voice");
            let q = fingerprint::cutscene_landmarks(&p, &stem, &ks, &tools, &work, &|| false)?;
            let matches = q.first().map(|(_, q)| idx.search(q, 60)).unwrap_or_default();
            // original audio of the first track
            let plan = media::plan(&p, &stem, &ks, &tools)?;
            let dem = usm::demux_to_dir(&p, &work, &stem, &plan.dec, usm::DemuxOptions { max_video_packets: Some(0), skip_audio: false }, &|| false)?;
            let wav = media::decode_audio(dem.audio.first().context("no audio")?, plan.hca_key, &tools, &|| false)?;
            let mut mix = separate::split(&fingerprint::decode_raw(&wav, &tools, &work, 2, 48000, &|| false)?);
            let orig = mix.clone();
            let tracks = usm_core::wwise::scan_music(id, &inst.data_dir);
            let r = separate::RATE as f64;
            for m in &matches {
                let t = tracks.iter().find(|t| t.key == m.track).context("track")?;
                let wem = work.join(format!("{}.wem", t.entry.id));
                std::fs::write(&wem, usm_core::wwise::read_entry(&t.pck, &t.entry)?)?;
                let music = separate::split(&fingerprint::decode_raw(&wem, &tools, &work, 2, 48000, &|| false)?);
                let at = (m.at * r) as usize;
                let len = (((m.until - m.at).min(20.0)) * r) as usize;
                let guess = ((m.track_at - m.at) * r) as i64;
                let Some(lag) = separate::fine_lag(&mix, &music, at, len, guess, (0.3 * r) as usize) else { continue };
                let from = (at as f64 - 2.0 * r).max(0.0) as usize;
                let to = ((m.until + 2.0) * r) as usize;
                let ratio = if std::env::var("LAYGU_SPECTRAL").is_ok() { separate::subtract_spectral(&mut mix, &music, lag, from, to, 1.5) } else { separate::subtract(&mut mix, &music, lag, from, to) };
                println!("{:<36} score {:>4}  {:>6.1}-{:>6.1}s  lag {:+.4}s (guess {:+.4})  removed {:.1} dB", m.track, m.score, m.at, m.until, lag as f64 / r, guess as f64 / r, -10.0 * ratio.log10());
            }
            for (name, data) in [("original", &orig), ("voice", &mix)] {
                let raw = out.join(format!("{stem}_{name}.raw"));
                std::fs::write(&raw, separate::join(data).iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>())?;
                let mut cmd = std::process::Command::new(&tools.ffmpeg);
                cmd.args(["-y", "-v", "error", "-f", "s16le", "-ar", "48000", "-ac", "2", "-i"]).arg(&raw).arg(out.join(format!("{stem}_{name}.wav")));
                media::run(&mut cmd, &|| false)?;
                let _ = std::fs::remove_file(raw);
            }
            let _ = std::fs::remove_dir_all(&work);
        }
        Some("music-query") => {
            // usm music-query <audio file> <index.fp> [start_s] [len_s]  (pipeline self-check)
            let p = PathBuf::from(pos.get(1).context("audio")?);
            let idx = usm_core::fingerprint::Index::load(Path::new(pos.get(2).context("index")?))?;
            let pcm = usm_core::fingerprint::pcm(&p, &tools(), &std::env::temp_dir().join("laygu-fp"), &|| false)?;
            let sr = usm_core::fingerprint::SAMPLE_RATE as f64;
            let a = pos.get(3).and_then(|s| s.parse::<f64>().ok()).map_or(0, |s| (s * sr) as usize).min(pcm.len());
            let b = pos.get(4).and_then(|s| s.parse::<f64>().ok()).map_or(pcm.len(), |l| a + (l * sr) as usize).min(pcm.len());
            let q = usm_core::fingerprint::landmarks(&pcm[a..b]);
            println!("{} landmarks from {:.1}s of audio", q.len(), (b - a) as f64 / sr);
            for m in idx.search(&q, 15).iter().take(5) {
                println!("   {:<40} score {:>5}  query {:>6.1}-{:>6.1}s  track @ {:>6.1}s", m.track, m.score, m.at, m.until, m.track_at);
            }
        }
        Some("corr") => {
            // usm corr <file.usm> <track.wem> [offset_s] --keys DIR
            // Is this track mixed into the cutscene audio? Per 5 s window, the lag
            // (around the given offset) where the waveforms correlate best, and
            // how far that peak stands out (z). A real copy gives one steady lag.
            use usm_core::fingerprint;
            let p = PathBuf::from(pos.get(1).context("usm")?);
            let wem = PathBuf::from(pos.get(2).context("wem")?);
            let offset: f64 = pos.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let stem = usm_core::keys::stem_of(&p.to_string_lossy()).to_string();
            let ks = KeyStore::load(game, key_dirs);
            let t = tools();
            let work = std::env::temp_dir().join("laygu-corr");
            let plan = media::plan(&p, &stem, &ks, &t)?;
            let dem = usm::demux_to_dir(&p, &work, &stem, &plan.dec, usm::DemuxOptions { max_video_packets: Some(0), skip_audio: false }, &|| false)?;
            let wav = media::decode_audio(dem.audio.first().context("no audio")?, plan.hca_key, &t, &|| false)?;
            // 8 kHz -> 2 kHz is plenty for "same recording or not"
            let down = |x: Vec<i16>| -> Vec<f32> { x.chunks(4).map(|c| c.iter().map(|&s| s as f32).sum::<f32>() / 4.0).collect() };
            let a = down(fingerprint::pcm(&wav, &t, &work, &|| false)?);
            let b = down(fingerprint::pcm(&wem, &t, &work, &|| false)?);
            let r = 2000usize;
            let (win, search) = (5 * r, r as i64);
            let mut at = 0usize;
            while at + win <= a.len() {
                let x = &a[at..at + win];
                let xn = x.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
                let mut cs = Vec::new();
                for lag in -search..=search {
                    let s = at as i64 + (offset * r as f64) as i64 + lag;
                    if s < 0 || s as usize + win > b.len() {
                        cs.push(0.0);
                        continue;
                    }
                    let y = &b[s as usize..s as usize + win];
                    let yn = y.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
                    cs.push(x.iter().zip(y).map(|(p, q)| p * q).sum::<f32>() / (xn * yn));
                }
                let (bi, best) = cs.iter().enumerate().fold((0, 0.0f32), |m, (i, &c)| if c.abs() > m.1.abs() { (i, c) } else { m });
                let mean = cs.iter().sum::<f32>() / cs.len() as f32;
                let sd = (cs.iter().map(|c| (c - mean).powi(2)).sum::<f32>() / cs.len() as f32).sqrt().max(1e-9);
                println!("{:>6.1}s  lag {:+.3}s  corr {:+.3}  z {:>5.1}", at as f64 / r as f64, (bi as i64 - search) as f64 / r as f64, best, (best - mean).abs() / sd);
                at += win;
            }
        }
        Some("wwise-names") => {
            // usm wwise-names <game> [wem id ...] : names recovered from banks + DesignData
            let id = parse_game(pos.get(1).context("game")?)?;
            let inst = games::detect(id, None).context("game not found")?;
            let t0 = std::time::Instant::now();
            let names = usm_core::wwise_names::resolve(id, &inst.data_dir);
            let with_state = names.values().filter(|n| !n.states.is_empty()).count();
            println!("{} music files named ({} with a state) in {:.1}s", names.len(), with_state, t0.elapsed().as_secs_f64());
            for w in pos.iter().skip(2) {
                let k: u64 = w.parse()?;
                println!("{k}: {:?}", names.get(&k));
            }
        }
        Some("captions") => {
            // usm captions <stem|--all> [lang] : subtitles read from the HSR install
            use usm_core::captions;
            let stem = pos.get(1).context("stem or all")?;
            let inst = games::detect(games::GameId::Hsr, None).context("game not found")?;
            let table = captions::video_table(&inst.data_dir);
            let langs = captions::languages(&inst.data_dir);
            let (lang, path) = match pos.get(2) {
                Some(l) => langs.iter().find(|(x, _)| x == l).context("language not installed")?.clone(),
                None => langs.first().context("no TextMap installed")?.clone(),
            };
            let textmap = std::fs::read(path)?;
            println!("{} videos have captions; languages {:?}; using {lang}", table.len(), langs.iter().map(|l| &l.0).collect::<Vec<_>>());
            if stem == "all" {
                let paths: Vec<&str> = table.values().map(|p| p.as_str()).collect();
                let lines = captions::lines(&inst.data_dir, &paths);
                let mut missing: Vec<&&str> = paths.iter().filter(|p| !lines.contains_key(**p)).collect();
                missing.sort();
                let all: Vec<_> = lines.values().flatten().collect();
                let bad = all.iter().filter(|l| l.end <= l.start).count();
                let nohash = all.iter().filter(|l| l.hash == 0).count();
                println!("{} lines, {bad} with end <= start, {nohash} without text", all.len());
                println!("{} of {} caption paths decoded; not decoded: {:?}", paths.len() - missing.len(), paths.len(), &missing[..missing.len().min(8)]);
            } else {
                for c in captions::cues(&inst.data_dir, &table, &textmap, stem) {
                    println!("{:7.2}-{:7.2}  {}", c.start, c.end, c.text.lines().collect::<Vec<_>>().join(" / "));
                }
            }
        }
        Some("srt") => {
            // usm srt <stem|all> [lang] : subtitles read from the Genshin install
            let inst = games::detect(games::GameId::Genshin, None).context("game not found")?;
            let stems: Vec<String> = games::scan(&inst).into_iter().map(|f| f.stem).collect();
            let t0 = std::time::Instant::now();
            let all = usm_core::srt::load(&inst.data_dir, &stems);
            println!("{:.1}s; {} videos", t0.elapsed().as_secs_f32(), stems.len());
            for (l, v) in &all {
                println!("{l}: {} videos, {} lines", v.len(), v.values().map(Vec::len).sum::<usize>());
            }
            if let Some(cues) = all.get(pos.get(2).map_or("en", |s| s)).and_then(|v| v.get(&pos.get(1)?.to_lowercase())) {
                for c in cues {
                    println!("{:7.2}-{:7.2}  {}", c.start, c.end, c.text.lines().collect::<Vec<_>>().join(" / "));
                }
            }
        }
        Some("timelines") => {
            // usm timelines <stem|all> [lang] [voice] : subtitles read from the ZZZ install
            use usm_core::timeline;
            let inst = games::detect(games::GameId::Zzz, None).context("game not found")?;
            let stems: Vec<String> = games::scan(&inst).into_iter().map(|f| f.stem.to_lowercase()).collect();
            let t0 = std::time::Instant::now();
            let files = timeline::blocks(&inst.data_dir);
            let found = timeline::read_all(&files);
            let all = timeline::merge(files.iter().map(|f| f.as_path()).zip(&found));
            println!("{} blocks in {:.1}s; {} timelines", files.len(), t0.elapsed().as_secs_f32(), all.len());
            let mut unmatched: Vec<_> = all.keys().filter(|k| !stems.contains(k)).collect();
            unmatched.sort();
            println!("{} timelines without a video: {unmatched:?}", unmatched.len());
            let mut missing: Vec<_> = stems.iter().filter(|s| s.contains("_ep") && timeline::find(&all, s).is_none()).collect();
            missing.sort();
            println!("{} _EP videos without a timeline: {missing:?}", missing.len());
            let wanted: std::collections::HashSet<&str> = all.values().flat_map(|v| v.values()).flatten().map(|l| l.key.as_str()).collect();
            let t0 = std::time::Instant::now();
            let texts = timeline::texts(&timeline::table_files(&inst.data_dir), &wanted);
            println!("{} keys, texts in {:.1}s", wanted.len(), t0.elapsed().as_secs_f32());
            for (l, t) in &texts {
                println!("  {l}: {}", t.len());
            }
            println!("{} videos with subtitles", stems.iter().collect::<std::collections::HashSet<_>>().into_iter().filter(|s| timeline::find(&all, s).is_some()).count());
            for (l, t) in &texts {
                let mut gaps: Vec<_> = stems.iter().filter(|s| timeline::find(&all, s).is_some_and(|v| v.values().flatten().any(|l| !t.contains_key(&l.key)))).collect();
                gaps.sort();
                gaps.dedup();
                println!("{l}: videos with missing text {gaps:?}");
            }
            let mut marks: HashMap<String, usize> = HashMap::new();
            for t in texts.values().flat_map(|t| t.values()) {
                for (open, close) in [('<', '>'), ('{', '}'), ('[', ']')] {
                    if let Some((_, r)) = t.split_once(open) {
                        if let Some((m, _)) = r.split_once(close) {
                            *marks.entry(format!("{open}{m}{close}")).or_default() += 1;
                        }
                    }
                }
            }
            println!("{marks:?}");
            let empty = HashMap::new();
            let text = texts.get(pos.get(2).map_or("en", |s| s)).unwrap_or(&empty);
            for (voice, lines) in all.get(&pos.get(1).context("stem")?.to_lowercase()).into_iter().flatten() {
                println!("voice {voice}");
                for l in lines {
                    println!("{:7.2}-{:7.2}  {} {:?}", l.start, l.end, l.key, text.get(&l.key));
                }
            }
        }
        Some("timing") => {
            let p = PathBuf::from(pos.get(1).context("file")?);
            println!("{:?}", usm::video_timing(&p));
        }
        Some("cue-audio") => {
            // usm cue-audio <stem|all> [out.wav] [channel] : sound of a ZZZ video
            use usm_core::cue_audio;
            let inst = games::detect(games::GameId::Zzz, None).context("game not found")?;
            let files = games::scan(&inst);
            let stems: Vec<String> = files.iter().map(|f| f.stem.clone()).collect();
            let t0 = std::time::Instant::now();
            let map = cue_audio::build(&inst.data_dir, &stems);
            let voiced = map.values().filter(|c| !c.voice.is_empty()).count();
            println!("{} of {} videos have sound, {voiced} with voice; {:.1}s", map.len(), files.len(), t0.elapsed().as_secs_f32());
            let want = pos.get(1).context("stem or all")?;
            if let Some(c) = map.get(&want.to_lowercase()) {
                println!("{c:#?}");
                if let Some(out) = pos.get(2) {
                    let ch = pos.get(3).and_then(|c| c.parse().ok()).unwrap_or(c.channels()[0]);
                    let work = tempfile_dir("cue");
                    cue_audio::mix(&c.sources(ch), &tools(), &work, Path::new(out), &never)?;
                    let _ = std::fs::remove_dir_all(work);
                }
            }
        }
        Some("thumb") => {
            let p = PathBuf::from(pos.get(1).context("file")?);
            let out = PathBuf::from(pos.get(2).context("out")?);
            let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
            let ks = KeyStore::load(game, key_dirs);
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
