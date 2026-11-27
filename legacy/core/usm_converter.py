"""
USM Cutscene Decryption & Conversion Engine
Supports:
- Honkai: Star Rail cutscenes (VP9 & H.264 + multi-track CRI ADX / HCA audio)
- Unencrypted USM game guides, animations, loops, and cutscenes
- Automatic key lookup from assets/usm_keys.json (194+ keys)
- Multi-track language tagging (Chinese, English, Japanese, Korean)
- Lossless video stream copying and clean 48kHz audio decoding via vgmstream & ffmpeg
"""

import os
import sys
import json
import struct
import subprocess
import tempfile
import time
from hashlib import pbkdf2_hmac
from typing import Optional, Dict, List, Tuple
from pathlib import Path
from Crypto.Cipher import AES
from Crypto.Util.strxor import strxor
from .utils import ProgressLogger, format_size, InterruptedJobError
from .hsr_key_resolver import HsrKeyResolver

LANGUAGE_MAP = {
    0: ("chi", "Chinese (Simplified)"),
    1: ("eng", "English"),
    2: ("jpn", "Japanese"),
    3: ("kor", "Korean")
}


def generate_keys(key_num: int) -> Tuple[bytes, bytes]:
    """
    Generate 64-byte video mask and 32-byte audio mask from 64-bit USM integer key.
    Based on standard CRI Sofdec2 cipher specification.
    """
    cipher_key = key_num.to_bytes(8, "little")

    key = bytearray(0x20)
    key[0x00] = cipher_key[0]
    key[0x01] = cipher_key[1]
    key[0x02] = cipher_key[2]
    key[0x03] = (cipher_key[3] - 0x34) & 0xFF
    key[0x04] = (cipher_key[4] + 0xF9) & 0xFF
    key[0x05] = cipher_key[5] ^ 0x13
    key[0x06] = (cipher_key[6] + 0x61) & 0xFF
    key[0x07] = key[0x00] ^ 0xFF
    key[0x08] = (key[0x01] + key[0x02]) & 0xFF
    key[0x09] = (key[0x01] - key[0x07]) & 0xFF
    key[0x0A] = key[0x02] ^ 0xFF
    key[0x0B] = key[0x01] ^ 0xFF
    key[0x0C] = (key[0x0B] + key[0x09]) & 0xFF
    key[0x0D] = (key[0x08] - key[0x03]) & 0xFF
    key[0x0E] = key[0x0D] ^ 0xFF
    key[0x0F] = (key[0x0A] - key[0x0B]) & 0xFF
    key[0x10] = (key[0x08] - key[0x0F]) & 0xFF
    key[0x11] = key[0x10] ^ key[0x07]
    key[0x12] = key[0x0F] ^ 0xFF
    key[0x13] = key[0x03] ^ 0x10
    key[0x14] = (key[0x04] - 0x32) & 0xFF
    key[0x15] = (key[0x05] + 0xED) & 0xFF
    key[0x16] = key[0x06] ^ 0xF3
    key[0x17] = (key[0x13] - key[0x0F]) & 0xFF
    key[0x18] = (key[0x15] + key[0x07]) & 0xFF
    key[0x19] = (0x21 - key[0x13]) & 0xFF
    key[0x1A] = key[0x14] ^ key[0x17]
    key[0x1B] = (key[0x16] + key[0x16]) & 0xFF
    key[0x1C] = (key[0x17] + 0x44) & 0xFF
    key[0x1D] = (key[0x03] + key[0x04]) & 0xFF
    key[0x1E] = (key[0x05] - key[0x16]) & 0xFF
    key[0x1F] = key[0x1D] ^ key[0x13]

    audio_t = bytes("URUC", "UTF-8")
    video_key = bytearray(0x40)
    audio_key = bytearray(0x20)

    for i in range(0x20):
        video_key[i] = key[i]
        video_key[0x20 + i] = key[i] ^ 0xFF
        audio_key[i] = audio_t[(i >> 1) % 4] if i % 2 != 0 else key[i] ^ 0xFF

    return bytes(video_key), bytes(audio_key)


