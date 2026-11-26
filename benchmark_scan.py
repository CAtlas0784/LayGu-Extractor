#!/usr/bin/env python3
"""
benchmark_scan.py - Measure how fast VideoExtractor.scan_generic_directory runs.

Usage:
    python benchmark_scan.py <game_folder_path>
"""

import sys
import time
import os

sys.path.insert(0, os.path.dirname(__file__))

from core.utils import ProgressLogger


class TimingLogger(ProgressLogger):
    def __init__(self):
        super().__init__()

    def log(self, msg: str, progress: float = None):
        ts = time.strftime("%H:%M:%S")
        print(f"[{ts}] {msg}")


def main():
    if len(sys.argv) < 2:
        print(f"Usage: python {sys.argv[0]} <game_folder_path>")
        sys.exit(1)

    folder = sys.argv[1]
    if not os.path.isdir(folder):
        print(f"[ERROR] Not a directory: {folder}")
        sys.exit(1)

    logger = TimingLogger()
    from core.video_extractor import VideoExtractor

    output_dir = os.path.join(os.path.dirname(__file__), "_benchmark_output")
    os.makedirs(output_dir, exist_ok=True)

    v = VideoExtractor(
        streaming_assets=folder,
        output_dir=output_dir,
        ffmpeg_path=None,
        vgmstream_path=None,
        logger=logger,
        lazy_load_usm=True,
        perf_logging=True,
    )

    print(f"\n{'='*60}")
    print(f"  Benchmarking scan_generic_directory")
    print(f"  Folder: {folder}")
    print(f"{'='*60}\n")

    t_start = time.perf_counter()
    videos = v.scan_generic_directory(folder)
    t_end = time.perf_counter()
    elapsed = t_end - t_start

    print(f"\n{'='*60}")
    print(f"  BENCHMARK RESULTS")
    print(f"  Total time  : {elapsed:.2f}s")
    print(f"  Videos found: {len(videos)}")
    print(f"{'='*60}\n")

    import shutil
    try:
        shutil.rmtree(output_dir, ignore_errors=True)
    except Exception:
        pass


if __name__ == "__main__":
    main()
