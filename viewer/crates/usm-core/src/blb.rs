//! Genshin's `.blk` containers (BLB3): encrypted, compressed bundles of Unity
//! objects. Only plain data objects (`MiHoYoBinData`) are read.
//!
//! Decryption and object layout adapted from AnimeStudio (MIT), see
//! `docs/licenses/AnimeStudio-MIT.txt`.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{bail, ensure, Context, Result};
use md5::{Digest, Md5};

static TABLES: &[u8; 2128] = include_bytes!("../data/blb3.bin");
const MAX: usize = 256 << 20;
/// Unity class of `MiHoYoBinData`.
const BIN_DATA: i32 = 1208;
/// Unity class of the object that names the others.
const INDEX_OBJECT: i32 = 1210;

fn tab(start: usize, i: usize) -> u8 {
    TABLES[start + i]
}
const RC4: usize = 0;
const SBOX: usize = 256;
const SHIFT_ROW: usize = 1280;
const KEY: usize = 1328;
const MUL: usize = 1336;
const AES_SBOX: usize = 1344;
const AES_SHIFT: usize = 1600;
const EXP: usize = 1616;
const LOG: usize = 1872;

/// The name an asset has inside the blocks: part of the MD5 of its path,
/// padded with zeros to a multiple of 256 bytes.
pub fn asset_name(path: &str) -> String {
    let mut raw = path.as_bytes().to_vec();
    raw.resize(((raw.len() >> 8) + 1) << 8, 0);
    let d = Md5::digest(&raw);
    format!("{:08x}", u32::from_le_bytes([d[1], d[2], d[3], d[4]]))
}

fn expand(key: &[u8; 16]) -> [u8; 176] {
    let s = |x: u8| tab(AES_SBOX, x as usize);
    let mut k = [0u8; 176];
    for (i, b) in k.iter_mut().take(16).enumerate() {
        *b = key[tab(AES_SHIFT, i) as usize];
    }
    for (r, power) in [1u8, 2, 4, 8, 16, 32, 64, 128, 27, 54].into_iter().enumerate() {
        let o = 31 + r * 16;
        let (a, b) = (s(k[o - 20]), s(k[o - 16]));
        let mut c = s(k[o - 24]) ^ k[o - 24] ^ power ^ k[o - 31];
        let d = s(k[o - 28]);
        k[o - 15] = c;
        let mut t = a ^ k[o - 20] ^ k[o - 27];
        k[o - 11] = t;
        let mut a = b ^ k[o - 16] ^ k[o - 23];
        k[o - 7] = a;
        let mut b = d ^ k[o - 28] ^ k[o - 19];
        k[o - 3] = b;
        c ^= k[o - 30];
        k[o - 14] = c;
        t ^= k[o - 26];
        k[o - 10] = t;
        a ^= k[o - 22];
        k[o - 6] = a;
        b ^= k[o - 18];
        k[o - 2] = b;
        c ^= k[o - 29];
        k[o - 13] = c;
        t ^= k[o - 25];
        k[o - 9] = t;
        a ^= k[o - 21];
        k[o - 5] = a;
        b ^= k[o - 17];
        k[o - 1] = b;
        k[o - 12] = c ^ k[o - 28];
        k[o - 8] = t ^ k[o - 24];
        k[o - 4] = a ^ k[o - 20];
        k[o] = b ^ k[o - 16];
    }
    k
}

/// One step of AES as the game does it (its own key schedule and S-box).
fn aes(state: &mut [u8; 16], key: &[u8; 16]) {
    let keys = expand(key);
    let round_key = |st: &mut [u8; 16], n: usize| {
        for i in 0..4 {
            for j in 0..4 {
                st[i * 4 + j] ^= keys[i + j * 4 + n * 16];
            }
        }
    };
    let xtime = |x: u8| (x << 1) ^ if x & 0x80 != 0 { 0x1b } else { 0 };
    const SHIFT: [usize; 16] = [0, 5, 10, 15, 4, 9, 14, 3, 8, 13, 2, 7, 12, 1, 6, 11];
    round_key(state, 0);
    for r in 1..=10 {
        let subbed = state.map(|x| x ^ tab(AES_SBOX, x as usize));
        *state = SHIFT.map(|i| subbed[i]);
        if r < 10 {
            for q in state.chunks_exact_mut(4) {
                let [a, b, c, d] = [q[0], q[1], q[2], q[3]];
                q[0] = xtime(a) ^ xtime(b) ^ b ^ c ^ d;
                q[1] = xtime(b) ^ xtime(c) ^ c ^ d ^ a;
                q[2] = xtime(c) ^ xtime(d) ^ d ^ a ^ b;
                q[3] = xtime(d) ^ xtime(a) ^ a ^ b ^ c;
            }
        }
        round_key(state, r);
    }
}