def decrypt_video_packet(packet: bytes, video_key: bytes) -> bytes:
    """Decrypt a video stream packet."""
    if len(video_key) < 0x40 or len(packet) < 0x240:
        return packet
    data = bytearray(packet)
    tail = packet[0x140:]
    # The rolling XOR reduces to a prefix XOR in each of 32 byte lanes,
    # with the second half of the key applied to alternating blocks.
    prefix = int.from_bytes(tail, "little")
    mask = (1 << (8 * len(tail))) - 1
    shift = 0x20 * 8
    while shift < 8 * len(tail):
        prefix ^= (prefix << shift) & mask
        shift *= 2
    alternating_key = (video_key[0x20:0x40] + bytes(0x20)) * ((len(tail) + 63) // 64)
    data[0x140:] = strxor(prefix.to_bytes(len(tail), "little"), alternating_key[:len(tail)])

    rolling = video_key[:0x20]
    for offset in range(0x40, 0x140, 0x20):
        rolling = strxor(rolling, data[offset + 0x100:offset + 0x120])
        data[offset:offset + 0x20] = strxor(data[offset:offset + 0x20], rolling)

    return bytes(data)


VIDEOAES_NONCE_MARKER = b"<NULL>\x00VIDEO_HDRINFO\x00"


def read_videoaes_nonce(usm_path: str) -> Optional[bytes]:
    """Read the 8-byte VideoAES nonce from the first @SFV packet.

    Modern HSR USMs always carry the VIDEO_HDRINFO block; a non-zero nonce
    marks the video stream as AES-encrypted, while an all-zero nonce marks
    legacy/unencrypted files (verified across a full local install scan).
    Returns None when the marker is missing or the file is unreadable.
    """
    try:
        with open(usm_path, "rb") as handle:
            while True:
                hdr = handle.read(8)
                if len(hdr) < 8:
                    return None
                magic = hdr[:4]
                size = struct.unpack(">I", hdr[4:8])[0]
                chunk = handle.read(size)
                if magic == b"@SFV":
                    payload = chunk[chunk[1]:]
                    at = payload.find(VIDEOAES_NONCE_MARKER)
                    return payload[at - 8:at] if at >= 8 else None
    except OSError:
        return None


def decrypt_video_packet_aes(packet: bytes, aes_key: bytes, nonce: bytes, chunk_counter: int) -> bytes:
    """Decrypt a VideoAES Sofdec2 packet using its per-chunk AES counter."""
    if len(aes_key) != 16:
        raise ValueError("VideoAES key must be 16 bytes")
    if len(nonce) != 8:
        raise ValueError("VideoAES nonce must be 8 bytes")

    encrypted_start = 0x40
    initial_counter = nonce + chunk_counter.to_bytes(4, "big") + bytes(4)
    cipher = AES.new(aes_key, AES.MODE_CTR, nonce=b"", initial_value=initial_counter)
    return packet[:encrypted_start] + cipher.decrypt(packet[encrypted_start:])


def decrypt_audio_packet(packet: bytes, audio_key: bytes) -> bytes:
    """
    Decrypt an audio stream packet.
    CRITICAL: Preserves the 0x140 header bytes intact (ADX/HCA header),
    and decrypts audio payload nibbles cleanly.
    """
    data = bytearray(packet)
    if len(data) > 0x140:
        for i in range(0x140, len(data)):
            data[i] ^= audio_key[i % 0x20]
    return bytes(data)


def compute_hsr_key(video_name: str, version_key: int) -> int:
    """
    Compute Honkai: Star Rail USM decryption key using the official hash algorithm.
    (Compatible with PyCriUsm and CRI Sofdec2 keygen specifications).
    """
    video_name_bytes = video_name.encode("utf-8")
    name_hash = 0
    for b in video_name_bytes:
        name_hash = (name_hash * 11 + b) & 0xFFFFFFFFFFFFFFFF
    return ((version_key + name_hash) & 0xFFFFFFFFFFFFFFFF) % 72043514036987937


class UsmConverter:
    def __init__(
        self,
        ffmpeg_path: str,
        vgmstream_path: str,
        keys_file: Optional[str] = None,
        logger: Optional[ProgressLogger] = None,
        debug: bool = False,
        aes_keys_file: Optional[str] = None,
    ):
        self.ffmpeg_path = ffmpeg_path
        self.vgmstream_path = vgmstream_path
        self.logger = logger or ProgressLogger()
        self.debug = debug
        # Centralized key resolution: provenance + AES/audio/legacy sources.
        self.key_resolver = HsrKeyResolver()
        self.keys: Dict[str, int] = {}
        self.alternate_keys: Dict[str, int] = {}
        self._load_keys(keys_file)
        self.aes_keys_file = aes_keys_file
        self.aes_keys: Dict[str, bytes] = {}
        self.hca_keys: Dict[str, int] = {}
        self.aes_pairs_by_variant_group: Dict[str, Tuple[int, int]] = {}
        self._load_aes_keys(self.aes_keys_file)

    def _load_aes_keys(self, aes_keys_file: Optional[str] = None, log_loaded: bool = True):
        """Load runtime VideoAES keys captured from the installed game."""
        base_dir = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
        capture_path = aes_keys_file or os.path.join(base_dir, "output", "videos", "runtime_video_keys.jsonl")
        if not os.path.isfile(capture_path):
            return
        try:
            with open(capture_path, "r", encoding="utf-8") as capture:
                for line in capture:
                    try:
                        row = json.loads(line)
                        if row.get("type") not in {"video_aes_key", "video_aes_audio_key"} or not row.get("path"):
                            continue
                        stem = Path(row["path"]).stem
                        if row.get("key_hex"):
                            key = bytes.fromhex(row["key_hex"])
                            if len(key) == 16:
                                self.aes_keys[stem] = key
                                if "first" in row and "second" in row:
                                    first, second = int(row["first"]), int(row["second"])
                                    if self._derive_video_aes_key(first, second, stem) == key:
                                        group = stem[:-2] if stem.endswith(("_f", "_m")) else stem
                                        self.aes_pairs_by_variant_group[group.lower()] = (first, second)
                        if row.get("audio_key_hex"):
                            audio_key = int(row["audio_key_hex"], 16)
                            if 0 <= audio_key <= 0xFFFFFFFFFFFFFFFF:
                                self.hca_keys[stem] = audio_key
                    except (ValueError, TypeError, json.JSONDecodeError):
                        continue
        except OSError as error:
            self.logger.log(f"[WARN] Failed to load captured VideoAES keys from {capture_path}: {error}")
        if self.aes_keys and log_loaded:
            self.logger.log(f"[*] USM Converter loaded {len(self.aes_keys)} captured VideoAES keys.")
        if self.hca_keys and log_loaded:
            self.logger.log(f"[*] USM Converter loaded {len(self.hca_keys)} runtime HCA audio keys.")

    def get_hca_key_for_file(self, usm_path: str) -> Optional[int]:
        """HCA audio key: runtime capture → external catalog per-file audio →
        the file's legacy key (via the centralized resolver)."""
        resolved = self.key_resolver.audio_key_for(usm_path)
        if resolved is not None:
            return resolved
        stem = Path(usm_path).stem
        for name, key in self.hca_keys.items():
            if name.lower() == stem.lower():
                return key
        return None

    def get_aes_key_for_file(self, usm_path: str) -> Optional[bytes]:
        """Best available VideoAES key: resolver order is runtime capture →
        validated external catalog → user import (all game/file verified)."""
        resolution = self.key_resolver.resolve(usm_path)
        for candidate in resolution.candidates:
            if candidate.kind == "aes" and candidate.validated is not False:
                return candidate.value
        stem = Path(usm_path).stem
        for name, key in self.aes_keys.items():
            if name.lower() == stem.lower():
                return key
        if stem.endswith(("_f", "_m")):
            pair = self.aes_pairs_by_variant_group.get(stem[:-2].lower())
            if pair is not None:
                return self._derive_video_aes_key(pair[0], pair[1], stem)
        return None

    def aes_key_source(self, usm_path: str) -> str:
        """Human-readable provenance of the best AES key — never the value."""
        resolution = self.key_resolver.resolve(usm_path)
        for candidate in resolution.candidates:
            if candidate.kind == "aes":
                detail = f" ({candidate.source_detail})" if candidate.source_detail else ""
                verified = "validated" if candidate.validated else "unvalidated"
                return f"{candidate.source}{detail} [{verified}]"
        return "none"

    def refresh_aes_keys(self):
        """Reload keys so a running capture session can feed a live converter."""
        self.key_resolver.reload()
        previous_count = len(self.aes_keys)
        self.aes_keys.clear()
        self.hca_keys.clear()
        self.aes_pairs_by_variant_group.clear()
        self._load_aes_keys(self.aes_keys_file, log_loaded=False)
        if len(self.aes_keys) > previous_count:
            self.logger.log(f"[*] USM Converter found {len(self.aes_keys)} captured VideoAES keys.")

    @staticmethod
    def _derive_video_aes_key(first: int, second: int, video_stem: str) -> bytes:
        """Reproduce the game's verified VideoAES PBKDF2-SHA1 key derivation."""
        password = (
            f"VideoAES_Seed_7svc05j3vc|{first // 10**16:02d}|"
            f"{first % 10**16:016d}|{second:020d}"
        ).encode("utf-8")
        salt = f"VideoAES_Salt_yzt89k1huq|{video_stem}".encode("utf-8")
        return pbkdf2_hmac("sha1", password, salt, 10_000, 16)

    def _load_keys(self, keys_file: Optional[str] = None):
        """Load known decryption keys from assets/usm_keys.json or custom file."""
        candidates = []
        if keys_file and os.path.exists(keys_file):
            candidates.append(keys_file)
        
        base_dir = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
        assets_keys = os.path.join(base_dir, "assets", "usm_keys.json")
        if os.path.exists(assets_keys):
            candidates.append(assets_keys)
        
        t0 = time.perf_counter()
        for cand in candidates:
            try:
                with open(cand, "r", encoding="utf-8") as f:
                    data = json.load(f)
                    if isinstance(data, dict):
                        for k, v in data.items():
                            if isinstance(v, (int, str)):
                                try:
                                    self.keys[k] = int(v)
                                except ValueError:
                                    pass
            except Exception as e:
                self.logger.log(f"[WARN] Failed to load keys from {cand}: {e}")

        # keys_latest.json carries a newer per-version dataset (StarRail.KeyMap);
        # some of its keys fix files whose bundled key only partially decrypts.
        # Kept separate so key selection can verify candidates per file.
        latest_path = os.path.join(base_dir, "assets", "keys_latest.json")
        if os.path.exists(latest_path):
            try:
                with open(latest_path, "r", encoding="utf-8") as f:
                    data = json.load(f)
                for entry in data.get("StarRail", {}).get("KeyMap", {}).values():
                    for k, v in entry.items():
                        try:
                            self.alternate_keys[k] = int(v)
                        except (ValueError, TypeError):
                            pass
                if self.alternate_keys:
                    self.logger.log(f"[*] USM Converter loaded {len(self.alternate_keys)} alternate keys from keys_latest.json.")
            except Exception as e:
                self.logger.log(f"[WARN] Failed to load alternate keys from {latest_path}: {e}")

        elapsed = time.perf_counter() - t0
        if self.keys:
            self.logger.log(f"[*] USM Converter loaded {len(self.keys)} cutscene decryption keys.")
        if self.debug:
            self.logger.log(f"[DEBUG] Key loading took {elapsed:.3f}s")

    def register_key(self, video_stem: str, key: int):
        """Register or override a decryption key at runtime."""
        self.keys[video_stem] = int(key)

    def get_key_for_file(self, usm_path: str) -> Optional[int]:
        """Find decryption key for given USM file based on filename."""
        stem = Path(usm_path).stem
        # 1. Exact match
        if stem in self.keys:
            return self.keys[stem]

        # 2. Case-insensitive exact match
        stem_lower = stem.lower()
        for k, v in self.keys.items():
            if k.lower() == stem_lower:
                return v

        # 3. Strip _f / _m gender suffix
        if stem.endswith("_f") or stem.endswith("_m"):
            base_stem = stem[:-2]
            if base_stem in self.keys:
                return self.keys[base_stem]
            for k, v in self.keys.items():
                if k.lower() == base_stem.lower():
                    return v

        # 4. If filename doesn't have suffix, check if _f or _m exists in keys
        for suffix in ("_f", "_m"):
            cand = f"{stem}{suffix}"
            if cand in self.keys:
                return self.keys[cand]
            for k, v in self.keys.items():
                if k.lower() == cand.lower():
                    return v

        return None

    @staticmethod
    def _match_key_dict(table: Dict[str, int], stem: str) -> Optional[int]:
        """Apply the same matching cascade to one key table."""
        if stem in table:
            return table[stem]
        stem_lower = stem.lower()
        for k, v in table.items():
            if k.lower() == stem_lower:
                return v
        if stem.endswith("_f") or stem.endswith("_m"):
            base_stem = stem[:-2]
            if base_stem in table:
                return table[base_stem]
            for k, v in table.items():
                if k.lower() == base_stem.lower():
                    return v
        for suffix in ("_f", "_m"):
            cand = f"{stem}{suffix}"
            if cand in table:
                return table[cand]
            for k, v in table.items():
                if k.lower() == cand.lower():
                    return v
        return None

    def get_key_candidates_for_file(self, usm_path: str) -> List[int]:
        """Ordered legacy key candidates: alternate dataset first, then bundled.

        Some bundled keys only decrypt the start of the stream (the video turns
        gray mid-packet), while keys_latest.json carries the corrected key, and
        some stems only exist in the bundled set. Both are offered; the strict
        video probe decides which one actually decodes.
        """
        stem = Path(usm_path).stem
        candidates = []
        for table in (self.alternate_keys, self.keys):
            key = self._match_key_dict(table, stem)
            if key is not None and key not in candidates:
                candidates.append(key)
        return candidates

    H264_ERROR_PATTERNS = (
        "error while decoding MB",
        "top block unavailable",
        "non-existing SPS",
        "Invalid NAL unit",
        "decode_slice_header error",
        "reference picture missing during reorder",
        "Reference ",
        "concealing",
        "SEI type",
    )

    def probe_video_key(self, usm_path: str, key: int, max_packets: int = 4) -> bool:
        """Strictly decode the first demuxed video packets with one key candidate.

        A wrong key can still decrypt the very start of a packet, so the cheap
        start-code oracle passes; decoding a few packets with -err_detect
        explode catches the divergence that old FFmpeg builds otherwise report
        while still exiting 0.
        """
        video_key, _ = generate_keys(key)
        payloads = []
        try:
            with open(usm_path, "rb") as handle:
                while len(payloads) < max_packets:
                    hdr = handle.read(8)
                    if len(hdr) < 8:
                        break
                    magic = hdr[:4]
                    size = struct.unpack(">I", hdr[4:8])[0]
                    chunk = handle.read(size)
                    if magic == b"@SFV" and (chunk[7] & 3) == 0:
                        payloads.append(decrypt_video_packet(chunk[chunk[1]:], video_key))
        except OSError as error:
            self.logger.log(f"[WARN] Key probe could not read {usm_path}: {error}")
            return False
        if not payloads or any(payload.startswith(b"DKIF") for payload in payloads):
            return True  # non-H.264 streams have no rolling-XOR probe; keep candidate order

        probe_path = os.path.join(self._probe_temp_dir(usm_path), "probe.264")
        os.makedirs(os.path.dirname(probe_path), exist_ok=True)
        try:
            with open(probe_path, "wb") as writer:
                for payload in payloads:
                    writer.write(payload)
            result = subprocess.run(
                [self.ffmpeg_path, "-nostdin", "-v", "error", "-err_detect", "explode",
                 "-xerror", "-i", probe_path, "-map", "0:v:0", "-frames:v", "4", "-f", "null", "-"],
                capture_output=True, text=True, timeout=30,
            )
            stderr = result.stderr or ""
            failed_by_exit = result.returncode != 0
            failed_by_pattern = any(p in stderr for p in self.H264_ERROR_PATTERNS)
            if failed_by_exit or failed_by_pattern:
                if self.debug:
                    reason = stderr.strip().splitlines()[:2]
                    self.logger.log(f"[DEBUG] Key {key} rejected by probe (exit={result.returncode}): {reason}")
                return False
            return True
        except (OSError, subprocess.TimeoutExpired) as error:
            self.logger.log(f"[WARN] Key probe failed for key {key}: {error}")
            return False
        finally:
            try:
                os.remove(probe_path)
                os.rmdir(os.path.dirname(probe_path))
            except OSError:
                pass

    def _probe_temp_dir(self, usm_path: str) -> str:
        digest = f"{abs(hash(usm_path)) & 0xffffffff:08x}"
        return os.path.join(tempfile.gettempdir(), f"usm-keyprobe-{digest}")


    def legacy_key_source(self, usm_path: str, key: int) -> str:
        """Provenance label for a selected legacy key — never the key value."""
        stem = Path(usm_path).stem.lower()
        for version, value in self.key_resolver.legacy_latest.get(stem, []):
            if value == key:
                return f"keys_latest@{version}"
        if self.key_resolver.legacy_bundled.get(stem) == key:
            return "bundled"
        return "local key store"

    def _select_verified_key(self, usm_path: str) -> Optional[int]:
        """Pick the legacy key candidate that actually decodes the video.

        With a single candidate there is nothing to compare, so the bundled
        match is returned directly; with several, each is strictly probed and
        the first clean one wins.
        """
        candidates = self.get_key_candidates_for_file(usm_path)
        if not candidates:
            return None
        if len(candidates) == 1:
            return candidates[0]
        stem = Path(usm_path).stem
        # An AES-encrypted file never uses the legacy candidates; skip the
        # probe (and its warnings) when a VideoAES key will be used instead.
        if self.get_aes_key_for_file(usm_path) is not None:
            return candidates[0]
        for key in candidates:
            if self.probe_video_key(usm_path, key):
                self.logger.log(f"[*] Selected a verified legacy key for {stem}.usm "
                                f"(source: {self.legacy_key_source(usm_path, key)})")
                return key
        self.logger.log(f"[WARN] No legacy key decoded {stem}.usm cleanly in the probe; using candidate {candidates[0]}.")
        return candidates[0]

    def convert_usm(
        self,
        usm_path: str,
        output_dir: str,
        key: Optional[int] = None,
        preferred_audio: str = "multi",
        target_stem: Optional[str] = None
    ) -> Optional[str]:
        """
        Demux, decrypt, and convert a USM file into an MP4 with clear audio.
        Returns path to final MP4 on success, or None on failure.
        """
        self.logger.check_cancelled()
        if not os.path.exists(usm_path):
            self.logger.log(f"[ERROR] USM file not found: {usm_path}")
            return None

        stem = target_stem or Path(usm_path).stem
        os.makedirs(output_dir, exist_ok=True)
        final_mp4 = os.path.join(output_dir, f"{stem}.mp4")

        # Determine key
        if key is None:
            key = self._select_verified_key(usm_path)

        # A live game capture can add keys while this converter stays open.
        self.refresh_aes_keys()
        aes_key = self.get_aes_key_for_file(usm_path)
        hca_key = self.get_hca_key_for_file(usm_path)
        has_key = key is not None and key != 0
        video_key, audio_key = generate_keys(key) if has_key else (b"", b"")
        if aes_key is not None:
            self.logger.log(f"[*] Decrypting {stem}.usm with a verified VideoAES-128 key "
                            f"(source: {self.aes_key_source(usm_path)})")
        elif read_videoaes_nonce(usm_path) not in (None, b"\x00" * 8):
            raise ValueError(
                f"{stem}.usm uses VideoAES (AES-128) video encryption; no verified key is "
                "available for this file (import one or capture it from the game with "
                "tools/capture_video_key.py)"
            )
        elif has_key:
            self.logger.log(f"[*] Decrypting {stem}.usm with a legacy key "
                            f"(source: {self.legacy_key_source(usm_path, key)})")
        else:
            self.logger.log(f"[*] Processing {stem}.usm (unencrypted / standard)...")

        temp_dir = os.path.join(output_dir, f"_temp_{stem}")
        os.makedirs(temp_dir, exist_ok=True)

        # Write companion .hcakey for VGMStream to natively decrypt CRI HCA audio
        if hca_key is not None or has_key:
            try:
                with open(os.path.join(temp_dir, ".hcakey"), "wb") as f_hk:
                    f_hk.write(struct.pack(">Q", hca_key if hca_key is not None else key))
            except Exception as e:
                if self.debug:
                    self.logger.log(f"[DEBUG] Could not write .hcakey: {e}")

        video_path = None
        video_codec = None
        video_decrypted_cleanly = True
        audio_streams: Dict[int, str] = {}
        audio_formats: Dict[int, str] = {}
        wav_streams: Dict[int, str] = {}

        try:
            aes_nonce = None
            if aes_key is not None:
                with open(usm_path, "rb") as usm_file:
                    usm_data = usm_file.read()
                nonce_marker = b"<NULL>\x00VIDEO_HDRINFO\x00"
                marker_at = usm_data.find(nonce_marker)
                if marker_at < 8:
                    raise ValueError("VideoAES nonce was not found before VIDEO_HDRINFO in the USM")
                aes_nonce = usm_data[marker_at - 8:marker_at]

            # Demux loop
            truncated = False
            with open(usm_path, "rb") as f_in:
                video_writer = None
                audio_writers: Dict[int, any] = {}

                while True:
                    self.logger.check_cancelled()
                    hdr = f_in.read(8)
                    if len(hdr) < 8:
                        break
                    magic = hdr[:4]
                    size = struct.unpack(">I", hdr[4:8])[0]
                    chunk = f_in.read(size)
                    if len(chunk) < size:
                        truncated = True
                        break

                    if magic == b"@SFV":
                        payload_offset = chunk[1]
                        padding = struct.unpack(">H", chunk[2:4])[0]
                        payload_type = chunk[7] & 3
                        payload = chunk[payload_offset : size - padding]

                        if payload_type == 0:  # Video Stream Packet
                            is_first_video_packet = (video_writer is None)
                            if video_writer is None:
                                if payload.startswith(b"DKIF") or b"VP90" in payload[:32]:
                                    video_codec = "ivf"
                                    video_path = os.path.join(temp_dir, f"{stem}.ivf")
                                else:
                                    video_codec = "264"
                                    video_path = os.path.join(temp_dir, f"{stem}.264")
                                video_writer = open(video_path, "wb")

                            if aes_key is not None or has_key:
                                if aes_key is not None:
                                    chunk_counter = int.from_bytes(chunk[8:12], "big")
                                    payload = decrypt_video_packet_aes(payload, aes_key, aes_nonce, chunk_counter)
                                else:
                                    payload = decrypt_video_packet(payload, video_key)
                                if is_first_video_packet and video_codec == "264" and len(payload) > 160:
                                    if not (b"\x00\x00\x01" in payload[64:256] or b"\x00\x00\x00\x01" in payload[64:256]):
                                        video_decrypted_cleanly = False
                            else:
                                if is_first_video_packet and video_codec == "264" and len(payload) > 160:
                                    if not (b"\x00\x00\x01" in payload[64:256] or b"\x00\x00\x00\x01" in payload[64:256]):
                                        video_decrypted_cleanly = False

                            video_writer.write(payload)

                    elif magic == b"@SFA":
                        payload_offset = chunk[1]
                        padding = struct.unpack(">H", chunk[2:4])[0]
                        chan = chunk[4]
                        payload_type = chunk[7] & 3
                        payload = chunk[payload_offset : size - padding]

                        if payload_type == 0:  # Audio Stream Packet
                            if chan not in audio_writers:
                                # Detect if stream is CRI HCA or CRI ADX
                                if payload.startswith(b"HCA") or payload.startswith(b"\xc8\xc3\xc1") or payload.startswith(b"\xff\xff"):
                                    fmt = "hca"
                                elif payload.startswith(b"\x80\x00"):
                                    fmt = "adx"
                                else:
                                    fmt = "adx"
                                audio_formats[chan] = fmt
                                a_file = os.path.join(temp_dir, f"{stem}_track{chan}.{fmt}")
                                audio_streams[chan] = a_file
                                audio_writers[chan] = open(a_file, "wb")

                            fmt = audio_formats.get(chan, "adx")
                            # CRITICAL: Only ADX requires custom XOR decryption!
                            # HCA stream packets must NEVER be XOR-mangled; VGMStream decodes HCA natively with .hcakey
                            if fmt == "adx" and has_key:
                                payload = decrypt_audio_packet(payload, audio_key)

                            audio_writers[chan].write(payload)

                if video_writer:
                    video_writer.close()
                for w in audio_writers.values():
                    w.close()

            if truncated:
                raise ValueError(
                    f"{stem}.usm is truncated or corrupt — the container ended in the "
                    "middle of a packet. Refusing to build a partial MP4; the original "
                    "file is untouched.")

            if not video_path or not os.path.exists(video_path) or os.path.getsize(video_path) == 0:
                self.logger.log(f"[WARN] No video stream found in {stem}.usm")
                return None

            # Convert audio streams to WAV using vgmstream (with FFmpeg fallback for ADX)
            if audio_streams and os.path.exists(self.vgmstream_path):
                for chan, a_file in audio_streams.items():
                    self.logger.check_cancelled()
                    wav_path = os.path.join(temp_dir, f"{stem}_track{chan}.wav")
                    fmt = audio_formats.get(chan, "adx")

                    cmd = [self.vgmstream_path, "-o", wav_path, a_file]
                    proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                    self.logger.register_process(proc)
                    proc.wait()
                    self.logger.unregister_process(proc)

                    # Fallback to FFmpeg for ADX if vgmstream fails
                    if not (os.path.exists(wav_path) and os.path.getsize(wav_path) > 0) and fmt == "adx" and os.path.exists(self.ffmpeg_path):
                        cmd_ff = [self.ffmpeg_path, "-y", "-i", a_file, wav_path]
                        proc_ff = subprocess.Popen(cmd_ff, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                        self.logger.register_process(proc_ff)
                        proc_ff.wait()
                        self.logger.unregister_process(proc_ff)

                    if os.path.exists(wav_path) and os.path.getsize(wav_path) > 0:
                        wav_streams[chan] = wav_path
                    else:
                        self.logger.log(f"[WARN] Audio channel {chan} ({fmt.upper()}) decoding failed.")

            # Mux to final MP4 via FFmpeg
            self.logger.check_cancelled()
            if not os.path.exists(self.ffmpeg_path):
                self.logger.log("[ERROR] FFmpeg not found for muxing.")
                return None

            ffmpeg_cmd = [self.ffmpeg_path, "-y"]
            if video_codec == "264":
                ffmpeg_cmd.extend(["-r", "30", "-i", video_path])
            else:
                ffmpeg_cmd.extend(["-i", video_path])

            selected_chans = []
            if preferred_audio == "multi" or len(wav_streams) == 1:
                selected_chans = sorted(wav_streams.keys())
            elif preferred_audio == "cn" and 0 in wav_streams:
                selected_chans = [0]
            elif preferred_audio == "en" and 1 in wav_streams:
                selected_chans = [1]
            elif preferred_audio == "jp" and 2 in wav_streams:
                selected_chans = [2]
            elif preferred_audio == "kr" and 3 in wav_streams:
                selected_chans = [3]
            else:
                selected_chans = sorted(wav_streams.keys())

            for chan in selected_chans:
                ffmpeg_cmd.extend(["-i", wav_streams[chan]])

            ffmpeg_cmd.extend(["-map", "0:v:0"])

            for idx, chan in enumerate(selected_chans):
                ffmpeg_cmd.extend(["-map", f"{idx + 1}:a:0"])
                lang_code, lang_name = LANGUAGE_MAP.get(chan, ("und", f"Track {chan}"))
                ffmpeg_cmd.extend([
                    f"-metadata:s:a:{idx}", f"language={lang_code}",
                    f"-metadata:s:a:{idx}", f"title={lang_name}"
                ])

            ffmpeg_cmd.extend(["-c:v", "copy"])
            if selected_chans:
                ffmpeg_cmd.extend(["-c:a", "aac", "-b:a", "192k"])
            else:
                self.logger.log(f"[WARN] No audio tracks available for {stem}.usm. Muxing video only.")

            ffmpeg_cmd.append(final_mp4)

            self.logger.log(f"[*] Muxing MP4: {os.path.basename(final_mp4)} ({len(selected_chans)} audio tracks)...")
            proc = subprocess.Popen(ffmpeg_cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            self.logger.register_process(proc)
            proc.wait()
            self.logger.unregister_process(proc)

            if not video_decrypted_cleanly:
                if has_key:
                    self.logger.log(f"[WARN] Video decryption key for {stem}.usm appears invalid/outdated (frames may be corrupted/blank).")
                else:
                    self.logger.log(f"[WARN] {stem}.usm video stream is encrypted, but no decryption key was found in database.")

            if os.path.exists(final_mp4) and os.path.getsize(final_mp4) > 0:
                if video_decrypted_cleanly:
                    self.logger.log(f"[OK] USM Conversion Complete: {final_mp4} ({format_size(os.path.getsize(final_mp4))})")
                else:
                    self.logger.log(f"[WARN] USM Converted with video warnings (missing/outdated key): {final_mp4} ({format_size(os.path.getsize(final_mp4))})")
                return final_mp4
            else:
                self.logger.log(f"[ERROR] Failed to create {final_mp4}")
                return None

        except InterruptedJobError:
            self.logger.log(f"[CANCEL] Conversion cancelled for {stem}.usm")
            raise
        except Exception as e:
            self.logger.log(f"[ERROR] USM Conversion failed: {e}")
            return None
        finally:
            try:
                if os.path.exists(temp_dir):
                    import shutil
                    shutil.rmtree(temp_dir, ignore_errors=True)
            except Exception:
                pass

    def convert_batch(
        self,
        usm_files: List[str],
        output_dir: str,
        preferred_audio: str = "multi"
    ) -> List[str]:
        """Convert a list of USM files to MP4 in batch."""
        converted = []
        total = len(usm_files)
        self.logger.log(f"=== STARTING BATCH USM CONVERSION ({total} files) ===")

        for idx, usm in enumerate(usm_files):
            if self.logger.is_cancelled:
                break
            stem = Path(usm).stem
            self.logger.log(f"[{idx+1}/{total}] Converting {stem}.usm ...", (idx + 1) / total)
            mp4 = self.convert_usm(usm, output_dir, preferred_audio=preferred_audio)
            if mp4:
                converted.append(mp4)

        self.logger.log(f"[DONE] Batch conversion finished: {len(converted)}/{total} succeeded.")
        return converted
