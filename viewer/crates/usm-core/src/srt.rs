//! Genshin cutscene subtitles: SubRip files in every language, stored in the
//! game's blocks under `SRT/<LANG>/<video>_<LANG>`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use crate::blb;
use crate::captions::{clean, Cue};

/// language code (lowercase) -> video stem (lowercase) -> lines
pub type Ready = BTreeMap<String, HashMap<String, Vec<Cue>>>;

const LANGS: [&str; 15] = ["TH", "EN", "JP", "KR", "CHS", "CHT", "DE", "ES", "FR", "ID", "IT", "PT", "RU", "TR", "VI"];
const ROOTS: [&str; 2] = ["StreamingAssets/AssetBundles/blocks", "Persistent/AssetBundles/blocks"];

fn blocks(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "blk")).collect();
    v.sort();
    v
}

/// The block files expected to hold the subtitles. Hot updates come last.
pub fn sources(data_dir: &Path) -> Vec<PathBuf> {
    ROOTS.iter().flat_map(|r| blocks(&data_dir.join(r).join("01"))).collect()
}

/// Everything else, for versions that keep the subtitles in another folder.
fn other_sources(data_dir: &Path) -> Vec<PathBuf> {
    ROOTS
        .iter()
        .flat_map(|r| std::fs::read_dir(data_dir.join(r)).into_iter().flatten().flatten())
        .filter(|e| e.file_name() != "01")
        .flat_map(|e| blocks(&e.path()))
        .filter(|p| blb::has_bin_data(p))
        .collect()
}

/// Names a video's subtitles may have, best first.
fn names(stem: &str) -> Vec<String> {
    let plain = stem.strip_suffix("_Boy").or_else(|| stem.strip_suffix("_Girl")).unwrap_or(stem);
    let mut v = vec![stem.to_string(), plain.to_string(), format!("{plain}_Boy"), format!("{plain}_Girl")];
    // `Cs_200211_X` keeps its subtitles as `Cs_DQAQ200211_X`
    if let Some(rest) = stem.strip_prefix("Cs_").filter(|r| r.starts_with(|c: char| c.is_ascii_digit())) {
        v.push(format!("Cs_DQAQ{rest}"));
    }
    v.dedup();
    v
}

fn seconds(s: &str) -> Option<f32> {
    let s = s.trim().replace(',', ".");
    let mut it = s.rsplit(':');
    let (sec, min, hour) = (it.next()?, it.next()?, it.next().unwrap_or("0"));
    Some(sec.trim().parse::<f32>().ok()? + min.trim().parse::<f32>().ok()? * 60.0 + hour.trim().parse::<f32>().ok()? * 3600.0)
}

pub fn parse(text: &str, female: bool, player: &str) -> Vec<Cue> {
    let text = text.replace('\r', "");
    let lines: Vec<&str> = text.lines().collect();
    let stamps: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].contains("-->")).collect();
    let mut out = Vec::new();
    for (n, &i) in stamps.iter().enumerate() {
        let Some((a, b)) = lines[i].split_once("-->") else { continue };
        // the next entry starts with its number, one line above its times
        let mut end = stamps.get(n + 1).copied().unwrap_or(lines.len());
        if n + 1 < stamps.len() && end > i + 1 && lines[end - 1].trim().parse::<u32>().is_ok() {
            end -= 1;
        }
        let body = clean(&lines[i + 1..end].join("\n"), female, player);
        if let (Some(start), Some(end)) = (seconds(a), seconds(b)) {
            if end > start && !body.is_empty() {
                out.push(Cue { start, end, text: body });
            }
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// Subtitles of the given videos in every language.
pub fn load(data_dir: &Path, stems: &[String]) -> Ready {
    // hashed name -> who wants it, with its rank among the video's names
    let mut wanted: HashMap<String, Vec<(usize, &str, &str)>> = HashMap::new();
    for stem in stems {
        for (rank, name) in names(stem).into_iter().enumerate() {
            for lang in LANGS {
                wanted.entry(blb::asset_name(&format!("SRT/{lang}/{name}_{lang}.MiHoYoBinData"))).or_default().push((rank, lang, stem));
            }
        }
    }
    let mut found: HashMap<(&str, &str), (usize, Vec<Cue>)> = HashMap::new();
    let mut scan = |files: Vec<PathBuf>| {
        for f in files {
            let _ = blb::read(&f, |name, data| {
                let Some(uses) = wanted.get(name) else { return };
                // `asset_name` is only 32 bits of a hash
                let Some(text) = std::str::from_utf8(data).ok().filter(|t| t.contains("-->")) else { return };
                for &(rank, lang, stem) in uses {
                    if found.get(&(lang, stem)).is_none_or(|(r, _)| rank <= *r) {
                        let cues = parse(text, stem.ends_with("_Girl"), "Traveler");
                        found.insert((lang, stem), (rank, cues));
                    }
                }
            });
        }
        found.keys().map(|(_, s)| *s).collect::<std::collections::HashSet<_>>().len()
    };
    if scan(sources(data_dir)) * 2 < stems.len() {
        scan(other_sources(data_dir));
    }
    let mut out = Ready::new();
    for ((lang, stem), (_, cues)) in found {
        if !cues.is_empty() {
            out.entry(lang.to_ascii_lowercase()).or_default().insert(stem.to_ascii_lowercase(), cues);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_subrip() {
        let c = parse("1\r\n00:00:01,500 --> 00:00:02,000\r\n<i>A</i>{NON_BREAK_SPACE}{NICKNAME}\r\nB\r\n\r\n2\r\n00:01:00,000 --> 00:01:01,000\r\n2024\r\n", false, "Traveler");
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].start, c[0].text.as_str()), (1.5, "A Traveler\nB"));
        assert_eq!((c[1].start, c[1].text.as_str()), (60.0, "2024"));
    }

    #[test]
    fn name_candidates() {
        assert_eq!(names("Cs_A_Girl")[..2], ["Cs_A_Girl", "Cs_A"]);
        assert!(names("Cs_200211_X").contains(&"Cs_DQAQ200211_X".to_string()));
    }
}