/// Undo the scrambling of a chunk's first 128 bytes.
fn decrypt(key: &[u8; 16], data: &mut [u8]) {
    let len = data.len().min(128);
    for i in 0..len.min(16) {
        data[i] ^= key[i];
    }
    if len < 16 {
        return;
    }
    let mut head: [u8; 16] = data[..16].try_into().unwrap();
    aes(&mut head, key);
    stream(&mut data[16..len], &head);
    descramble(&mut head, &TABLES[SHIFT_ROW..SHIFT_ROW + 48], &TABLES[KEY..KEY + 8], &TABLES[MUL..MUL + 8], &TABLES[SBOX..SBOX + 1024]);
    data[..16].copy_from_slice(&head);
}

/// The games' RC4 variant: the first half of `head` is the key, the second
/// says how each byte is combined.
pub(crate) fn stream(data: &mut [u8], head: &[u8; 16]) {
    let mut s: [u8; 256] = TABLES[RC4..RC4 + 256].try_into().unwrap();
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(head[i % 8]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    for b in data {
        i = i.wrapping_add(1);
        j = j.wrapping_add(s[i as usize]);
        s.swap(i as usize, j as usize);
        let k = s[s[i as usize].wrapping_add(s[j as usize]) as usize];
        *b = match head[(i % 8) as usize + 8] % 3 {
            0 => *b ^ k,
            1 => b.wrapping_sub(k),
            _ => b.wrapping_add(k),
        };
    }
}

pub(crate) fn descramble(head: &mut [u8; 16], shift: &[u8], key: &[u8], mul: &[u8], sbox: &[u8]) {
    for r in 0..3 {
        let prev = *head;
        for j in 0..16 {
            let (a, b) = (mul[j % 8], prev[shift[(2 - r) * 16 + j] as usize % 16]);
            let product = match (a, b) {
                (0, _) | (_, 0) => 0,
                _ => tab(EXP, (tab(LOG, a as usize) as usize + tab(LOG, b as usize) as usize) % 255),
            };
            head[j] = key[j % 8] ^ sbox[(j % 4) * 256 + product as usize];
        }
    }
}

fn u32_at(b: &[u8], p: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(b.get(p..p + 4).context("truncated")?.try_into()?) as usize)
}

fn i64_at(b: &[u8], p: usize) -> Result<i64> {
    Ok(i64::from_le_bytes(b.get(p..p + 8).context("truncated")?.try_into()?))
}

struct Container {
    file: File,
    key: [u8; 16],
    compression: u8,
    block_size: usize,
    last_block_size: usize,
    /// Start of every chunk in the file, plus the end of the last one.
    offsets: Vec<u64>,
    /// `(offset, size)` of the files inside, in unpacked bytes.
    entries: Vec<(usize, usize)>,
}

impl Container {
    fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut head = [0u8; 28];
        file.read_exact(&mut head)?;
        ensure!(&head[..4] == b"Blb\x03", "not a BLB3 file");
        let header_size = u32_at(&head, 4)?;
        ensure!((56..=16 << 20).contains(&header_size) && 28 + header_size as u64 <= size, "bad header size");
        let key: [u8; 16] = head[12..28].try_into()?;
        let mut d = vec![0u8; header_size];
        file.read_exact(&mut d)?;
        decrypt(&key, &mut d);
        let last_block_size = u32_at(&d, 4)?;
        let (compression, exponent) = (d[20], d[21]);
        let (blocks, nodes) = (u32_at(&d, 24)?, u32_at(&d, 28)?);
        ensure!(exponent <= 25 && blocks <= 1_000_000 && nodes <= 1_000_000, "bad directory");
        let at = |p: usize| -> Result<usize> { Ok(usize::try_from(p as i64 + i64_at(&d, p)?)?) };
        let (block_at, node_at) = (at(32)?, at(40)?);
        let base = 28 + header_size as u64;
        let mut offsets = vec![base];
        for i in 0..blocks {
            offsets.push(base + u32_at(&d, block_at + i * 4)? as u64);
        }
        ensure!(offsets.windows(2).all(|w| w[0] < w[1]) && *offsets.last().unwrap() <= size, "bad chunk table");
        let mut entries = Vec::new();
        for i in 0..nodes {
            entries.push((u32_at(&d, node_at + i * 16)?, u32_at(&d, node_at + i * 16 + 4)?));
        }
        Ok(Container { file, key, compression, block_size: 1 << exponent, last_block_size, offsets, entries })
    }

    fn block(&mut self, i: usize) -> Result<Vec<u8>> {
        let count = self.offsets.len() - 1;
        ensure!(i < count, "chunk out of range");
        let want = if i + 1 == count { self.last_block_size } else { self.block_size };
        let mut raw = vec![0u8; (self.offsets[i + 1] - self.offsets[i]) as usize];
        self.file.seek(SeekFrom::Start(self.offsets[i]))?;
        self.file.read_exact(&mut raw)?;
        decrypt(&self.key, &mut raw);
        let out = match self.compression {
            _ if i > 0 && raw.len() == want => raw,
            0 => raw,
            2 | 3 => lz4_flex::block::decompress(&raw, want).context("LZ4")?,
            9 => {
                let mut out = vec![0u8; want];
                let n = oozextract::Extractor::new().read_from_slice(&raw, &mut out).map_err(|e| anyhow::anyhow!("Oodle: {e:?}"))?;
                out.truncate(n);
                out
            }
            c => bail!("unknown compression {c}"),
        };
        ensure!(out.len() == want, "chunk size mismatch");
        Ok(out)
    }

    /// Unpacked bytes `start..start + size`, or as much of them as `limit` allows.
    fn read(&mut self, start: usize, size: usize, limit: usize) -> Result<Vec<u8>> {
        let end = start + size.min(limit);
        ensure!(end - start <= MAX, "entry too large");
        let mut out = Vec::with_capacity(end - start);
        for i in start / self.block_size..end.div_ceil(self.block_size) {
            let b = self.block(i)?;
            let at = i * self.block_size;
            out.extend_from_slice(b.get(start.saturating_sub(at)..b.len().min(end - at)).context("chunk too short")?);
        }
        Ok(out)
    }
}

