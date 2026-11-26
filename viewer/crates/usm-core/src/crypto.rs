//! CRI Sofdec2 legacy mask cipher, VideoAES (AES-128-CTR) and the HSR
//! VideoAES PBKDF2 key derivation. Ported 1:1 from `core/usm_converter.py`.

use aes::cipher::{KeyIvInit, StreamCipher};

type Aes128Ctr = ctr::Ctr128BE<aes::Aes128>;

/// Expand a 64-bit USM key into the 0x40-byte video mask and 0x20-byte audio mask.
pub fn generate_keys(key_num: u64) -> ([u8; 0x40], [u8; 0x20]) {
    let c = key_num.to_le_bytes();
    let mut k = [0u8; 0x20];
    k[0x00] = c[0];
    k[0x01] = c[1];
    k[0x02] = c[2];
    k[0x03] = c[3].wrapping_sub(0x34);
    k[0x04] = c[4].wrapping_add(0xF9);
    k[0x05] = c[5] ^ 0x13;
    k[0x06] = c[6].wrapping_add(0x61);
    k[0x07] = k[0x00] ^ 0xFF;
    k[0x08] = k[0x01].wrapping_add(k[0x02]);
    k[0x09] = k[0x01].wrapping_sub(k[0x07]);
    k[0x0A] = k[0x02] ^ 0xFF;
    k[0x0B] = k[0x01] ^ 0xFF;
    k[0x0C] = k[0x0B].wrapping_add(k[0x09]);
    k[0x0D] = k[0x08].wrapping_sub(k[0x03]);
    k[0x0E] = k[0x0D] ^ 0xFF;
    k[0x0F] = k[0x0A].wrapping_sub(k[0x0B]);
    k[0x10] = k[0x08].wrapping_sub(k[0x0F]);
    k[0x11] = k[0x10] ^ k[0x07];
    k[0x12] = k[0x0F] ^ 0xFF;
    k[0x13] = k[0x03] ^ 0x10;
    k[0x14] = k[0x04].wrapping_sub(0x32);
    k[0x15] = k[0x05].wrapping_add(0xED);
    k[0x16] = k[0x06] ^ 0xF3;
    k[0x17] = k[0x13].wrapping_sub(k[0x0F]);
    k[0x18] = k[0x15].wrapping_add(k[0x07]);
    k[0x19] = 0x21u8.wrapping_sub(k[0x13]);
    k[0x1A] = k[0x14] ^ k[0x17];
    k[0x1B] = k[0x16].wrapping_add(k[0x16]);
    k[0x1C] = k[0x17].wrapping_add(0x44);
    k[0x1D] = k[0x03].wrapping_add(k[0x04]);
    k[0x1E] = k[0x05].wrapping_sub(k[0x16]);
    k[0x1F] = k[0x1D] ^ k[0x13];

    let audio_t = b"URUC";
    let mut video = [0u8; 0x40];
    let mut audio = [0u8; 0x20];
    for i in 0..0x20 {
        video[i] = k[i];
        video[0x20 + i] = k[i] ^ 0xFF;
        audio[i] = if i % 2 != 0 { audio_t[(i >> 1) % 4] } else { k[i] ^ 0xFF };
    }
    (video, audio)
}

/// Legacy rolling-XOR video decrypt (reference algorithm, in place).
/// Packets shorter than 0x240 bytes are left untouched; bytes 0..0x40 stay clear.
pub fn decrypt_video_mask(data: &mut [u8], video_key: &[u8; 0x40]) {
    let enc = match data.len().checked_sub(0x40) {
        Some(n) if n >= 0x200 => n,
        _ => return,
    };
    let mut rolling = *video_key;
    for i in 0x100..enc {
        let lane = 0x20 + i % 0x20;
        data[0x40 + i] ^= rolling[lane];
        rolling[lane] = data[0x40 + i] ^ video_key[lane];
    }
    for i in 0..0x100 {
        rolling[i % 0x20] ^= data[0x140 + i];
        data[0x40 + i] ^= rolling[i % 0x20];
    }
}

/// ADX-only audio mask (never apply to HCA).
pub fn decrypt_audio_mask(data: &mut [u8], audio_key: &[u8; 0x20]) {
    if data.len() > 0x140 {
        for i in 0x140..data.len() {
            data[i] ^= audio_key[i % 0x20];
        }
    }
}

/// VideoAES packet decrypt: AES-128-CTR from payload offset 0x40 with the
/// initial counter block `nonce(8) || chunk_counter_be(4) || 0(4)`; the whole
/// 128-bit block increments big-endian.
pub fn decrypt_video_aes(data: &mut [u8], key: &[u8; 16], nonce: &[u8; 8], chunk_counter: u32) {
    if data.len() <= 0x40 {
        return;
    }
    let mut iv = [0u8; 16];
    iv[..8].copy_from_slice(nonce);
    iv[8..12].copy_from_slice(&chunk_counter.to_be_bytes());
    let mut cipher = Aes128Ctr::new(key.into(), &iv.into());
    cipher.apply_keystream(&mut data[0x40..]);
}

/// HSR VideoAES key derivation from a runtime-captured (first, second) pair.
pub fn derive_video_aes_key(first: u64, second: u64, stem: &str) -> [u8; 16] {
    let password = format!(
        "VideoAES_Seed_7svc05j3vc|{:02}|{:016}|{:020}",
        first / 10u64.pow(16),
        first % 10u64.pow(16),
        second
    );
    let salt = format!("VideoAES_Salt_yzt89k1huq|{stem}");
    let mut out = [0u8; 16];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password.as_bytes(), salt.as_bytes(), 10_000, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_key_has_uruc_odd_bytes() {
        let (_, a) = generate_keys(58804058007084814);
        assert_eq!(a[1], b'U');
        assert_eq!(a[3], b'R');
        assert_eq!(a[5], b'U');
        assert_eq!(a[7], b'C');
    }

    #[test]
    fn short_packets_untouched() {
        let (v, _) = generate_keys(1);
        let mut d = vec![7u8; 0x23F];
        decrypt_video_mask(&mut d, &v);
        assert!(d.iter().all(|&b| b == 7));
    }

    #[test]
    fn aes_ctr_roundtrip_and_clear_header() {
        let key = [1u8; 16];
        let nonce = [2u8; 8];
        let orig: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
        let mut d = orig.clone();
        decrypt_video_aes(&mut d, &key, &nonce, 5);
        assert_eq!(&d[..0x40], &orig[..0x40]);
        assert_ne!(&d[0x40..], &orig[0x40..]);
        decrypt_video_aes(&mut d, &key, &nonce, 5);
        assert_eq!(d, orig);
    }
}
