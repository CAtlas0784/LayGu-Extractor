//! Names for music tracks, recovered from the game's own files.
//!
//! Wwise stores no names, only 32-bit FNV-1 hashes of them. A hash cannot be
//! reversed, but HSR ships the names it uses inside its DesignData tables
//! (plain, unencrypted). So: walk the soundbank graph from each music file up
//! to the switch routes and events that play it, collect those hashes, then
//! hash every identifier-like string in DesignData and keep the ones that
//! match. Approach and bank layout follow MusicDiffExtractor (bank v135).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::games::GameId;
use crate::wwise::{read_entry, read_pck, EntryKind};

const T_SOUND: u8 = 2;
const T_ACTION: u8 = 3;
const T_EVENT: u8 = 4;
const T_SEGMENT: u8 = 10;
const T_TRACK: u8 = 11;
const T_MSWITCH: u8 = 12;
const T_MRANSEQ: u8 = 13;
const ACTION_PLAY: u16 = 0x04;
const BANK_VERSION: u32 = 135;
/// DesignData blobs smaller than this are configs, not tables.
const MIN_TABLE_BLOB: u64 = 64 * 1024;

/// Wwise ShortID: 32-bit FNV-1 over the lowercase name.
pub fn fnv1(name: &[u8]) -> u32 {
    let mut h: u32 = 2166136261;
    for &c in name {
        h = h.wrapping_mul(16777619) ^ c.to_ascii_lowercase() as u32;
    }
    h
}

/// What the game calls one music file.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackNames {
    /// State/switch values that select it, e.g. "State_Planarcadia_Combat_Gluttony_QTE_Intro".
    pub states: Vec<String>,
    /// Their groups, e.g. "StateGroup_Combat".
    pub groups: Vec<String>,
    /// Events that play it directly.
    pub events: Vec<String>,
}

impl TrackNames {
    /// Most specific state name: generic game-state values ("State_Combat") last.
    pub fn best(&self) -> Option<&str> {
        self.states.iter().max_by_key(|s| (!is_generic(s), s.len())).map(|s| s.as_str())
    }

    /// Lowercase region words ("planarcadia", "penocony", …) from the state names.
    pub fn regions(&self) -> HashSet<String> {
        self.states.iter().filter_map(|s| region_of(s)).collect()
    }
}

/// Values like State_Combat / State_Bgm_E2 say nothing about where a track plays.
fn is_generic(s: &str) -> bool {
    region_of(s).is_none()
}

fn region_of(state: &str) -> Option<String> {
    let rest = state.strip_prefix("State_").or_else(|| state.strip_prefix("state_"))?;
    let word: String = rest.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let w = word.to_ascii_lowercase();
    const GENERIC: &[&str] = &["combat", "adventure", "bgm", "nervous", "cutscene", "story", "menu", "none", "default", "mute", "silence"];
    (w.len() >= 3 && !GENERIC.contains(&w.as_str()) && rest.len() > word.len()).then_some(w)
}

#[derive(Clone)]
struct Leaf {
    groups: Vec<u32>,
    values: Vec<u32>,
}

#[derive(Default)]
struct Graph {
    parent: HashMap<u32, u32>,
    node_type: HashMap<u32, u8>,
    track_sources: HashMap<u32, Vec<u32>>,
    leaves: HashMap<u32, Vec<Leaf>>,
    /// action id -> (class, target)
    action: HashMap<u32, (u16, u32)>,
    event_actions: HashMap<u32, Vec<u32>>,
}