pub(crate) struct Type {
    pub class: i32,
    /// Which script a MonoBehaviour runs: a hash of the script's class name.
    pub script: [u8; 16],
}

pub(crate) struct Object {
    pub id: i64,
    pub class: i32,
    pub script: [u8; 16],
    pub offset: usize,
    pub size: usize,
}

/// Reader over a Unity serialized file (little-endian after the header).
pub(crate) struct Cursor<'a> {
    b: &'a [u8],
    p: usize,
}

impl Cursor<'_> {
    fn skip(&mut self, n: usize) {
        self.p += n;
    }
    fn u32(&mut self) -> Result<usize> {
        self.p += 4;
        u32_at(self.b, self.p - 4)
    }
    fn align(&mut self) {
        self.p = self.p.next_multiple_of(4);
    }
}

/// Classes stored in the file, and the cursor right after them.
pub(crate) fn classes(b: &[u8]) -> Result<(Vec<Type>, Cursor<'_>)> {
    let version = u32::from_be_bytes(b.get(8..12).context("truncated")?.try_into()?);
    ensure!((version == 17 || version == 21) && b.get(16) == Some(&0), "unsupported Unity file");
    let name_end = memchr::memchr(0, b.get(20..).context("truncated")?).context("no Unity version")?;
    let mut c = Cursor { b, p: 20 + name_end + 1 + 4 };
    let trees = *b.get(c.p).context("truncated")? != 0;
    c.skip(1);
    let count = c.u32()?;
    ensure!(count <= 100_000, "bad type count");
    let mut types = Vec::new();
    for _ in 0..count {
        let mut class = c.u32()? as u32;
        if b[17] != 0 {
            class = (class.swap_bytes() ^ 0x2374_6FBE).wrapping_sub(3);
        }
        c.skip(3);
        let mut script = [0; 16];
        if class == 114 {
            script = b.get(c.p..c.p + 16).context("truncated")?.try_into()?;
            c.skip(16);
        }
        c.skip(16);
        if trees {
            let (nodes, strings) = (c.u32()?, c.u32()?);
            ensure!(nodes <= 1_000_000 && strings <= 16 << 20, "bad type tree");
            c.skip(nodes * 24 + strings);
        }
        types.push(Type { class: class as i32, script });
    }
    Ok((types, c))
}

pub(crate) fn objects(b: &[u8]) -> Result<Vec<Object>> {
    let (types, mut c) = classes(b)?;
    let data_at = u32::from_be_bytes(b[12..16].try_into()?) as usize;
    let count = c.u32()?;
    ensure!(count <= 1_000_000, "bad object count");
    let mut out = Vec::new();
    for _ in 0..count {
        c.align();
        let id = i64_at(b, c.p)?;
        c.skip(8);
        let (offset, size, ty) = (c.u32()? + data_at, c.u32()?, c.u32()?);
        ensure!(offset + size <= b.len(), "object out of range");
        let ty = types.get(ty).context("bad type index")?;
        out.push(Object { id, class: ty.class, script: ty.script, offset, size });
    }
    Ok(out)
}

