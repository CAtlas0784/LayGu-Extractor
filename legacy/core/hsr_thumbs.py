"""Thumbnail and probe caches for the HSR cutscene gallery.

Thumbnails come from the converted MP4 (never from the encrypted USM) and are
cached under output/thumbs/hsr keyed by path+size+mtime, so re-runs and changed
files regenerate correctly. Probe metadata (duration, audio languages) uses the
same cache directory and is populated lazily by the UI.
"""
import hashlib
import json
import subprocess
from pathlib import Path

THUMB_WIDTH = 480


def thumb_key(relative: str, size: int, mtime_ns: int) -> str:
    digest = hashlib.sha1(f"{relative}|{size}|{mtime_ns}".encode("utf-8")).hexdigest()
    return digest[:16]


def thumb_dir(output_dir: Path) -> Path:
    return output_dir / "thumbs" / "hsr"


def thumb_path(output_dir: Path, key: str) -> Path:
    return thumb_dir(output_dir) / f"{key}.jpg"


def ensure_thumbnail(ffmpeg: str, mp4_path: Path, out_path: Path) -> bool:
    """Grab one representative frame. Tries 1s in first, then the first frame —
    very short clips have no frame at 1s."""
    out_path.parent.mkdir(parents=True, exist_ok=True)
    for seek in ("1", "0"):
        command = [
            ffmpeg, "-nostdin", "-y", "-v", "error",
            "-ss", seek, "-i", str(mp4_path),
            "-frames:v", "1", "-vf", f"scale={THUMB_WIDTH}:-2",
            "-q:v", "4", str(out_path),
        ]
        try:
            result = subprocess.run(command, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.TimeoutExpired):
            continue
        if result.returncode == 0 and out_path.is_file() and out_path.stat().st_size > 0:
            return True
        out_path.unlink(missing_ok=True)
    return False


# ---------------- probe cache ----------------

PROBE_CACHE_NAME = "probe-cache.json"


def load_probe_cache(output_dir: Path) -> dict:
    path = thumb_dir(output_dir) / PROBE_CACHE_NAME
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def save_probe_cache(output_dir: Path, cache: dict) -> None:
    directory = thumb_dir(output_dir)
    try:
        directory.mkdir(parents=True, exist_ok=True)
        staged = directory / (PROBE_CACHE_NAME + ".tmp")
        staged.write_text(json.dumps(cache, indent=1, sort_keys=True), encoding="utf-8")
        staged.replace(directory / PROBE_CACHE_NAME)
    except OSError:
        pass


def probe_cache_key(relative: str, size: int, mtime_ns: int) -> str:
    return f"{relative}:{size}:{mtime_ns}"


def probe_media(ffprobe: str, media_path: Path) -> dict | None:
    """ffprobe a converted file → {duration, audio_languages, video} or None."""
    command = [
        ffprobe, "-v", "error", "-print_format", "json",
        "-show_format", "-show_streams", str(media_path),
    ]
    try:
        result = subprocess.run(command, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if result.returncode:
        return None
    try:
        data = json.loads(result.stdout)
    except ValueError:
        return None
    entry: dict = {}
    duration = data.get("format", {}).get("duration")
    if duration:
        try:
            entry["duration"] = round(float(duration), 1)
        except (TypeError, ValueError):
            pass
    audio = []
    video = None
    for stream in data.get("streams", []):
        if stream.get("codec_type") == "audio":
            audio.append((stream.get("tags") or {}).get("language", "und"))
        elif stream.get("codec_type") == "video" and video is None:
            video = {
                "codec": stream.get("codec_name"),
                "width": stream.get("width"),
                "height": stream.get("height"),
                "fps": stream.get("avg_frame_rate"),
            }
    if audio:
        entry["audio_languages"] = audio
    if video:
        entry["video"] = video
    return entry or None


def format_duration(seconds: float | None) -> str:
    if not seconds or seconds <= 0:
        return "—"
    minutes, rest = divmod(int(seconds), 60)
    if minutes >= 60:
        hours, minutes = divmod(minutes, 60)
        return f"{hours}:{minutes:02d}:{rest:02d}"
    return f"{minutes}:{rest:02d}"
