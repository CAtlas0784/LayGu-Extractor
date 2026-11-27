"""Index and export standalone Honkai: Star Rail video assets."""
import functools
import json
import os
import shutil
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path

from .utils import InterruptedJobError, ProgressLogger
from .usm_converter import read_videoaes_nonce
from .video_extractor import VideoExtractor


VIDEO_FORMATS = {".usm", ".mp4", ".mkv", ".webm", ".mov", ".avi", ".bk2", ".bik"}
BASELINE_NAME = "hsr-video-baseline.json"
VIDEO_CONFIG_NAME = "VideoConfig.json"


@functools.lru_cache(maxsize=1)
def load_video_config() -> dict:
    """Map USM stem -> {video_id, caption_path} from the game's VideoConfig table.

    VideoConfig.json is a dump of the installed game's video manifest: each row
    carries VideoID, VideoPath and the caption asset path shown in-game. Entries
    missing from the table simply have no metadata.
    """
    root = Path(__file__).resolve().parents[2]
    path = root / VIDEO_CONFIG_NAME
    fallback = root / "assets" / VIDEO_CONFIG_NAME
    for candidate in (path, fallback):
        try:
            entries = json.loads(candidate.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        mapping = {}
        for entry in entries if isinstance(entries, list) else []:
            video_path = entry.get("VideoPath")
            if not video_path:
                continue
            mapping[Path(str(video_path)).stem.lower()] = {
                "video_id": entry.get("VideoID"),
                "caption_path": entry.get("CaptionPath") or "",
            }
        return mapping
    return {}


@dataclass(frozen=True)
class HsrVideo:
    source: Path
    relative: Path

    @property
    def category(self) -> str:
        name = self.source.stem.lower()
        if "guide" in self.relative.parent.as_posix().lower() or "tutorial" in name:
            return "Guide"
        if name.startswith("cs_"):
            return "Cutscene"
        return "Other video"

    @property
    def exported_path(self) -> Path:
        # Keep the original extension in the name to avoid stem collisions.
        name = self.relative.name
        if self.source.suffix.lower() == ".usm":
            name += ".mp4"
        return self.relative.with_name(name)

    @property
    def raw_saved_path(self) -> Path:
        return Path("videos") / "hsr_raw" / self.relative

    @functools.cached_property
    def is_videoaes_encrypted(self) -> bool:
        """True when the video stream needs a runtime-derived VideoAES key.

        Modern HSR USMs carry a VIDEO_HDRINFO nonce in the @SFV header; a
        non-zero nonce marks AES encryption (verified against a full local
        install scan: every non-zero-nonce file failed decode without a
        runtime key, every zero-nonce file decoded cleanly).
        """
        if self.source.suffix.lower() != ".usm":
            return False
        nonce = read_videoaes_nonce(str(self.source))
        return bool(nonce) and any(nonce)

    @functools.cached_property
    def video_config_entry(self) -> dict | None:
        """Game VideoConfig metadata for this video, when the table lists it."""
        return load_video_config().get(self.source.stem.lower())

    def is_export_current(self, output_dir: Path) -> bool:
        try:
            target = output_dir / "videos" / "hsr" / self.exported_path
            target_stat = target.stat()
            return target_stat.st_size > 0 and target_stat.st_mtime_ns == self.source.stat().st_mtime_ns
        except OSError:
            return False

    def baseline_state(self, baseline: dict | None, output_dir: Path) -> str:
        """Compare against a saved baseline: 'new', 'changed', 'missing' or ''."""
        if baseline is None:
            return ""
        key = self.relative.as_posix()
        entry = baseline.get(key)
        if entry is None:
            return "new"
        try:
            stat = self.source.stat()
            if stat.st_size != entry.get("size") or stat.st_mtime_ns != entry.get("mtime_ns"):
                return "changed"
        except OSError:
            return "missing"
        return ""


def scan_hsr_videos(source_dir: Path, logger: ProgressLogger) -> list[HsrVideo]:
    """Accept the game install, StarRail_Data, or a standalone video folder."""
    source_dir = source_dir.resolve(strict=True)
    if not source_dir.is_dir():
        raise NotADirectoryError(source_dir)
    data_dir = source_dir / "StarRail_Data"
    if data_dir.is_dir():
        source_dir = data_dir
    items = []

    def report_error(error: OSError):
        logger.log(f"[WARN] Could not scan {error.filename}: {error.strerror}")

    for directory, _, files in os.walk(source_dir, onerror=report_error):
        logger.check_cancelled()
        for name in files:
            path = Path(directory) / name
            if path.suffix.lower() not in VIDEO_FORMATS:
                continue
            items.append(HsrVideo(path, path.relative_to(source_dir)))
    items.sort(key=lambda item: item.relative.as_posix().casefold())
    logger.log(f"[HSR] Indexed {len(items)} video files in {source_dir}")
    return items


def load_hsr_baseline(output_dir: Path) -> dict | None:
    path = output_dir / BASELINE_NAME
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def save_hsr_baseline(items: list[HsrVideo], output_dir: Path, logger: ProgressLogger) -> Path:
    """Record the current install snapshot so future scans can flag new/changed videos."""
    output_dir.mkdir(parents=True, exist_ok=True)
    path = output_dir / BASELINE_NAME
    snapshot = {}
    for item in items:
        logger.check_cancelled()
        try:
            stat = item.source.stat()
            snapshot[item.relative.as_posix()] = {
                "size": stat.st_size,
                "mtime_ns": stat.st_mtime_ns,
            }
        except OSError as error:
            logger.log(f"[WARN] Baseline skipped {item.relative}: {error.strerror}")
    staged = path.with_suffix(".json.tmp")
    staged.write_text(json.dumps(snapshot, indent=1, sort_keys=True), encoding="utf-8")
    staged.replace(path)
    logger.log(f"[HSR] Saved update baseline with {len(snapshot)} videos to {path}")
    return path


def export_hsr_videos(
    items: list[HsrVideo], output_dir: Path, ffmpeg: str, vgmstream: str,
    logger: ProgressLogger,
) -> tuple[int, int, int, int]:
    """Publish completed files atomically and continue past per-file failures.

    Returns (exported, up_to_date, failed, needs_runtime_key).
    """
    extractor = VideoExtractor(str(output_dir), str(output_dir),
                               ffmpeg_path=ffmpeg, vgmstream_path=vgmstream, logger=logger)
    if any(item.source.suffix.lower() == ".usm" for item in items) and not extractor.usm_converter:
        raise RuntimeError("Configure FFmpeg and vgmstream before exporting USM videos.")
    exported = skipped = failed = needs_key = 0
    for index, item in enumerate(items):
        logger.check_cancelled()
        destination = output_dir / "videos" / "hsr" / item.exported_path
        logger.log(f"[HSR] {index + 1}/{len(items)} {item.relative}", index / len(items))
        try:
            source_stat = item.source.stat()
            if item.is_export_current(output_dir):
                skipped += 1
                continue
            if item.is_videoaes_encrypted and extractor.usm_converter.get_aes_key_for_file(str(item.source)) is None:
                needs_key += 1
                raw_copy = output_dir / "videos" / "hsr_raw" / item.relative
                raw_copy.parent.mkdir(parents=True, exist_ok=True)
                if not raw_copy.is_file() or raw_copy.stat().st_size != source_stat.st_size:
                    staged_raw = raw_copy.with_suffix(raw_copy.suffix + ".tmp")
                    shutil.copyfile(item.source, staged_raw)
                    os.utime(staged_raw, ns=(source_stat.st_atime_ns, source_stat.st_mtime_ns))
                    staged_raw.replace(raw_copy)
                logger.log(
                    f"[HSR AES] {item.relative}: video stream needs a runtime VideoAES key; "
                    "original USM saved to hsr_raw. Play the cutscene with "
                    "tools/capture_video_key.py running to capture it."
                )
                continue
            destination.parent.mkdir(parents=True, exist_ok=True)
            with tempfile.TemporaryDirectory(prefix=".hsr-", dir=output_dir) as staging:
                if item.source.suffix.lower() == ".usm":
                    result = extractor.usm_converter.convert_usm(
                        str(item.source), staging, target_stem="video"
                    )
                    if not result:
                        raise ValueError("USM conversion failed")
                    staged = Path(result)
                    # Catch unusable MP4s that the legacy converter can return with warnings.
                    command = [ffmpeg, "-nostdin", "-v", "error", "-xerror", "-i", result,
                               "-map", "0:v:0", "-frames:v", "8", "-f", "null", "-"]
                    with subprocess.Popen(command, stdout=subprocess.DEVNULL,
                                          stderr=subprocess.PIPE) as process:
                        logger.register_process(process)
                        try:
                            _, errors = process.communicate(timeout=30)
                        except subprocess.TimeoutExpired:
                            process.kill()
                            process.communicate()
                            raise ValueError("Video validation timed out") from None
                        finally:
                            logger.unregister_process(process)
                        logger.check_cancelled()
                        error_text = errors.decode(errors="replace").strip()
                        if process.returncode:
                            raise ValueError(error_text)
                        # Old FFmpeg builds exit 0 while the decoder conceals a
                        # broken stream; treat reported H.264 errors as fatal.
                        patterns = extractor.usm_converter.H264_ERROR_PATTERNS
                        hit = next((pattern for pattern in patterns if pattern in error_text), None)
                        if hit:
                            raise ValueError(f"video decode error detected in stderr: {hit}")
                else:
                    staged = Path(staging) / destination.name
                    shutil.copyfile(item.source, staged)
                logger.check_cancelled()
                os.utime(staged, ns=(source_stat.st_atime_ns, source_stat.st_mtime_ns))
                staged.replace(destination)
            exported += 1
        except InterruptedJobError:
            raise
        except (OSError, ValueError) as error:
            failed += 1
            logger.log(f"[HSR ERROR] {item.relative}: {error}")
    logger.log(f"[HSR] Exported {exported}, up to date {skipped}, failed {failed}, "
               f"needs runtime key {needs_key}", 1.0)
    return exported, skipped, failed, needs_key