/// Data objects of one serialized file by name.
fn bin_data(b: &[u8], each: &mut impl FnMut(&str, &[u8])) -> Result<()> {
    let objs = objects(b)?;
    let mut names: HashMap<i64, String> = HashMap::new();
    for o in objs.iter().filter(|o| o.class == INDEX_OBJECT) {
        let mut c = Cursor { b: &b[..o.offset + o.size], p: o.offset };
        let len = c.u32()?;
        c.skip(len);
        c.align();
        for _ in 0..c.u32()? {
            let len = c.u32()?;
            let name = c.b.get(c.p..c.p + len).context("bad name")?;
            c.skip(len);
            c.align();
            let file = c.u32()?;
            let id = i64_at(c.b, c.p)?;
            c.skip(16);
            if file == 0 {
                names.insert(id, String::from_utf8_lossy(name).into_owned());
            }
        }
    }
    for o in objs.iter().filter(|o| o.class == BIN_DATA) {
        let Some(name) = names.get(&o.id) else { continue };
        let len = u32_at(b, o.offset)?;
        if let Some(payload) = b.get(o.offset + 4..o.offset + 4 + len).filter(|_| len + 4 <= o.size) {
            each(name, payload);
        }
    }
    Ok(())
}

/// Call `each(name, payload)` for every data object in a block file.
pub fn read(path: &Path, mut each: impl FnMut(&str, &[u8])) -> Result<()> {
    let mut c = Container::open(path)?;
    for (start, size) in c.entries.clone() {
        let Ok(b) = c.read(start, size, MAX) else { continue };
        // other members are resource files without objects
        let _ = bin_data(&b, &mut each);
    }
    Ok(())
}

/// Whether a block file holds data objects, from its first bytes only.
pub fn has_bin_data(path: &Path) -> bool {
    let check = || -> Result<bool> {
        let mut c = Container::open(path)?;
        let Some(&(start, size)) = c.entries.first() else { return Ok(false) };
        let b = c.read(start, size, 64 << 10)?;
        Ok(classes(&b)?.0.iter().any(|t| t.class == BIN_DATA))
    };
    check().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_md5_of_the_padded_path() {
        assert_eq!(asset_name("SRT/EN/Cs_FD_EQ402452601_HJ_EN.MiHoYoBinData"), "8d50c284");
    }

    #[test]
    fn rejects_other_files() {
        let p = std::env::temp_dir().join(format!("laygu-blb-{}.blk", std::process::id()));
        std::fs::write(&p, b"Blb\x03 far too short").unwrap();
        assert!(read(&p, |_, _| ()).is_err() && !has_bin_data(&p));
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn reads_named_objects() {
        // one BinData (id 7) named by an IndexObject (id 8)
        let mut data = vec![];
        data.extend(3u32.to_le_bytes());
        data.extend(b"abc\0");
        let index_at = data.len();
        data.extend(0u32.to_le_bytes());
        data.extend(1u32.to_le_bytes());
        data.extend(8u32.to_le_bytes());
        data.extend(b"0011aabb");
        data.extend(0u32.to_le_bytes());
        data.extend(7i64.to_le_bytes());
        data.extend([0u8; 8]);
        let mut meta = vec![];
        meta.extend(b"2017\0");
        meta.extend(0u32.to_le_bytes());
        meta.push(0);
        meta.extend(2u32.to_le_bytes());
        for class in [BIN_DATA, INDEX_OBJECT] {
            meta.extend(class.to_le_bytes());
            meta.extend([0u8; 19]);
        }
        meta.extend(2u32.to_le_bytes());
        for (id, at, size, ty) in [(7i64, 0usize, index_at, 0u32), (8, index_at, data.len() - index_at, 1)] {
            meta.resize((20 + meta.len()).next_multiple_of(4) - 20, 0);
            meta.extend(id.to_le_bytes());
            meta.extend((at as u32).to_le_bytes());
            meta.extend((size as u32).to_le_bytes());
            meta.extend(ty.to_le_bytes());
        }
        let data_at = 20 + meta.len();
        let mut b = vec![];
        b.extend((meta.len() as u32).to_be_bytes());
        b.extend(((data_at + data.len()) as u32).to_be_bytes());
        b.extend(17u32.to_be_bytes());
        b.extend((data_at as u32).to_be_bytes());
        b.extend([0u8; 4]);
        b.extend(meta);
        b.extend(data);
        let mut got = vec![];
        bin_data(&b, &mut |n, d| got.push((n.to_string(), d.to_vec()))).unwrap();
        assert_eq!(got, [("0011aabb".to_string(), b"abc".to_vec())]);
    }
}
