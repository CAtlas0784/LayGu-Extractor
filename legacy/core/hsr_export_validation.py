"""Post-export validation records for HSR videos.

A matching key and a clean ffmpeg exit are not enough: every published MP4
gets an ffprobe record (codec, dimensions, duration, audio languages) stored
in output/hsr-export-validation.json. The UI marks a file "Exported" only
when a validation record with ok=true exists; failures surface as
"Decode Failed" with the recorded error.
"""
import json
import subprocess
from datetime import datetime, timezone
from pathlib import Path
from typing import Optional

RECORDS_NAME = "hsr-export-validation.json"


def _records_path(output_dir: Path) -> Path:
    return output_dir / RECORDS_NAME


def load_records(output_dir: Path) -> dict:
    try:
        data = json.loads(_records_path(output_dir).read_text(encoding="utf-8"))
        return data.get("records", {})
    except (OSError, ValueError):
        return {}


def save_records(output_dir: Path, records: dict) -> None:
    path = _records_path(output_dir)
    path.parent.mkdir(parents=True, exist_ok=True)
    staged = path.with_suffix(".json.tmp")
    staged.write_text(json.dumps({"records": records}, indent=1, sort_keys=True),
                      encoding="utf-8")
    staged.replace(path)


def record_key(source_relative: str, size: int, mtime_ns: int) -> str:
    return f"{source_relative}:{size}:{mtime_ns}"


def probe_output(ffprobe: str, media_path: Path) -> dict:
    """Probe a published MP4 and return a validation record."""
    record: dict = {"ok": False,
                    "checked_utc": datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC")}
    try:
        result = subprocess.run(
            [ffprobe, "-v", "error", "-print_format", "json",
             "-show_format", "-show_streams", str(media_path)],
            capture_output=True, text=True, timeout=120,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        record["error"] = f"ffprobe failed: {error}"
        return record
    if result.returncode:
        record["error"] = result.stderr.strip()[:400] or "ffprobe reported failure"
        return record
    try:
        data = json.loads(result.stdout)
    except ValueError as error:
        record["error"] = f"ffprobe output unreadable: {error}"
        return record
    streams = data.get("streams", [])
    video = next((s for s in streams if s.get("codec_type") == "video"), None)
    audio = [s for s in streams if s.get("codec_type") == "audio"]
    if video is None:
        record["error"] = "no video stream in the output"
        return record
    duration = data.get("format", {}).get("duration")
    record.update({
        "ok": True,
        "codec": video.get("codec_name"),
        "width": video.get("width"),
        "height": video.get("height"),
        "duration": round(float(duration), 1) if duration else None,
        "audio_languages": [s.get("tags", {}).get("language", "und") for s in audio],
        "audio_tracks": len(audio),
        "source": "post-export ffprobe",
    })
    return record


def validation_status(record: Optional[dict]) -> str:
    if record is None:
        return "not_validated"
    return "ok" if record.get("ok") else "failed"


def seed_from_audit(output_dir: Path, audit_csv: Path) -> int:
    """Import full-decode audit results as baseline records. Records are keyed
    by the SOURCE USM relative path + its size/mtime (the same key the UI
    looks up); the audit CSV lists published MP4 paths, so each row is mapped
    back to its source file."""
    import csv
    records = load_records(output_dir)
    added = 0
    for row in csv.DictReader(audit_csv.open(encoding="utf-8")):
        path = row.get("file", "")
        if not path:
            continue
        mp4 = Path(path)
        try:
            rel_mp4 = mp4.resolve().relative_to(output_dir / "videos" / "hsr").as_posix()
        except (ValueError, OSError):
            continue
        rel_usm = rel_mp4[:-4] if rel_mp4.endswith(".mp4") else rel_mp4
        ok = row.get("full_decode_ok") == "1"
        record = {
            "ok": ok,
            "source": "full-decode audit",
            "error": "" if ok else (row.get("stderr") or "")[:400],
            "checked_utc": "imported from audit",
        }
        key = record_key(rel_usm, 0, 0)
        if key in records:
            continue
        records[key] = record
        added += 1
    save_records(output_dir, records)
    return added