fn u32_at(b: &[u8], p: usize) -> Option<u32> {
    b.get(p..p + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
}

/// DirectParentID from a v135 NodeBaseParams block starting at `p`.
fn parent_from_node_base(b: &[u8], mut p: usize) -> Option<u32> {
    p += 1; // bIsOverrideParentFX
    let num_fx = *b.get(p)? as usize;
    p += 1;
    if num_fx > 0 {
        if num_fx > 8 {
            return None;
        }
        p += 1 + 7 * num_fx;
    }
    p += 1 + 4; // bOverrideAttachmentParams, OverrideBusId
    u32_at(b, p)
}

fn parse_track(b: &[u8]) -> Option<(Vec<u32>, Option<u32>)> {
    let mut p = 5; // id, uFlags
    let n_src = u32_at(b, p)? as usize;
    p += 4;
    if n_src > 4096 {
        return None;
    }
    let mut sources = Vec::new();
    for _ in 0..n_src {
        let plugin = u32_at(b, p)?;
        let sid = u32_at(b, p + 5)?;
        p += 14;
        if plugin & 0x0F == 2 {
            p += 4 + u32_at(b, p)? as usize; // source plug-in parameter block
        } else {
            sources.push(sid);
        }
    }
    let n_items = u32_at(b, p)? as usize;
    p += 4;
    if n_items > 65536 {
        return None;
    }
    p += 44 * n_items;
    if n_items > 0 {
        p += 4;
    }
    let n_auto = u32_at(b, p)? as usize;
    p += 4;
    if n_auto > 65536 {
        return None;
    }
    for _ in 0..n_auto {
        let pts = u32_at(b, p + 8)? as usize;
        p += 12 + 12 * pts;
    }
    Some((sources, parent_from_node_base(b, p)))
}

/// The decision tree sits at the end of a MusicSwitchCntr; find it by its shape.
fn parse_switch_tree(b: &[u8]) -> Option<Vec<(Leaf, u32)>> {
    let end = b.len();
    let mut k = 1usize;
    while 12 * k + 9 <= end {
        let start = end - 12 * k;
        if u32_at(b, start - 5) == Some((12 * k) as u32) && matches!(b[start - 1], 0 | 1) {
            for depth in 1..=32usize {
                let Some(dpos) = (start - 5).checked_sub(5 * depth + 4) else { break };
                if dpos < 4 {
                    break;
                }
                if u32_at(b, dpos) != Some(depth as u32) {
                    continue;
                }
                let groups: Vec<u32> = (0..depth).filter_map(|i| u32_at(b, dpos + 4 + 4 * i)).collect();
                let gtypes = &b[dpos + 4 + 4 * depth..dpos + 4 + 5 * depth];
                if gtypes.iter().any(|&t| t > 1) {
                    continue;
                }
                let mut out = Vec::new();
                if walk_tree(b, start, k, 0, 0, depth, &mut Vec::new(), &groups, &mut out) {
                    return Some(out);
                }
            }
        }
        k += 1;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn walk_tree(b: &[u8], start: usize, count: usize, index: usize, level: usize, depth: usize, path: &mut Vec<u32>, groups: &[u32], out: &mut Vec<(Leaf, u32)>) -> bool {
    if index >= count || out.len() > 200_000 {
        return false;
    }
    let p = start + 12 * index;
    let Some(key) = u32_at(b, p) else { return false };
    if level > 0 {
        path.push(key);
    }
    let ok = if level == depth {
        if let Some(node) = u32_at(b, p + 4).filter(|&n| n != 0) {
            out.push((Leaf { groups: groups.to_vec(), values: path.clone() }, node));
        }
        true
    } else {
        let ci = u16::from_le_bytes([b[p + 4], b[p + 5]]) as usize;
        let cc = u16::from_le_bytes([b[p + 6], b[p + 7]]) as usize;
        if cc == 0 || ci <= index || ci + cc > count {
            false
        } else {
            (0..cc).all(|i| walk_tree(b, start, count, ci + i, level + 1, depth, path, groups, out))
        }
    };
    if level > 0 {
        path.pop();
    }
    ok
}

fn parse_bank(data: &[u8], g: &mut Graph) {
    let mut p = 0usize;
    let mut version = None;
    while p + 8 <= data.len() {
        let tag = &data[p..p + 4];
        let size = u32_at(data, p + 4).unwrap_or(0) as usize;
        let body = p + 8;
        if tag == b"BKHD" {
            version = u32_at(data, body);
            if version != Some(BANK_VERSION) {
                return;
            }
        } else if tag == b"HIRC" && version.is_some() {
            parse_hirc(data.get(body..body + size).unwrap_or(&[]), g);
        }
        p = body + size;
    }
}

fn parse_hirc(h: &[u8], g: &mut Graph) {
    let Some(count) = u32_at(h, 0) else { return };
    let mut p = 4usize;
    for _ in 0..count {
        if p + 5 > h.len() {
            return;
        }
        let t = h[p];
        let size = u32_at(h, p + 1).unwrap_or(0) as usize;
        let Some(b) = h.get(p + 5..p + 5 + size) else { return };
        p += 5 + size;
        if size < 4 {
            continue;
        }
        let id = u32_at(b, 0).unwrap_or(0);
        match t {
            T_TRACK => {
                if let Some((sources, parent)) = parse_track(b) {
                    g.track_sources.insert(id, sources);
                    g.node_type.insert(id, t);
                    if let Some(pa) = parent.filter(|&x| x != 0) {
                        g.parent.insert(id, pa);
                    }
                }
            }
            T_SEGMENT | T_MRANSEQ | T_MSWITCH => {
                g.node_type.insert(id, t);
                if let Some(pa) = parent_from_node_base(b, 5).filter(|&x| x != 0) {
                    g.parent.insert(id, pa);
                }
                if t == T_MSWITCH {
                    for (leaf, node) in parse_switch_tree(b).unwrap_or_default() {
                        g.leaves.entry(node).or_default().push(leaf);
                    }
                }
            }
            T_SOUND => {
                g.node_type.insert(id, t);
            }
            T_ACTION => {
                if b.len() >= 10 {
                    let atype = u16::from_le_bytes([b[4], b[5]]);
                    g.action.insert(id, (atype >> 8, u32_at(b, 6).unwrap_or(0)));
                }
            }
            T_EVENT => {
                if let Some(&cnt) = b.get(4) {
                    if cnt & 0x80 == 0 {
                        g.event_actions.insert(id, (0..cnt as usize).filter_map(|i| u32_at(b, 5 + 4 * i)).collect());
                    }
                }
            }
            _ => {}
        }
    }
}

/// Keep only parent links that make sense once every bank is loaded.
fn finalize(g: &mut Graph) {
    let types = g.node_type.clone();
    g.parent.retain(|node, parent| match (types.get(node), types.get(parent)) {
        (Some(&T_TRACK), Some(&T_SEGMENT)) => true,
        (Some(&T_TRACK), _) => false,
        (_, Some(&T_MSWITCH)) | (_, Some(&T_MRANSEQ)) => true,
        _ => false,
    });
}

fn ancestors(g: &Graph, mut node: u32) -> Vec<u32> {
    let mut out = Vec::new();
    while node != 0 && !out.contains(&node) {
        out.push(node);
        node = g.parent.get(&node).copied().unwrap_or(0);
    }
    out
}

/// Find identifier strings in `blob` whose hash is wanted. Strings are length
/// prefixed and often stored back to back, so each identifier run is also
/// walked as a chain of `length + text` records.
fn harvest(blob: &[u8], wanted: &HashSet<u32>, found: &mut HashMap<u32, String>) {
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut consider = |raw: &[u8]| {
        if raw.len() >= 3 {
            let h = fnv1(raw);
            if wanted.contains(&h) && !found.contains_key(&h) {
                found.insert(h, String::from_utf8_lossy(raw).into_owned());
            }
        }
    };
    let mut i = 0usize;
    while i < blob.len() {
        if !ident(blob[i]) {
            i += 1;
            continue;
        }
        let s = i;
        while i < blob.len() && ident(blob[i]) {
            i += 1;
        }
        let e = i;
        if e - s < 3 {
            continue;
        }
        consider(&blob[s..e]);
        let mut walk = |mut len: usize, mut pos: usize| {
            while len > 0 && pos + len <= e {
                consider(&blob[pos..pos + len]);
                pos += len;
                if pos >= e {
                    break;
                }
                len = blob[pos] as usize;
                pos += 1;
            }
        };
        if s > 0 {
            walk(blob[s - 1] as usize, s); // length byte just before the run
        }
        walk(blob[s] as usize, s + 1); // length byte that is itself an identifier char
    }
}

fn bank_packages(data_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in ["StreamingAssets/Audio/AudioPackage/Windows", "Persistent/Audio/AudioPackage/Windows"] {
        let Ok(rd) = std::fs::read_dir(data_dir.join(d)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pck")) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// The DesignData tables that carry identifier strings.
pub fn design_blobs(data_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in ["StreamingAssets/DesignData/Windows", "Persistent/DesignData/Windows"] {
        let Ok(rd) = std::fs::read_dir(data_dir.join(d)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let big = e.metadata().map(|m| m.is_file() && m.len() >= MIN_TABLE_BLOB).unwrap_or(false);
            if big && name.ends_with(".bytes") && !name.starts_with("DesignV_") && !name.starts_with("M_") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Every input file of [`resolve`], for cache invalidation.
pub fn inputs(game: GameId, data_dir: &Path) -> Vec<PathBuf> {
    if game != GameId::Hsr {
        return Vec::new();
    }
    let mut v = bank_packages(data_dir);
    v.extend(design_blobs(data_dir));
    v
}

/// media (wem) id -> names. Empty for games whose data this does not cover.
pub fn resolve(game: GameId, data_dir: &Path) -> HashMap<u64, TrackNames> {
    if game != GameId::Hsr {
        return HashMap::new();
    }
    let mut g = Graph::default();
    for pck in bank_packages(data_dir) {
        let Ok(entries) = read_pck(&pck) else { continue };
        for e in entries.iter().filter(|e| e.kind == EntryKind::Bank) {
            if let Ok(data) = read_entry(&pck, e) {
                parse_bank(&data, &mut g);
            }
        }
    }
    finalize(&mut g);

    // events that play each music node
    let mut events_by_target: HashMap<u32, Vec<u32>> = HashMap::new();
    for (ev, actions) in &g.event_actions {
        for a in actions {
            if let Some(&(cls, target)) = g.action.get(a) {
                if cls == ACTION_PLAY {
                    events_by_target.entry(target).or_default().push(*ev);
                }
            }
        }
    }

    // hashes worth naming, per wem
    struct Raw {
        groups: Vec<u32>,
        values: Vec<u32>,
        events: Vec<u32>,
    }
    let mut raw: HashMap<u64, Raw> = HashMap::new();
    let mut wanted = HashSet::new();
    for (track, sources) in &g.track_sources {
        let mut r = Raw { groups: Vec::new(), values: Vec::new(), events: Vec::new() };
        for node in ancestors(&g, *track) {
            for leaf in g.leaves.get(&node).into_iter().flatten() {
                r.groups.extend(&leaf.groups);
                r.values.extend(leaf.values.iter().filter(|&&v| v != 0));
            }
            r.events.extend(events_by_target.get(&node).into_iter().flatten());
        }
        wanted.extend(r.groups.iter().chain(&r.values).chain(&r.events));
        for s in sources {
            let e = raw.entry(*s as u64).or_insert(Raw { groups: Vec::new(), values: Vec::new(), events: Vec::new() });
            e.groups.extend(&r.groups);
            e.values.extend(&r.values);
            e.events.extend(&r.events);
        }
    }

    let mut found = HashMap::new();
    for blob in design_blobs(data_dir) {
        if let Ok(b) = std::fs::read(&blob) {
            harvest(&b, &wanted, &mut found);
        }
    }

    let name = |ids: &[u32]| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for id in ids {
            if let Some(n) = found.get(id) {
                if !out.contains(n) {
                    out.push(n.clone());
                }
            }
        }
        out.sort();
        out
    };
    raw.into_iter()
        .map(|(wem, r)| (wem, TrackNames { states: name(&r.values), groups: name(&r.groups), events: name(&r.events) }))
        .filter(|(_, n)| !(n.states.is_empty() && n.groups.is_empty() && n.events.is_empty()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1_matches_wwise() {
        // Wwise ShortIDs are case-insensitive FNV-1 32.
        assert_eq!(fnv1(b"Play"), fnv1(b"play"));
        assert_eq!(fnv1(b"a"), 0x050c5d7e);
    }

    #[test]
    fn harvest_finds_length_prefixed_names() {
        let names = ["State_Planarcadia_Combat_Gluttony_QTE_Intro", "State_Combat"];
        let mut blob = vec![0u8, 0x80];
        for n in names {
            blob.push(n.len() as u8);
            blob.extend_from_slice(n.as_bytes());
        }
        let wanted: HashSet<u32> = names.iter().map(|n| fnv1(n.as_bytes())).collect();
        let mut found = HashMap::new();
        harvest(&blob, &wanted, &mut found);
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn best_name_and_region() {
        let n = TrackNames { states: vec!["State_Combat".into(), "State_Planarcadia_Combat_Gluttony_QTE_Intro".into()], ..Default::default() };
        assert_eq!(n.best(), Some("State_Planarcadia_Combat_Gluttony_QTE_Intro"));
        assert_eq!(n.regions(), HashSet::from(["planarcadia".to_string()]));
    }
}
