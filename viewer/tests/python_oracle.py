"""Golden oracle: demux a USM with the validated Python implementation and
print sha1 per elementary stream, in the same format as `usm demux`.

Usage (from repo root):  python viewer/tests/python_oracle.py <file.usm> [...]
"""
import hashlib
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "legacy"))

from core.usm_converter import (  # noqa: E402
    UsmConverter, generate_keys, decrypt_video_packet, decrypt_video_packet_aes,
    decrypt_audio_packet, read_videoaes_nonce,
)


class Quiet:
    is_cancelled = False

    def log(self, *a, **k):
        pass

    def check_cancelled(self):
        pass


def oracle(conv: UsmConverter, path: str):
    key = conv._select_verified_key(path)
    aes_key = conv.get_aes_key_for_file(path)
    has_key = key is not None and key != 0
    video_key, audio_key = generate_keys(key) if has_key else (b"", b"")
    nonce = None
    if aes_key is not None:
        data = Path(path).read_bytes()
        at = data.find(b"<NULL>\x00VIDEO_HDRINFO\x00")
        nonce = data[at - 8:at]
    elif read_videoaes_nonce(path) not in (None, b"\x00" * 8):
        print(f"{Path(path).name}: MISSING_AES_KEY")
        return
    vh = hashlib.sha1()
    vcount = 0
    ah, fmts = {}, {}
    with open(path, "rb") as f:
        while True:
            hdr = f.read(8)
            if len(hdr) < 8:
                break
            magic = hdr[:4]
            size = struct.unpack(">I", hdr[4:8])[0]
            chunk = f.read(size)
            if magic not in (b"@SFV", b"@SFA"):
                continue
            off = chunk[1]
            pad = struct.unpack(">H", chunk[2:4])[0]
            if chunk[7] & 3 != 0:
                continue
            payload = chunk[off:size - pad]
            if magic == b"@SFV":
                if aes_key is not None:
                    payload = decrypt_video_packet_aes(payload, aes_key, nonce, int.from_bytes(chunk[8:12], "big"))
                elif has_key:
                    payload = decrypt_video_packet(payload, video_key)
                vh.update(payload)
                vcount += 1
            else:
                ch = chunk[4]
                if ch not in ah:
                    ah[ch] = hashlib.sha1()
                    fmts[ch] = "hca" if (payload.startswith(b"HCA") or payload.startswith(b"\xc8\xc3\xc1")
                                         or payload.startswith(b"\xff\xff")) else "adx"
                if fmts[ch] == "adx" and has_key:
                    payload = decrypt_audio_packet(payload, audio_key)
                ah[ch].update(payload)
    print(f"{Path(path).name}: video packets={vcount} sha1={vh.hexdigest()}")
    for ch in sorted(ah):
        print(f"{Path(path).name}: audio ch{ch} {fmts[ch]} sha1={ah[ch].hexdigest()}")


def main():
    conv = UsmConverter("ffmpeg_missing", "vgm_missing", logger=Quiet())
    import os
    ff = os.environ.get("LAYGU_FFMPEG")
    if ff:
        conv.ffmpeg_path = ff
    for p in sys.argv[1:]:
        oracle(conv, p)


if __name__ == "__main__":
    main()
