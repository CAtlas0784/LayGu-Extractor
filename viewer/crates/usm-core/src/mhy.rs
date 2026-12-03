//! Zenless Zone Zero's `.blk` files: `mhy1` bundles laid end to end, each with
//! Unity serialized files inside.
//!
//! Adapted from AnimeStudio (MIT), see `docs/licenses/AnimeStudio-MIT.txt`.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use aes::cipher::{BlockEncrypt, KeyInit};
use anyhow::{ensure, Context, Result};

use crate::blb::{descramble, stream};

static TABLES: &[u8; 1088] = include_bytes!("../data/mhy.bin");

fn unscramble(head: &mut [u8]) -> Result<()> {
    let mut h: [u8; 16] = head.try_into()?;
    descramble(&mut h, &TABLES[..48], &TABLES[48..56], &TABLES[56..64], &TABLES[64..]);
    head.copy_from_slice(&h);
    Ok(())
}

/// Undo the scrambling of a chunk; `entry` is 28 for the directory, 8 for data.
fn decrypt(d: &mut [u8], entry: usize) -> Result<()> {
    let len = d.len().min(128);
    ensure!(len >= 20, "chunk too short");
    unscramble(&mut d[4..20])?;
    ensure!(&d[4..12] == b"mhynewec", "unknown encryption");
    if len <= 35 {
        return Ok(());
    }
    unscramble(&mut d[20..36])?;
    let key: [u8; 16] = d[..16].try_into()?;
    let mut block = aes::Block::clone_from_slice(&d[20..36]);
    aes::Aes128::new(&key.into()).encrypt_block(&mut block);
    d[20..36].copy_from_slice(&block);
    for i in 0..4 {
        d[i] ^= block[i];
    }
    let start = (20 + entry.next_multiple_of(16)).min(len);
    let head: [u8; 16] = block.into();
    stream(&mut d[start..len], &head);
    Ok(())
}

struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        ensure!(self.0.len() >= n, "truncated directory");
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn int(&mut self) -> Result<usize> {
        let b = self.take(6)?;
        Ok(u32::from_le_bytes([b[2], b[4], b[0], b[5]]) as usize)
    }
    fn uint(&mut self) -> Result<usize> {
        let b = self.take(7)?;
        Ok(u32::from_le_bytes([b[1], b[6], b[3], b[2]]) as usize)
    }
}

fn unpack(oodle: bool, src: &[u8], size: usize) -> Result<Vec<u8>> {
    ensure!(size <= 64 << 20, "chunk too large");
    let out = if oodle {
        let mut out = vec![0u8; size];
        let n = oozextract::Extractor::new().read_from_slice(src, &mut out).map_err(|e| anyhow::anyhow!("Oodle: {e:?}"))?;
        out.truncate(n);
        out
    } else {
        lz4_flex::block::decompress(src, size).context("LZ4")?
    };
    ensure!(out.len() == size, "chunk size mismatch");
    Ok(out)
}

/// Directory of one bundle.
pub struct Bundle {
    at: u64,
    oodle: bool,
    /// `(offset, size)` of the serialized files, in unpacked bytes.
    pub files: Vec<(usize, usize)>,
    /// `(packed, unpacked)` size of every chunk.
    chunks: Vec<(usize, usize)>,
}

fn directory(f: &mut BufReader<File>, at: u64) -> Result<Bundle> {
    let mut head = [0u8; 8];
    f.read_exact(&mut head)?;
    ensure!(&head[..4] == b"mhy1", "not a mhy1 bundle");
    let size = u32::from_le_bytes(head[4..8].try_into()?) as usize;
    ensure!((56..=32 << 20).contains(&size), "bad directory size");
    let mut d = vec![0u8; size];
    f.read_exact(&mut d)?;
    decrypt(&mut d, 28)?;
    let mut r = Fields(&d[48..]);
    let unpacked = r.uint()?;
    let oodle = r.0.first() == Some(&0x8C);
    let dir = unpack(oodle, r.0, unpacked)?;
    let mut r = Fields(&dir);
    let mut files = Vec::new();
    for _ in 0..r.int()? {
        r.take(0x105)?;
        let serialized = r.take(1)?[0] != 0;
        let file = (r.int()?, r.uint()?);
        if serialized {
            files.push(file);
        }
    }
    let mut chunks = Vec::new();
    for _ in 0..r.int()? {
        chunks.push((r.int()?, r.uint()?));
    }
    Ok(Bundle { at: at + 8 + size as u64, oodle, files, chunks })
}

/// The bundles in a block file.
pub struct Blk {
    file: BufReader<File>,
    pub bundles: Vec<Bundle>,
}

impl Blk {
    pub fn open(path: &Path) -> Result<Self> {
        let f = File::open(path)?;
        let size = f.metadata()?.len();
        let mut file = BufReader::with_capacity(4096, f);
        let mut bundles = Vec::new();
        let mut at = 0;
        while at + 64 < size {
            file.seek(SeekFrom::Start(at))?;
            // bundles are padded with zeros
            let pad = file.by_ref().bytes().map_while(|b| b.ok()).take_while(|b| *b == 0).count() as u64;
            at += pad;
            if at + 64 >= size {
                break;
            }
            file.seek(SeekFrom::Start(at))?;
            let Ok(b) = directory(&mut file, at) else { break };
            at = b.at + b.chunks.iter().map(|c| c.0 as u64).sum::<u64>();
            bundles.push(b);
        }
        Ok(Blk { file, bundles })
    }

    /// Unpacked size of a bundle.
    pub fn size(&self, bundle: usize) -> usize {
        self.bundles[bundle].chunks.iter().map(|c| c.1).sum()
    }

    /// The first `limit` bytes of a bundle, unpacked (at least one chunk).
    pub fn read(&mut self, bundle: usize, limit: usize) -> Result<Vec<u8>> {
        let b = &self.bundles[bundle];
        self.file.seek(SeekFrom::Start(b.at))?;
        let mut out = Vec::new();
        for &(packed, unpacked) in &b.chunks {
            ensure!((28..=64 << 20).contains(&packed), "bad chunk size");
            let mut raw = vec![0u8; packed];
            self.file.read_exact(&mut raw)?;
            decrypt(&mut raw, 8)?;
            out.extend(unpack(b.oodle, &raw[28..], unpacked)?);
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }
}
