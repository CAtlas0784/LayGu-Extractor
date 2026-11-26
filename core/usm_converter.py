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
import time
from typing import Optional, Dict, List, Tuple
from pathlib import Path
from .utils import ProgressLogger, format_size, InterruptedJobError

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
    if len(video_key) < 0x40:
        return packet
    data = bytearray(packet)
    encrypted_part_size = len(data) - 0x40
    if encrypted_part_size >= 0x200:
        rolling = bytearray(video_key)
        for i in range(0x100, encrypted_part_size):
            data[0x40 + i] ^= rolling[0x20 + i % 0x20]
            rolling[0x20 + i % 0x20] = data[0x40 + i] ^ video_key[0x20 + i % 0x20]

        for i in range(0x100):
            rolling[i % 0x20] ^= data[0x140 + i]
            data[0x40 + i] ^= rolling[i % 0x20]

    return bytes(data)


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
    ):
        self.ffmpeg_path = ffmpeg_path
        self.vgmstream_path = vgmstream_path
        self.logger = logger or ProgressLogger()
        self.debug = debug
        self.keys: Dict[str, int] = {}
        self._load_keys(keys_file)

    def _load_keys(self, keys_file: Optional[str] = None):
        """Load known decryption keys from assets/usm_keys.json or custom file."""
        candidates = []
        if keys_file and os.path.exists(keys_file):
            candidates.append(keys_file)
        
        base_dir = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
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
            key = self.get_key_for_file(usm_path)

        has_key = key is not None and key != 0
        video_key, audio_key = generate_keys(key) if has_key else (b"", b"")
        if has_key:
            self.logger.log(f"[*] Decrypting {stem}.usm using key {key}...")
        else:
            self.logger.log(f"[*] Processing {stem}.usm (unencrypted / standard)...")

        temp_dir = os.path.join(output_dir, f"_temp_{stem}")
        os.makedirs(temp_dir, exist_ok=True)

        # Write companion .hcakey for VGMStream to natively decrypt CRI HCA audio
        if has_key:
            try:
                with open(os.path.join(temp_dir, ".hcakey"), "wb") as f_hk:
                    f_hk.write(struct.pack(">Q", key))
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
            # Demux loop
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

                            if has_key:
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
