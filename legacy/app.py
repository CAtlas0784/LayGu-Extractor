"""
InfiniteLaygu Extractor - Universal Game Asset Suite, Media Inspector & Multilingual Audio Syncer
4K High-DPI Modern Desktop UI built with CustomTkinter.
Supports:
- Universal Asset Extraction across Any Game or Custom Folder (Videos, 3D Models, Audio/Wwise, Datamine)
- Pre-configured High-Performance Pipeline for games with numPath / StreamingAssets structure
- In-App Cutscene Player & Asset Dependency Inspector with Strict Audio Syncing (No fake tracks, Native priority)
- High-Performance Paginated UI rendering (0% lag on 4K multi-monitor dragging)
"""
import os
import sys
import json
import csv
import queue
import time
import shutil
import threading
import subprocess
import customtkinter as ctk
from PIL import Image, ImageTk
from pathlib import Path
import tkinter as tk
from tkinter import filedialog, messagebox, ttk
from typing import Optional, List, Dict, Any

from core.utils import load_config, save_config, resolve_path, format_size, ProgressLogger, InterruptedJobError
from core.video_extractor import VideoExtractor
from core.audio_extractor import AudioExtractor
from core.model_extractor import ModelExtractor
from core.datamine_extractor import DatamineExtractor
from core.cutscene_syncer import CutsceneCatalog, CutscenePlayerEngine, CutsceneMetadata
from core.hsr_cutscenes import export_hsr_videos, load_hsr_baseline, save_hsr_baseline, scan_hsr_videos
from core.hsr_export_validation import load_records, probe_output, record_key, save_records
from core.hsr_key_resolver import HsrKeyResolver
from core.hsr_thumbs import (
    ensure_thumbnail, format_duration, load_probe_cache, probe_cache_key,
    probe_media, save_probe_cache, thumb_key, thumb_path,
)


class HsrJobLogger(ProgressLogger):
    """Tees job output into the main log while capturing per-file HSR errors so
    the gallery can show them next to the affected cutscene."""

    def __init__(self, base: ProgressLogger):
        super().__init__(callback=base.callback)
        self._base = base
        self.errors: Dict[str, str] = {}

    def log(self, message: str, progress: float = -1.0):
        self._base.log(message, progress)
        if message.startswith("[HSR ERROR] "):
            relative, _, detail = message[len("[HSR ERROR] "):].partition(": ")
            self.errors[relative.strip()] = detail.strip() or "export failed"

    def register_process(self, proc):
        self._base.register_process(proc)

    def unregister_process(self, proc):
        self._base.unregister_process(proc)

    @property
    def is_cancelled(self) -> bool:
        return self._base.is_cancelled

    def cancel(self):
        self._base.cancel()

    def check_cancelled(self):
        self._base.check_cancelled()

# Set modern dark appearance
ctk.set_appearance_mode("dark")
ctk.set_default_color_theme("blue")


def describe_media_info(data: dict) -> str:
    """Summarize an ffprobe result into one human-readable line."""
    streams = data.get("streams", [])
    duration = data.get("format", {}).get("duration")
    parts = []
    for stream in streams:
        kind = stream.get("codec_type")
        if kind == "video":
            parts.append(f"video {stream.get('codec_name')} {stream.get('width')}x{stream.get('height')}"
                         f" @ {stream.get('avg_frame_rate', '?')} fps")
        elif kind == "audio":
            language = (stream.get("tags") or {}).get("language", "und")
            parts.append(f"audio {stream.get('codec_name')} {stream.get('channels')}ch"
                         f" {stream.get('sample_rate', '?')} Hz [{language}]")
    if duration:
        try:
            minutes, seconds = divmod(float(duration), 60)
            parts.append(f"duration {int(minutes)}m{seconds:.1f}s")
        except (TypeError, ValueError):
            pass
    return " | ".join(parts) if parts else "no streams found"


class PurgeConfirmModal(ctk.CTkToplevel):
    """Modal dialog displaying safety guarantees, itemized breakdown of extracted assets, and selective deletion options."""
    def __init__(self, parent, out_dir: str, stats: dict, on_action):
        super().__init__(parent)
        self.title("🗑️ จัดการและลบไฟล์ที่สกัดมา (Manage Extracted Assets)")
        self.attributes("-topmost", True)
        self.resizable(False, False)
        self.transient(parent)

        self.out_dir = out_dir
        self.stats = stats
        self.on_action = on_action

        # Dimensions & center position relative to parent
        w, h = 670, 580
        self.update_idletasks()
        try:
            pw = parent.winfo_width()
            ph = parent.winfo_height()
            px = parent.winfo_rootx()
            py = parent.winfo_rooty()
            x = px + max(0, (pw - w) // 2)
            y = py + max(0, (ph - h) // 2)
            self.geometry(f"{w}x{h}+{x}+{y}")
        except Exception:
            self.geometry(f"{w}x{h}")

        self._build_ui()
        self.grab_set()

    def _build_ui(self):
        container = ctk.CTkFrame(self, fg_color="transparent")
        container.pack(fill="both", expand=True, padx=22, pady=18)

        # Header
        h_box = ctk.CTkFrame(container, fg_color="transparent")
        h_box.pack(fill="x", pady=(0, 10))
        t_lbl = ctk.CTkLabel(h_box, text="🗑️ จัดการและลบไฟล์ที่สกัดมา (Extracted Assets)",
                             font=ctk.CTkFont(family="Segoe UI", size=18, weight="bold"))
        t_lbl.pack(anchor="w")
        sub_lbl = ctk.CTkLabel(h_box, text="ระบบลบไฟล์ที่สกัด (Extract) ออกมาเพื่อคืนพื้นที่ฮาร์ดดิสก์ให้คุณ",
                               font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#8c909e")
        sub_lbl.pack(anchor="w")

        # Green Safety Shield Banner
        safety_box = ctk.CTkFrame(container, fg_color="#0d2b1d", border_color="#1e7e48", border_width=1, corner_radius=8)
        safety_box.pack(fill="x", pady=(0, 12))
        s_title = ctk.CTkLabel(safety_box, text="🛡️ ปลอดภัย 100% — โปรเจกต์และซอร์สโค้ดจะไม่ถูกลบ",
                               font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"), text_color="#2ecc71")
        s_title.pack(anchor="w", padx=14, pady=(8, 2))
        s_desc = ctk.CTkLabel(safety_box,
                              text="ระบบจะลบเฉพาะไฟล์ที่อยู่ภายในโฟลเดอร์ output/ เท่านั้น\n"
                                   "ไฟล์ซอร์สโค้ดของโปรแกรมทั้งหมด (app.py, core/, config.json, README) จะปลอดภัย ไม่ได้รับผลกระทบใดๆ ทั้งสิ้น",
                              font=ctk.CTkFont(family="Segoe UI", size=11), text_color="#a8d5ba", justify="left")
        s_desc.pack(anchor="w", padx=14, pady=(0, 8))

        # Target Folder Info
        f_box = ctk.CTkFrame(container, fg_color="#181a20", corner_radius=6)
        f_box.pack(fill="x", pady=(0, 12))
        f_lbl = ctk.CTkLabel(f_box, text=f"📁 โฟลเดอร์เป้าหมาย:  {self.out_dir}",
                             font=ctk.CTkFont(family="Consolas", size=11), text_color="#bdc3c7", anchor="w")
        f_lbl.pack(fill="x", padx=12, pady=6)

        # Itemized Breakdown Table
        b_frame = ctk.CTkFrame(container, fg_color="#20232d", corner_radius=8)
        b_frame.pack(fill="x", pady=(0, 14))

        th_row = ctk.CTkFrame(b_frame, fg_color="transparent")
        th_row.pack(fill="x", padx=14, pady=(8, 4))
        ctk.CTkLabel(th_row, text="หมวดหมู่ไฟล์ที่สกัดมา", font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"), text_color="#95a5a6").pack(side="left")
        ctk.CTkLabel(th_row, text="จำนวนไฟล์ / ขนาด", font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"), text_color="#95a5a6").pack(side="right")

        def add_item_row(label, count, size_fmt, note=""):
            row = ctk.CTkFrame(b_frame, fg_color="transparent")
            row.pack(fill="x", padx=14, pady=3)
            txt = f"{label}  ({note})" if note else label
            ctk.CTkLabel(row, text=txt, font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#ecf0f1").pack(side="left")
            ctk.CTkLabel(row, text=f"{count:,} ไฟล์  |  {size_fmt}", font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"), text_color="#3498db").pack(side="right")

        add_item_row("🌐 วิดีโอ Generic", self.stats["generic"]["cnt"], self.stats["generic"]["fmt"], "เกมอื่นๆ ที่สแกน")
        add_item_row("🎬 วิดีโอคัตซีน (numPath)", self.stats["numpath"]["cnt"], self.stats["numpath"]["fmt"], "Gameplay, Guides & Login")
        add_item_row("🎵 ไฟล์เสียง Wwise", self.stats["audio"]["cnt"], self.stats["audio"]["fmt"], "Voiceovers & BGM")

        misc_cnt = self.stats["models"]["cnt"] + self.stats["datamine"]["cnt"]
        misc_sz = self.stats["models"]["sz"] + self.stats["datamine"]["sz"]
        add_item_row("📦 โมเดล 3D & Datamine", misc_cnt, format_size(misc_sz), "Tables & Manifests")

        # Divider
        div = ctk.CTkFrame(b_frame, fg_color="#353b48", height=1)
        div.pack(fill="x", padx=14, pady=6)

        # Total Row
        tot_row = ctk.CTkFrame(b_frame, fg_color="transparent")
        tot_row.pack(fill="x", padx=14, pady=(2, 10))
        ctk.CTkLabel(tot_row, text="📊 รวมทั้งหมดในโฟลเดอร์ output:", font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"), text_color="#f1c40f").pack(side="left")
        ctk.CTkLabel(tot_row, text=f"{self.stats['total']['cnt']:,} ไฟล์  |  {self.stats['total']['fmt']}",
                     font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"), text_color="#f1c40f").pack(side="right")

        # Action Buttons Box
        btn_box = ctk.CTkFrame(container, fg_color="transparent")
        btn_box.pack(fill="x", side="bottom")

        if self.stats["generic"]["cnt"] > 0:
            # Option 1: Generic only
            btn_gen = ctk.CTkButton(
                btn_box,
                text=f"🗑️ ลบเฉพาะไฟล์ Generic ที่สแกนมา (คืนพื้นที่ {self.stats['generic']['fmt']})",
                font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
                fg_color="#d35400", hover_color="#b94a00", height=38, corner_radius=8,
                command=lambda: self._choose("generic")
            )
            btn_gen.pack(fill="x", pady=(0, 6))

        # Option 2: All
        btn_all = ctk.CTkButton(
            btn_box,
            text=f"💥 ล้างไฟล์ทั้งหมดใน output/ ({self.stats['total']['fmt']})",
            font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
            fg_color="#c0392b", hover_color="#962d22", height=38, corner_radius=8,
            command=lambda: self._choose("all")
        )
        btn_all.pack(fill="x", pady=(0, 6))

        # Cancel
        btn_cancel = ctk.CTkButton(
            btn_box,
            text="❌ ยกเลิก (ไม่ลบอะไรทั้งสิ้น)",
            font=ctk.CTkFont(family="Segoe UI", size=12),
            fg_color="#343746", hover_color="#424659", height=34, corner_radius=8,
            command=lambda: self._choose("cancel")
        )
        btn_cancel.pack(fill="x")

    def _choose(self, action: str):
        self.destroy()
        if self.on_action:
            self.on_action(action)


class InfiniteLayguApp(ctk.CTk):
    def __init__(self):
        super().__init__()
        self.title("InfiniteLaygu Extractor - Universal Game Asset & Cutscene Suite")
        self.geometry("1180x820")
        self.minsize(1050, 720)

        # Force High-DPI scaling check
        self.scaling = ctk.ScalingTracker.get_widget_scaling(self)
        
        self.cfg = load_config()
        self.game_root_var = ctk.StringVar(value=resolve_path(self.cfg.get("game_root", "")))
        self.output_dir_var = ctk.StringVar(value=resolve_path(self.cfg.get("output_dir", "output")))
        self.status_var = ctk.StringVar(value="Ready")
        self.is_running = False
        self.current_logger: Optional[ProgressLogger] = None
        self.stop_buttons: List[ctk.CTkButton] = []
        self.action_buttons: List[ctk.CTkButton] = []

        # Cutscene Player state
        self.catalog = CutsceneCatalog(self.output_dir_var.get(), ffmpeg_path=self.cfg.get("ffmpeg"))
        self.player_engine = CutscenePlayerEngine(self.output_dir_var.get(), ffmpeg_path=self.cfg.get("ffmpeg"))
        self.selected_cutscene: Optional[CutsceneMetadata] = None
        self.selected_lang_var = ctk.StringVar(value="orig")
        self.custom_audio_override: Optional[str] = None
        self.player_status_var = ctk.StringVar(value="Select a cutscene from the list to inspect and play")
        self.search_query_var = ctk.StringVar(value="")
        self.cat_filter_var = ctk.StringVar(value="All")

        # Performance & Pagination state (prevents multi-monitor dragging lag)
        self.filtered_videos: List[CutsceneMetadata] = []
        self.rendered_count: int = 0
        self.load_more_btn: Optional[ctk.CTkButton] = None
        self._search_timer = None

        # File Watcher state
        self._watcher_thread: Optional[threading.Thread] = None
        self._watcher_running = False
        self._watcher_watch_dir: Optional[str] = None
        self._watcher_seen: set = set()
        self.watcher_folder_var = ctk.StringVar(value="")
        self.watcher_status_var = ctk.StringVar(value="⏸️  ยังไม่ได้เริ่ม")
        self.watcher_count_var = ctk.StringVar(value="จับได้ 0 ไฟล์")

        self._build_ui()
        self._check_environment()
        self._init_player_catalog()

    def _build_ui(self):
        # 1. Top Header Banner
        header = ctk.CTkFrame(self, height=80, corner_radius=12, fg_color=("#1e2029", "#181920"))
        header.pack(fill="x", padx=16, pady=(14, 10))

        title_box = ctk.CTkFrame(header, fg_color="transparent")
        title_box.pack(side="left", padx=20, pady=10)

        title_lbl = ctk.CTkLabel(title_box, text="INFINITELAYGU EXTRACTOR", font=ctk.CTkFont(family="Segoe UI", size=20, weight="bold"))
        title_lbl.pack(anchor="w")

        sub_lbl = ctk.CTkLabel(title_box, text="Universal Game Asset Extractor, Media Inspector & Multilingual Syncer", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#8c909e")
        sub_lbl.pack(anchor="w")

        btn_box = ctk.CTkFrame(header, fg_color="transparent")
        btn_box.pack(side="right", padx=16, pady=14)

        purge_btn = ctk.CTkButton(btn_box, text="🗑️ Delete Extracted Assets (ลบทั้งหมด)", font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
                                  fg_color="#c0392b", hover_color="#962d22", height=36, corner_radius=8,
                                  command=self.purge_extracted_assets)
        purge_btn.pack(side="right", padx=6)

        open_btn = ctk.CTkButton(btn_box, text="📂 Open Output Folder", font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
                                 fg_color="#2b5c8f", hover_color="#1f4268", height=36, corner_radius=8,
                                 command=self.open_output_folder)
        open_btn.pack(side="right", padx=6)

        # 2. Main Tabview
        self.tabview = ctk.CTkTabview(self, corner_radius=12, fg_color=("#22242e", "#1c1d24"))
        self.tabview.pack(fill="both", expand=True, padx=16, pady=(0, 10))

        self.tab_dash = self.tabview.add(" 📊 Dashboard ")
        self.tab_play = self.tabview.add(" 🎬 Cutscene Player & Inspector ")
        self.tab_vids = self.tabview.add(" 📹 Video Extractor ")
        self.tab_mods = self.tabview.add(" 🧊 3D Models & Textures ")
        self.tab_audi = self.tabview.add(" 🎵 Audio & Voices ")
        self.tab_data = self.tabview.add(" 📦 Data Mining ")
        self.tab_watch = self.tabview.add(" 👁️ File Watcher ")

        self._build_dashboard_tab()
        self._build_player_tab()
        self._build_videos_tab()
        self._build_models_tab()
        self._build_audio_tab()
        self._build_datamine_tab()
        self._build_watcher_tab()
        self._build_hsr_tab(self.tabview.add(" HSR Cutscenes "))

        # 3. Bottom Console & Progress Bar
        bottom = ctk.CTkFrame(self, height=160, corner_radius=12, fg_color=("#1e2029", "#181920"))
        bottom.pack(fill="x", side="bottom", padx=16, pady=(0, 14))

        status_row = ctk.CTkFrame(bottom, fg_color="transparent")
        status_row.pack(fill="x", padx=16, pady=(8, 4))

        st_title = ctk.CTkLabel(status_row, text="Status:", font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"), text_color="#8c909e")
        st_title.pack(side="left")

        self.status_lbl = ctk.CTkLabel(status_row, textvariable=self.status_var, font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"), text_color="#2ecc71")
        self.status_lbl.pack(side="left", padx=8)

        self.btn_bottom_stop = ctk.CTkButton(
            status_row,
            text="⏹️ STOP EXTRACTION (หยุด)",
            font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"),
            width=185,
            height=26,
            fg_color="#343746",
            hover_color="#424659",
            corner_radius=6,
            command=self.stop_current_job,
            state="disabled"
        )
        self.btn_bottom_stop.pack(side="right", padx=(8, 0))
        self.stop_buttons.append(self.btn_bottom_stop)

        clear_btn = ctk.CTkButton(status_row, text="Clear Log", font=ctk.CTkFont(family="Segoe UI", size=11), width=75, height=24,
                                  fg_color="#2c2e38", hover_color="#383a47", corner_radius=6,
                                  command=self._clear_log)
        clear_btn.pack(side="right")

        self.progress_bar = ctk.CTkProgressBar(bottom, height=6, corner_radius=3, progress_color="#2ecc71")
        self.progress_bar.pack(fill="x", padx=16, pady=(0, 6))
        self.progress_bar.set(0)

        self.log_text = ctk.CTkTextbox(bottom, height=80, font=ctk.CTkFont(family="Consolas", size=11),
                                       fg_color="#121317", text_color="#e0e2ec", corner_radius=8)
        self.log_text.pack(fill="both", expand=True, padx=16, pady=(0, 8))

    # =========================================================================
    # TAB 1: DASHBOARD
    # =========================================================================
    def _build_dashboard_tab(self):
        p = self.tab_dash

        # Target Game Directory & Mode Card (Universal Game Support)
        game_card = ctk.CTkFrame(p, corner_radius=10, fg_color="#242631")
        game_card.pack(fill="x", padx=12, pady=(10, 6))

        game_title = ctk.CTkLabel(game_card, text="🎯 Target Game Client / Folder (รองรับทุกเกม & โฟลเดอร์ทั่วไป)",
                                 font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"))
        game_title.pack(anchor="w", padx=16, pady=(10, 4))

        game_row = ctk.CTkFrame(game_card, fg_color="transparent")
        game_row.pack(fill="x", padx=16, pady=(0, 10))

        game_entry = ctk.CTkEntry(game_row, textvariable=self.game_root_var, font=ctk.CTkFont(family="Segoe UI", size=12), height=34)
        game_entry.pack(side="left", fill="x", expand=True, padx=(0, 10))

        change_game_btn = ctk.CTkButton(game_row, text="🎮 Change Game...", font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
                                        fg_color="#16a085", hover_color="#117a65", width=140, height=34,
                                        command=self._browse_game_root)
        change_game_btn.pack(side="right")

        # Environment Status Card
        env_card = ctk.CTkFrame(p, corner_radius=10, fg_color="#242631")
        env_card.pack(fill="x", padx=12, pady=6)

        card_title = ctk.CTkLabel(env_card, text="Decoders & Engines Status", font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"))
        card_title.pack(anchor="w", padx=16, pady=(10, 4))

        self.lbl_game = ctk.CTkLabel(env_card, text="Game Directory: Checking...", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#8c909e", anchor="w")
        self.lbl_game.pack(fill="x", padx=16, pady=2)

        self.lbl_vfs = ctk.CTkLabel(env_card, text="Native VFS Core (CoreLib.dll): Checking...", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#8c909e", anchor="w")
        self.lbl_vfs.pack(fill="x", padx=16, pady=2)

        self.lbl_anime = ctk.CTkLabel(env_card, text="AnimeStudio Engine: Checking...", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#8c909e", anchor="w")
        self.lbl_anime.pack(fill="x", padx=16, pady=2)

        self.lbl_wwise = ctk.CTkLabel(env_card, text="Audio Tools (vgmstream & ffmpeg): Checking...", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#8c909e", anchor="w")
        self.lbl_wwise.pack(fill="x", padx=16, pady=(2, 10))

        # Output Destination Card
        dest_card = ctk.CTkFrame(p, corner_radius=10, fg_color="#242631")
        dest_card.pack(fill="x", padx=12, pady=6)

        dest_title = ctk.CTkLabel(dest_card, text="Extraction Destination Folder", font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"))
        dest_title.pack(anchor="w", padx=16, pady=(10, 4))

        dest_row = ctk.CTkFrame(dest_card, fg_color="transparent")
        dest_row.pack(fill="x", padx=16, pady=(0, 10))

        dest_entry = ctk.CTkEntry(dest_row, textvariable=self.output_dir_var, font=ctk.CTkFont(family="Segoe UI", size=12), height=34)
        dest_entry.pack(side="left", fill="x", expand=True, padx=(0, 10))

        purge_btn = ctk.CTkButton(dest_row, text="🗑️ Clear / Purge Extracted...", font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
                                  fg_color="#c0392b", hover_color="#962d22", width=180, height=34,
                                  command=self.purge_extracted_assets)
        purge_btn.pack(side="right", padx=(8, 0))

        browse_btn = ctk.CTkButton(dest_row, text="Browse...", font=ctk.CTkFont(family="Segoe UI", size=12), width=90, height=34,
                                   fg_color="#343746", hover_color="#424659",
                                   command=self._browse_output)
        browse_btn.pack(side="right")

        # Big All-in-One Button & STOP Button
        action_box = ctk.CTkFrame(p, fg_color="transparent")
        action_box.pack(fill="x", padx=12, pady=12)

        self.btn_all = ctk.CTkButton(action_box, text="⚡ EXTRACT EVERYTHING (ALL-IN-ONE)",
                                font=ctk.CTkFont(family="Segoe UI", size=15, weight="bold"),
                                fg_color="#27ae60", hover_color="#219150", height=46, corner_radius=10,
                                command=self.start_extract_all)
        self.btn_all.pack(side="left", fill="x", expand=True, padx=(0, 10))
        self.action_buttons.append(self.btn_all)

        self.btn_dash_stop = ctk.CTkButton(action_box, text="⏹️ STOP (หยุดการสกัด)",
                                           font=ctk.CTkFont(family="Segoe UI", size=14, weight="bold"),
                                           fg_color="#343746", hover_color="#424659", height=46, width=190, corner_radius=10,
                                           command=self.stop_current_job,
                                           state="disabled")
        self.btn_dash_stop.pack(side="right")
        self.stop_buttons.append(self.btn_dash_stop)

    # =========================================================================
    # TAB 2: CUTSCENE PLAYER & ASSET INSPECTOR
    # =========================================================================
    # =========================================================================
    # TAB 2: CUTSCENE PLAYER & ASSET INSPECTOR — HSR cutscene gallery
    # =========================================================================

    # Local palette: deep-navy surfaces so cutscene frames stay the brightest
    # element; muted gold is reserved for selection and the primary action.
    HSR_BG = "#0B0E14"
    HSR_CARD = "#12161F"
    HSR_CARD_HOVER = "#1A2029"
    HSR_BORDER = "#232A36"
    HSR_GOLD = "#D4B570"
    HSR_TEXT = "#E8E6E3"
    HSR_MUTED = "#8E9AAB"
    HSR_OK = "#7BD8A6"
    HSR_WARN = "#E0B060"
    HSR_DANGER = "#E37B7B"

    def _build_hsr_tab(self, tab):
        self.hsr_items = []
        self.hsr_filtered = []
        self.hsr_query = ctk.StringVar()
        self.hsr_category = ctk.StringVar(value="All")
        self.hsr_status_filter = ctk.StringVar(value="Any status")
        self.hsr_update = ctk.StringVar(value="All")
        self.hsr_baseline = None
        self.hsr_status = ctk.StringVar(value="Scan your HSR installation to index local videos.")
        self.hsr_counts = ctk.StringVar(value="")
        self.hsr_resolver = HsrKeyResolver()
        self.hsr_validation = {}
        self.hsr_selected_rel = None
        self.hsr_export_errors: Dict[str, str] = {}
        self._thumb_images: Dict[str, ImageTk.PhotoImage] = {}
        self._thumb_queue: "queue.Queue[tuple]" = queue.Queue()
        self._thumb_inflight: set = set()
        self._probe_cache: Dict[str, dict] = {}
        self._probe_queue: "queue.Queue[tuple]" = queue.Queue()
        self._probe_inflight: set = set()
        self._probe_new = 0
        self._gallery_slots: Dict[int, object] = {}
        self._slot_by_rel: Dict[str, int] = {}
        self._gallery_render_pending = False
        self._detail_photo = None
        self._shutting_down = False

        self._start_hsr_workers()

        # ---- toolbar ----
        controls = ctk.CTkFrame(tab, fg_color="transparent")
        controls.pack(fill="x", padx=8, pady=(8, 4))
        ctk.CTkButton(controls, text="Scan HSR folder", width=130,
                      command=self._scan_hsr_folder).pack(side="left", padx=(0, 8))
        self.hsr_search_entry = ctk.CTkEntry(controls, textvariable=self.hsr_query,
                                             placeholder_text="Search filename or path")
        self.hsr_search_entry.pack(side="left", fill="x", expand=True, padx=(0, 8))
        ctk.CTkOptionMenu(controls, width=110, values=["All", "Cutscene", "Guide", "Other video"],
                          variable=self.hsr_category,
                          command=lambda _: self._apply_hsr_filters()).pack(side="left", padx=(0, 8))
        ctk.CTkOptionMenu(controls, width=170,
                          values=["Any status", "Ready to Export", "Exported", "Missing Key",
                                  "Invalid Key", "Unsupported Format", "Decode Failed"],
                          variable=self.hsr_status_filter,
                          command=lambda _: self._apply_hsr_filters()).pack(side="left", padx=(0, 8))
        ctk.CTkOptionMenu(controls, width=118, values=["All", "New", "Changed", "Unchanged"],
                          variable=self.hsr_update,
                          command=lambda _: self._apply_hsr_filters()).pack(side="left")
        ctk.CTkButton(controls, text="Save update baseline", width=150,
                      command=self._save_hsr_baseline).pack(side="left", padx=(8, 0))
        ctk.CTkButton(controls, text="Import keys…", width=110,
                      command=self._import_hsr_keys).pack(side="left", padx=(8, 0))
        ctk.CTkButton(controls, text="Key report", width=96,
                      command=self._write_hsr_missing_report).pack(side="left", padx=(8, 0))

        counter = ctk.CTkLabel(tab, textvariable=self.hsr_counts, anchor="w",
                               font=ctk.CTkFont(family="Segoe UI", size=12),
                               text_color="#8E9AAB")
        counter.pack(fill="x", padx=12)

        # ---- content: gallery (left) + detail panel (right) ----
        content = ctk.CTkFrame(tab, fg_color="transparent")
        content.pack(fill="both", expand=True, padx=8, pady=(4, 6))
        content.grid_columnconfigure(0, weight=1)
        content.grid_rowconfigure(0, weight=1)

        gallery_host = ctk.CTkFrame(content, fg_color=self.HSR_BG, corner_radius=10)
        gallery_host.grid(row=0, column=0, sticky="nsew")
        self.hsr_canvas = tk.Canvas(gallery_host, bg=self.HSR_BG, highlightthickness=0, bd=0)
        self.hsr_scroll = ttk.Scrollbar(gallery_host, orient="vertical",
                                        command=self.hsr_canvas.yview)
        self.hsr_canvas.configure(yscrollcommand=self._gallery_yview_changed)
        self.hsr_scroll.pack(side="right", fill="y")
        self.hsr_canvas.pack(side="left", fill="both", expand=True)
        self.hsr_canvas.bind("<Configure>", lambda _e: self._render_gallery(reset=True))
        self.hsr_canvas.bind("<Up>", lambda _e: self._move_hsr_selection(-self._gallery_columns()))
        self.hsr_canvas.bind("<Down>", lambda _e: self._move_hsr_selection(self._gallery_columns()))
        self.hsr_canvas.bind("<Left>", lambda _e: self._move_hsr_selection(-1))
        self.hsr_canvas.bind("<Right>", lambda _e: self._move_hsr_selection(1))
        self.hsr_canvas.bind("<Return>", lambda _e: self._preview_hsr_video())
        self.hsr_canvas.bind("<space>", lambda _e: self._preview_hsr_video())

        detail = ctk.CTkFrame(content, fg_color=self.HSR_CARD, corner_radius=10, width=330)
        detail.grid(row=0, column=1, sticky="nsw", padx=(10, 0), pady=0)
        detail.grid_propagate(False)
        detail.grid_columnconfigure(0, weight=1)
        self.hsr_detail = detail

        self.hsr_detail_preview = ctk.CTkLabel(detail, text="", height=186,
                                               fg_color=self.HSR_BG, corner_radius=8)
        self.hsr_detail_preview.grid(row=0, column=0, sticky="ew", padx=12, pady=(12, 8))
        self.hsr_detail_name = ctk.CTkLabel(detail, text="Select a cutscene",
                                            font=ctk.CTkFont(family="Segoe UI", size=14, weight="bold"),
                                            text_color=self.HSR_TEXT, wraplength=300, justify="left")
        self.hsr_detail_name.grid(row=1, column=0, sticky="ew", padx=12)
        self.hsr_detail_status = ctk.CTkLabel(detail, text="",
                                              font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
                                              justify="left", anchor="w")
        self.hsr_detail_status.grid(row=2, column=0, sticky="ew", padx=12, pady=(6, 0))

        detail_buttons = ctk.CTkFrame(detail, fg_color="transparent")
        detail_buttons.grid(row=3, column=0, sticky="ew", padx=12, pady=(10, 4))
        self.hsr_play_button = ctk.CTkButton(detail_buttons, text="▶  Play", height=36,
                                             fg_color=self.HSR_GOLD, hover_color="#E3C684",
                                             text_color="#14161B",
                                             font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
                                             command=self._preview_hsr_video)
        self.hsr_play_button.pack(side="left", fill="x", expand=True)
        ctk.CTkButton(detail_buttons, text="Export", height=36, width=90,
                      fg_color="#1E2531", hover_color="#2A3341",
                      border_width=1, border_color=self.HSR_BORDER,
                      command=lambda: self._export_hsr_selection(self._selected_hsr_items())
                      ).pack(side="left", padx=(8, 0))
        self.hsr_detail_info = ctk.CTkLabel(detail, text="",
                                            font=ctk.CTkFont(family="Segoe UI", size=12),
                                            text_color=self.HSR_MUTED, wraplength=300, justify="left",
                                            anchor="nw")
        self.hsr_detail_info.grid(row=4, column=0, sticky="new", padx=12, pady=(10, 0))
        self.hsr_detail_error = ctk.CTkLabel(detail, text="",
                                             font=ctk.CTkFont(family="Segoe UI", size=12),
                                             text_color=self.HSR_DANGER, wraplength=300, justify="left")
        self.hsr_detail_error.grid(row=5, column=0, sticky="ew", padx=12, pady=(8, 0))
        ctk.CTkButton(detail, text="Probe media info", height=30,
                      fg_color="transparent", hover_color=self.HSR_CARD_HOVER,
                      border_width=1, border_color=self.HSR_BORDER, text_color=self.HSR_MUTED,
                      command=self._probe_hsr_selection).grid(row=6, column=0, sticky="ew",
                                                              padx=12, pady=(8, 12))
        self._show_hsr_detail()

        self.hsr_query.trace_add("write", lambda *_: self._apply_hsr_filters())
        self._apply_hsr_filters()

    # ---- gallery data ----

    @staticmethod
    def _hsr_video_id(item):
        entry = item.video_config_entry
        if entry and entry.get("video_id") is not None:
            return str(entry["video_id"])
        return ""

    def _hsr_status_info(self, item, output):
        """(label, color, code) from validation records + the key resolver."""
        relative = item.relative.as_posix()
        if relative in self.hsr_export_errors:
            detail = self.hsr_export_errors[relative]
            if "key" in detail.lower():
                return "Invalid Key", self.HSR_DANGER, "invalid_key"
            return "Decode Failed", self.HSR_DANGER, "decode_failed"
        if item.source.suffix.lower() != ".usm":
            if item.is_export_current(output):
                return "Exported", self.HSR_OK, "exported"
            return "Source only", self.HSR_MUTED, "source_only"
        stat = item.source.stat()
        record = self.hsr_validation.get(record_key(relative, stat.st_size, stat.st_mtime_ns))
        if item.is_export_current(output):
            if record is not None and not record.get("ok"):
                return "Decode Failed", self.HSR_DANGER, "decode_failed"
            if record is None:
                return "Exported (unvalidated)", self.HSR_WARN, "exported"
            return "Exported", self.HSR_OK, "exported"
        resolution = self.hsr_resolver.resolve(str(item.source))
        if resolution.encryption == "videoaes":
            has_verified_aes = any(c.kind == "aes" and c.validated is not False
                                   for c in resolution.candidates)
            if has_verified_aes:
                return "Ready to Export", self.HSR_GOLD, "ready"
            return "Missing Key", self.HSR_MUTED, "missing_key"
        if resolution.encryption == "unknown":
            return "Unsupported Format", self.HSR_WARN, "unsupported"
        if any(c.kind == "legacy" for c in resolution.candidates):
            return "Ready to Export", self.HSR_GOLD, "ready"
        return "Missing Key", self.HSR_MUTED, "missing_key"

    def _apply_hsr_filters(self):
        query = self.hsr_query.get().strip().casefold()
        category = self.hsr_category.get()
        status_filter = self.hsr_status_filter.get()
        update_filter = self.hsr_update.get()
        output = Path(self.output_dir_var.get())
        self.hsr_filtered = []
        for item in self.hsr_items:
            relative = item.relative.as_posix()
            if query and query not in relative.casefold():
                continue
            if category != "All" and item.category != category:
                continue
            if status_filter != "Any status":
                _, _, code = self._hsr_status_info(item, output)
                if _HSR_FILTER_CODES.get(status_filter) != code:
                    continue
            if update_filter != "All":
                if not self.hsr_baseline:
                    continue
                state = item.baseline_state(self.hsr_baseline, output) or "Unchanged"
                if state != update_filter:
                    continue
            self.hsr_filtered.append(item)

        kept = self.hsr_selected_rel
        if kept is not None and not any(i.relative.as_posix() == kept for i in self.hsr_filtered):
            self.hsr_selected_rel = None
            self._show_hsr_detail()
        self._render_gallery(reset=True)
        self._update_hsr_counts()

    def _update_hsr_counts(self):
        cached = len(self._thumb_images)
        text = f"Showing {len(self.hsr_filtered):,} of {len(self.hsr_items):,} cutscenes"
        if self.hsr_baseline:
            text += "  ·  update baseline active"
        if cached:
            text += f"  ·  {cached} thumbnails cached"
        self.hsr_counts.set(text)

    def _selected_hsr_items(self):
        if self.hsr_selected_rel is None:
            return []
        for item in self.hsr_filtered:
            if item.relative.as_posix() == self.hsr_selected_rel:
                return [item]
        for item in self.hsr_items:
            if item.relative.as_posix() == self.hsr_selected_rel:
                return [item]
        return []

    def _selected_hsr_item(self):
        items = self._selected_hsr_items()
        return items[0] if items else None

    # ---- gallery rendering (virtualized: widgets only for visible cards) ----

    def _gallery_columns(self):
        width = max(self.hsr_canvas.winfo_width(), 200)
        return max(1, (width - 20) // 258)

    def _gallery_geometry(self):
        columns = self._gallery_columns()
        width = max(self.hsr_canvas.winfo_width(), 200)
        card_w = (width - 20 - (columns - 1) * 12) // columns
        card_h = int(card_w * 9 / 16) + 62
        return columns, max(card_w, 180), card_h

    def _gallery_yview_changed(self, first, last):
        if self.hsr_scroll.winfo_exists():
            self.hsr_scroll.set(first, last)
        if not self._gallery_render_pending:
            self._gallery_render_pending = True
            self.after(30, self._render_visible_cards)

    def _render_gallery(self, reset=False):
        if reset:
            for frame, window_id in list(self._gallery_slots.values()):
                try:
                    self.hsr_canvas.delete(window_id)
                    frame.destroy()
                except tk.TclError:
                    pass
            self._gallery_slots.clear()
            self._slot_by_rel.clear()
        total = len(self.hsr_filtered)
        columns, card_w, card_h = self._gallery_geometry()
        # Card-sized copies of thumbnails are cached; drop them when the card
        # geometry changes so every card re-loads at the new size.
        new_size = (card_w, card_h - 62)
        if getattr(self, "_thumb_display_size", None) != new_size:
            self._thumb_images.clear()
            self._thumb_display_size = new_size
        rows = max(1, -(-total // columns))
        self.hsr_canvas.configure(scrollregion=(0, 0, 0, rows * card_h + 16))
        self._render_visible_cards(force=True)
        self._update_hsr_counts()

    def _render_visible_cards(self, force=False):
        self._gallery_render_pending = False
        total = len(self.hsr_filtered)
        columns, card_w, card_h = self._gallery_geometry()
        top, bottom = self.hsr_canvas.yview()
        first_row = int(top * max(1, -(-total // columns)))
        visible_rows = max(1, int((bottom - top) * max(1, -(-total // columns))) + 1)
        first_slot = max(0, (first_row - 1) * columns)
        last_slot = min(total, (first_row + visible_rows + 1) * columns)

        # Drop widgets outside the window (keeps memory flat while scrolling).
        for slot in list(self._gallery_slots):
            if slot < first_slot or slot >= last_slot:
                frame, window_id = self._gallery_slots.pop(slot)
                try:
                    self.hsr_canvas.delete(window_id)
                    frame.destroy()
                except tk.TclError:
                    pass

        for slot in range(first_slot, last_slot):
            if slot in self._gallery_slots:
                continue
            self._create_gallery_card(slot, card_w, card_h)

    def _create_gallery_card(self, slot, card_w, card_h):
        item = self.hsr_filtered[slot]
        relative = item.relative.as_posix()
        self._slot_by_rel[relative] = slot
        output = Path(self.output_dir_var.get())
        status_text, status_color, _status_code = self._hsr_status_info(item, output)
        if relative in self.hsr_export_errors:
            status_text = "Export failed"
            status_color = self.HSR_DANGER
        selected = relative == self.hsr_selected_rel

        frame = tk.Frame(self.hsr_canvas, bg=self.HSR_CARD,
                         highlightthickness=2 if selected else 1,
                         highlightbackground=self.HSR_GOLD if selected else self.HSR_BORDER,
                         highlightcolor=self.HSR_GOLD, cursor="hand2")
        image_h = card_h - 62
        key = thumb_key(relative, item.source.stat().st_size, item.source.stat().st_mtime_ns)
        photo = self._thumb_images.get(key)
        if photo is not None:
            image_label = tk.Label(frame, image=photo, bg="#000000")
        else:
            image_label = tk.Label(frame, text="✷", fg="#3A4658", bg="#070B11",
                                   font=("Segoe UI", max(18, image_h // 3)))
            self._enqueue_thumbnail(item, key)
        image_label.pack(fill="x")
        name_label = tk.Label(frame, text=item.relative.name, bg=self.HSR_CARD,
                              fg=self.HSR_TEXT, anchor="w", font=("Segoe UI", 10, "bold"))
        name_label.pack(fill="x", padx=8, pady=(4, 0))
        meta_probe = self._probe_cache.get(probe_cache_key(relative, item.source.stat().st_size,
                                                           item.source.stat().st_mtime_ns))
        duration = format_duration(meta_probe.get("duration") if meta_probe else None)
        meta_label = tk.Label(frame, text=f"{item.category}  ·  {duration}", bg=self.HSR_CARD,
                              fg=self.HSR_MUTED, anchor="w", font=("Segoe UI", 9))
        meta_label.pack(fill="x", padx=8)
        status_label = tk.Label(frame, text=status_text, bg=self.HSR_CARD,
                                fg=status_color, anchor="w", font=("Segoe UI", 9))
        status_label.pack(fill="x", padx=8, pady=(0, 4))

        window_id = self.hsr_canvas.create_window(0, 0, window=frame, width=card_w,
                                                  height=card_h, anchor="nw", tags=f"slot{slot}")
        x = (slot % self._gallery_columns()) * (card_w + 12) + 10
        y = (slot // self._gallery_columns()) * card_h + 8
        self.hsr_canvas.coords(window_id, x, y)
        self._gallery_slots[slot] = (frame, window_id)

        for widget in (frame, image_label, name_label, meta_label, status_label):
            widget.bind("<Button-1>", lambda _e, rel=relative: self._select_hsr_card(rel, True))
            widget.bind("<Double-Button-1>", lambda _e, rel=relative: self._play_hsr_card(rel))
            widget.bind("<Enter>", lambda _e, f=frame: self._hover_card(f))
            widget.bind("<Leave>", lambda _e, f=frame: self._unhover_card(f))
            widget.bind("<MouseWheel>", lambda e: self.hsr_canvas.yview_scroll(int(-e.delta / 120), "units"))
        if photo is None:
            self._refresh_card_when_thumb_ready(item, key, frame, image_label)
        if meta_probe is None and item.is_export_current(output):
            self._enqueue_probe(item)

    def _hover_card(self, frame):
        if frame.cget("highlightbackground") != self.HSR_GOLD:
            frame.configure(bg=self.HSR_CARD_HOVER)
            for child in frame.winfo_children():
                try:
                    child.configure(bg=self.HSR_CARD_HOVER)
                except tk.TclError:
                    pass

    def _unhover_card(self, frame):
        if frame.cget("highlightbackground") != self.HSR_GOLD:
            frame.configure(bg=self.HSR_CARD)
            for child in frame.winfo_children():
                try:
                    child.configure(bg=self.HSR_CARD)
                except tk.TclError:
                    pass

    def _refresh_card_when_thumb_ready(self, item, key, frame, image_label):
        def poll():
            if self._shutting_down or not frame.winfo_exists():
                return
            photo = self._thumb_images.get(key)
            if photo is not None:
                try:
                    image_label.configure(image=photo, text="", bg="#000000")
                except tk.TclError:
                    pass
            else:
                self.after(400, poll)
        self.after(400, poll)

    def _select_hsr_card(self, relative, focus=False):
        if self.hsr_selected_rel == relative:
            self._show_hsr_detail()
            return
        previous = self._slot_by_rel.get(self.hsr_selected_rel)
        self.hsr_selected_rel = relative
        if previous is not None and previous in self._gallery_slots:
            frame, _ = self._gallery_slots[previous]
            self._restyle_card(frame, selected=False)
        slot = self._slot_by_rel.get(relative)
        if slot is not None and slot in self._gallery_slots:
            frame, _ = self._gallery_slots[slot]
            self._restyle_card(frame, selected=True)
            self._scroll_slot_into_view(slot)
        if focus:
            self.hsr_canvas.focus_set()
        self._show_hsr_detail()

    def _restyle_card(self, frame, selected):
        try:
            frame.configure(highlightthickness=2 if selected else 1,
                            highlightbackground=self.HSR_GOLD if selected else self.HSR_BORDER,
                            bg=self.HSR_CARD)
            for child in frame.winfo_children():
                child.configure(bg=self.HSR_CARD)
        except tk.TclError:
            pass

    def _scroll_slot_into_view(self, slot):
        columns, card_h = self._gallery_geometry()[0], self._gallery_geometry()[2]
        rows = max(1, -(-len(self.hsr_filtered) // columns))
        row = slot // columns
        top, bottom = self.hsr_canvas.yview()
        visible_rows = max(1, int((bottom - top) * rows))
        if row < int(top * rows):
            self.hsr_canvas.yview_moveto(max(0.0, (row - 0.5) / rows))
        elif row >= int(top * rows) + visible_rows:
            self.hsr_canvas.yview_moveto(min(1.0, (row + 1.5 - visible_rows) / rows))

    def _move_hsr_selection(self, delta):
        if not self.hsr_filtered:
            return
        current = 0
        if self.hsr_selected_rel is not None:
            current = self._slot_by_rel.get(self.hsr_selected_rel, 0)
        new_index = min(len(self.hsr_filtered) - 1, max(0, current + delta))
        relative = self.hsr_filtered[new_index].relative.as_posix()
        self._select_hsr_card(relative, focus=True)

    def _play_hsr_card(self, relative):
        self._select_hsr_card(relative)
        self._preview_hsr_video()

    # ---- thumbnails ----

    def _enqueue_thumbnail(self, item, key):
        if key in self._thumb_inflight:
            return
        output = Path(self.output_dir_var.get())
        if not item.is_export_current(output):
            return  # no converted MP4 → no frame exists yet; placeholder stays
        mp4 = output / "videos" / "hsr" / item.exported_path
        out = thumb_path(output, key)
        if out.is_file() and out.stat().st_size > 0:
            self._load_thumb_image(key)
            return
        self._thumb_inflight.add(key)
        self._thumb_queue.put((str(mp4), str(out), key))

    def _load_thumb_image(self, key):
        output = Path(self.output_dir_var.get())
        path = thumb_path(output, key)
        if not path.is_file():
            return False
        try:
            with Image.open(path) as image:
                width, height = getattr(self, "_thumb_display_size", (240, 135))
                scaled = image.resize((max(2, width), max(2, height)), Image.LANCZOS)
                photo = ImageTk.PhotoImage(scaled)
        except OSError:
            return False
        self._thumb_images[key] = photo
        while len(self._thumb_images) > 400:
            self._thumb_images.pop(next(iter(self._thumb_images)))
        return True

    def _thumb_worker(self):
        while True:
            mp4, out, key = self._thumb_queue.get()
            ok = ensure_thumbnail(self.cfg.get("ffmpeg", "ffmpeg"), Path(mp4), Path(out))
            if not ok:
                self._thumb_inflight.discard(key)
                continue
            self.after(0, self._on_thumb_ready, key)

    def _on_thumb_ready(self, key):
        self._thumb_inflight.discard(key)
        if not self._load_thumb_image(key):
            return
        slot = self._slot_by_rel.get(self._rel_for_thumb_key(key))
        if slot is not None and slot in self._gallery_slots:
            frame, _ = self._gallery_slots[slot]
            children = frame.winfo_children()
            if children and isinstance(children[0], tk.Label):
                try:
                    children[0].configure(image=self._thumb_images[key], text="", bg="#000000")
                except tk.TclError:
                    pass
        self._update_hsr_counts()

    def _rel_for_thumb_key(self, key):
        for item in self.hsr_filtered + self.hsr_items:
            relative = item.relative.as_posix()
            if thumb_key(relative, item.source.stat().st_size, item.source.stat().st_mtime_ns) == key:
                return relative
        return None

    def _start_hsr_workers(self):
        threading.Thread(target=self._thumb_worker, daemon=True).start()
        threading.Thread(target=self._probe_worker, daemon=True).start()

    # ---- probe metadata ----

    def _enqueue_probe(self, item):
        output = Path(self.output_dir_var.get())
        key = probe_cache_key(item.relative.as_posix(), item.source.stat().st_size,
                              item.source.stat().st_mtime_ns)
        if key in self._probe_cache or key in self._probe_inflight:
            return
        mp4 = output / "videos" / "hsr" / item.exported_path
        if not mp4.is_file():
            return
        self._probe_inflight.add(key)
        self._probe_queue.put((str(mp4), key, item.relative.as_posix(),
                               item.source.stat().st_size, item.source.stat().st_mtime_ns))

    def _probe_worker(self):
        ffprobe = resolve_path(self.cfg.get("ffprobe", "")) or "ffprobe"
        output = Path(self.output_dir_var.get())
        while True:
            mp4, key, relative, size, mtime = self._probe_queue.get()
            entry = probe_media(ffprobe, Path(mp4))
            self.after(0, self._on_probe_ready, key, relative, size, mtime, entry)

    def _on_probe_ready(self, key, relative, size, mtime, entry):
        self._probe_inflight.discard(key)
        if entry is not None:
            self._probe_cache[key] = entry
            self._probe_new += 1
            if self._probe_new % 12 == 0:
                save_probe_cache(Path(self.output_dir_var.get()), self._probe_cache)
            slot = self._slot_by_rel.get(relative)
            if slot is not None and slot in self._gallery_slots:
                frame, _ = self._gallery_slots[slot]
                children = frame.winfo_children()
                if len(children) >= 3:
                    try:
                        duration = format_duration(entry.get("duration"))
                        children[2].configure(text=f"{children[2].cget('text').split('  ·  ')[0]}  ·  {duration}")
                    except (tk.TclError, IndexError):
                        pass
        if self.hsr_selected_rel == relative:
            self._show_hsr_detail()

    # ---- detail panel ----

    def _placeholder_photo(self):
        if getattr(self, "_hsr_placeholder_image", None) is None:
            image = Image.new("RGB", (306, 172), "#070B11")
            self._hsr_placeholder_image = ctk.CTkImage(light_image=image, size=(306, 172))
        return self._hsr_placeholder_image

    def _show_hsr_detail(self):
        detail = getattr(self, "hsr_detail", None)
        if detail is None:
            return
        item = self._selected_hsr_item()
        output = Path(self.output_dir_var.get())
        if item is None:
            # Build a valid image BEFORE reconfiguring the label: a dangling
            # image option raises "image does not exist" in customtkinter.
            placeholder = self._placeholder_photo()
            self.hsr_detail_preview.configure(image=placeholder, text="✷")
            self._detail_photo = placeholder
            self.hsr_detail_name.configure(text="Select a cutscene")
            self.hsr_detail_status.configure(text="Nothing selected", text_color=self.HSR_MUTED)
            self.hsr_detail_info.configure(text="Pick a card in the gallery to see its details,\n"
                                                "or search and filter the library above.")
            self.hsr_detail_error.configure(text="")
            self.hsr_play_button.configure(state="disabled")
            return
        relative = item.relative.as_posix()
        status_text, status_color, _status_code = self._hsr_status_info(item, output)
        if relative in self.hsr_export_errors:
            status_text = "Export failed"
            status_color = self.HSR_DANGER

        key = thumb_key(relative, item.source.stat().st_size, item.source.stat().st_mtime_ns)
        thumb_file = thumb_path(output, key)
        self._detail_photo = None
        if thumb_file.is_file():
            try:
                with Image.open(thumb_file) as image:
                    scaled = image.copy()
                    scaled.thumbnail((306, 186))
                    # CTkLabel requires CTkImage (plain PhotoImage breaks on
                    # HighDPI scaling and gets garbage-collected mid-update).
                    self._detail_photo = ctk.CTkImage(light_image=scaled,
                                                      size=scaled.size)
            except OSError:
                self._detail_photo = None
        if self._detail_photo is not None:
            self.hsr_detail_preview.configure(image=self._detail_photo, text="", fg_color=self.HSR_BG)
        else:
            self.hsr_detail_preview.configure(image=None, text="✷\nno frame yet",
                                              fg_color="#070B11", text_color="#3A4658")

        self.hsr_detail_name.configure(text=relative)
        self.hsr_detail_status.configure(text=status_text, text_color=status_color)

        probe = self._probe_cache.get(probe_cache_key(relative, item.source.stat().st_size,
                                                      item.source.stat().st_mtime_ns))
        lines = [f"Category: {item.category}"]
        if item.source.suffix.lower() == ".usm":
            lines.append(f"Key source: {self.hsr_resolver.resolve(str(item.source)).provenance()}")
        video_id = self._hsr_video_id(item)
        if video_id:
            lines.append(f"Video ID: {video_id}")
        caption = (item.video_config_entry or {}).get("caption_path")
        if caption:
            lines.append(f"Captions: {caption}")
        if probe:
            lines.append(f"Duration: {format_duration(probe.get('duration'))}")
            video = probe.get("video") or {}
            if video.get("width"):
                lines.append(f"Video: {video.get('codec')} {video.get('width')}×{video.get('height')}")
            languages = probe.get("audio_languages")
            if languages:
                lines.append(f"Audio: {', '.join(languages)}")
        else:
            lines.append("Media info: not probed yet")
        size_mb = item.source.stat().st_size / (1024 * 1024)
        lines.append(f"Source: {size_mb:.1f} MB  ·  {item.source.suffix}")
        self.hsr_detail_info.configure(text="\n".join(lines))

        error = self.hsr_export_errors.get(relative)
        self.hsr_detail_error.configure(text=f"Last export error: {error}" if error else "")

        playable = item.is_export_current(output) or item.source.suffix.lower() != ".usm"
        self.hsr_play_button.configure(state="normal" if playable else "disabled")

    def _probe_hsr_selection(self, silent=False):
        item = self._selected_hsr_item()
        if item is None:
            if not silent:
                messagebox.showinfo("HSR Probe", "Select one cutscene first.")
            return
        output = Path(self.output_dir_var.get())
        if item.is_export_current(output):
            target = output / "videos" / "hsr" / item.exported_path
        elif item.source.suffix.lower() == ".usm":
            if not silent:
                messagebox.showinfo("HSR Probe",
                                    "Export this video first; probing works on the converted MP4.")
            return
        else:
            target = item.source
        ffprobe = resolve_path(self.cfg.get("ffprobe", "")) or "ffprobe"
        key = probe_cache_key(item.relative.as_posix(), item.source.stat().st_size,
                              item.source.stat().st_mtime_ns)

        def probe(logger):
            entry = probe_media(ffprobe, target)
            if entry is None:
                raise ValueError("ffprobe could not read the file.")
            self._probe_cache[key] = entry
            save_probe_cache(Path(self.output_dir_var.get()), self._probe_cache)
            return entry

        def done(entry):
            self._show_hsr_detail()
            summary = []
            duration = format_duration(entry.get("duration"))
            video = entry.get("video") or {}
            if video.get("width"):
                summary.append(f"{video.get('codec')} {video.get('width')}×{video.get('height')}")
            summary.append(f"duration {duration}")
            if entry.get("audio_languages"):
                summary.append("audio " + ", ".join(entry["audio_languages"]))
            self.hsr_status.set(f"{item.relative.name}: " + " · ".join(summary))

        self._run_job(probe, on_success=done, refresh_catalog=False)

    # ---- scan / preview / export ----

    _HSR_FILTER_CODES = {
        "Ready to Export": "ready",
        "Exported": "exported",
        "Missing Key": "missing_key",
        "Invalid Key": "invalid_key",
        "Unsupported Format": "unsupported",
        "Decode Failed": "decode_failed",
        "Source only": "source_only",
    }

    def _import_hsr_keys(self):
        path = filedialog.askopenfilename(
            title="Import a verified key mapping file (JSON)",
            filetypes=[("Key mappings (JSON)", "*.json"), ("All files", "*.*")])
        if not path:
            return
        try:
            summary = self.hsr_resolver.import_user_keys(path)
        except (OSError, ValueError) as error:
            messagebox.showerror("HSR Keys", f"Could not import key mappings:\n{error}")
            self.log(f"[HSR KEYS] Import failed: {error}")
            return
        self.log(f"[HSR KEYS] Imported {summary['accepted']} of {summary['offered']} entries "
                 f"(total stored: {summary['total_stored']}).")
        self._apply_hsr_filters()
        messagebox.showinfo(
            "HSR Keys",
            f"Imported {summary['accepted']} key mappings.\n\n"
            "Keys are used only after the export validation passes; provenance is "
            "recorded per file.")

    def _write_hsr_missing_report(self):
        if not self.hsr_items:
            messagebox.showinfo("HSR Key Report", "Scan a folder first.")
            return
        output = Path(self.output_dir_var.get())
        target = output / "hsr-missing-keys.csv"
        rows = 0
        with target.open("w", newline="", encoding="utf-8-sig") as handle:
            writer = csv.writer(handle)
            writer.writerow(["source", "status", "key_source", "detail"])
            for item in self.hsr_items:
                text, _color, code = self._hsr_status_info(item, output)
                if code in ("exported", "source_only"):
                    continue
                resolution = self.hsr_resolver.resolve(str(item.source))
                rows += 1
                writer.writerow([item.relative.as_posix(), text,
                                 resolution.provenance(),
                                 self.hsr_export_errors.get(item.relative.as_posix(), "")])
        self.log(f"[HSR KEYS] Wrote {rows} unresolved entries to {target}")
        messagebox.showinfo("HSR Key Report",
                            f"Wrote {rows} unresolved entries to\n{target}")

    def _export_hsr_ready(self):
        output = Path(self.output_dir_var.get())
        ready = [item for item in self.hsr_filtered
                 if self._hsr_status_info(item, output)[2] in ("ready", "decode_failed",
                                                               "invalid_key")]
        if not ready:
            messagebox.showinfo("HSR Export", "No items are ready to export in the current view.")
            return
        self._export_hsr_selection(ready)

    def _retry_hsr_failed(self):
        output = Path(self.output_dir_var.get())
        failed = [item for item in self.hsr_filtered
                  if self._hsr_status_info(item, output)[2] in ("decode_failed", "invalid_key")
                  or item.relative.as_posix() in self.hsr_export_errors]
        if not failed:
            messagebox.showinfo("HSR Retry", "No failed items in the current view.")
            return
        self._export_hsr_selection(failed)

    def _scan_hsr_folder(self):
        folder = filedialog.askdirectory(initialdir=self.game_root_var.get() or None)
        if not folder:
            return

        def scan(logger):
            items = scan_hsr_videos(Path(folder), logger)
            output = Path(self.output_dir_var.get())
            baseline = load_hsr_baseline(output)

            def show_items():
                self.hsr_items = items
                self.hsr_baseline = baseline
                self.hsr_selected_rel = None
                self.hsr_resolver.reload()
                self._probe_cache = load_probe_cache(output)
                self.hsr_validation = load_records(output)
                self.hsr_export_errors.clear()
                self._apply_hsr_filters()
                self._show_hsr_detail()
            self.after(0, show_items)

        self._run_job(scan, refresh_catalog=False)

    def _save_hsr_baseline(self):
        if not self.hsr_items:
            messagebox.showinfo("HSR Baseline", "Scan a folder before saving an update baseline.")
            return
        output = Path(self.output_dir_var.get())

        def snapshot(logger):
            save_hsr_baseline(self.hsr_items, output, logger)

        def done(_result):
            self.hsr_baseline = load_hsr_baseline(output)
            self._apply_hsr_filters()
        self._run_job(snapshot, on_success=done, refresh_catalog=False)

    def _preview_hsr_video(self):
        item = self._selected_hsr_item()
        if item is None:
            messagebox.showinfo("HSR Preview", "Select one cutscene first.")
            return
        output = Path(self.output_dir_var.get())
        if item.source.suffix.lower() != ".usm":
            self.player_engine.play_media(str(item.source))
        elif item.is_export_current(output):
            self.player_engine.play_media(str(output / "videos" / "hsr" / item.exported_path))
        else:
            self._export_hsr_selection([item], preview=True)

    def _export_hsr_selection(self, items, preview=False):
        if not items:
            messagebox.showinfo("HSR Export", "Scan a folder and select the videos to export.")
            return
        output = Path(self.output_dir_var.get())
        ffmpeg = resolve_path(self.cfg.get("ffmpeg", ""))
        vgmstream = resolve_path(self.cfg.get("vgmstream", ""))

        def export(logger):
            tee = HsrJobLogger(logger)
            try:
                _, _, failed, needs_key = export_hsr_videos(items, output, ffmpeg, vgmstream, tee)
                self.hsr_export_errors.update(tee.errors)
            finally:
                self.after(0, self._after_hsr_export, preview, items)
            if failed:
                raise RuntimeError(f"{failed} HSR video exports failed — see the red note "
                                   "on the affected cards and in the main log.")
            if needs_key:
                raise RuntimeError(
                    f"{needs_key} HSR videos need a runtime VideoAES key (originals saved to "
                    "output/videos/hsr_raw). Play each cutscene in-game with "
                    "tools/capture_video_key.py running, then export again.")

        self._run_job(export, refresh_catalog=False)

    def _after_hsr_export(self, preview, items):
        output = Path(self.output_dir_var.get())
        ffprobe = resolve_path(self.cfg.get("ffprobe", "")) or "ffprobe"
        records = load_records(output)
        for item in items:
            mp4 = output / "videos" / "hsr" / item.exported_path
            if mp4.is_file():
                stat = item.source.stat()
                record = probe_output(ffprobe, mp4)
                records[record_key(item.relative.as_posix(), stat.st_size, stat.st_mtime_ns)] = record
                if not record.get("ok"):
                    self.log(f"[HSR VALIDATION] {item.relative}: {record.get('error')}")
        save_records(output, records)
        self.hsr_validation = records
        self._apply_hsr_filters()
        self._show_hsr_detail()
        if preview and items:
            item = items[0]
            output = Path(self.output_dir_var.get())
            if item.is_export_current(output):
                self.player_engine.play_media(str(output / "videos" / "hsr" / item.exported_path))

    def _build_player_tab(self):
        p = self.tab_play

        container = ctk.CTkFrame(p, fg_color="transparent")
        container.pack(fill="both", expand=True, padx=8, pady=8)

        # ------------------ LEFT COLUMN: VIDEO BROWSER ------------------
        left_pane = ctk.CTkFrame(container, width=420, corner_radius=10, fg_color="#1e2029")
        left_pane.pack(side="left", fill="both", padx=(0, 8), pady=0)
        left_pane.pack_propagate(False)

        # Filter & Search Header
        filter_header = ctk.CTkFrame(left_pane, fg_color="transparent")
        filter_header.pack(fill="x", padx=10, pady=(10, 6))

        cat_lbl = ctk.CTkLabel(filter_header, text="Category Filter:", font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"), text_color="#8c909e")
        cat_lbl.pack(anchor="w", padx=2, pady=(0, 2))

        self.cat_menu = ctk.CTkOptionMenu(filter_header, values=["All"], variable=self.cat_filter_var,
                                          font=ctk.CTkFont(family="Segoe UI", size=11), height=28,
                                          fg_color="#2c2e38", button_color="#383a47",
                                          command=lambda _: self._update_video_list(reset_page=True))
        self.cat_menu.pack(fill="x", pady=(0, 6))

        # Search box with Import Button
        search_box = ctk.CTkFrame(filter_header, fg_color="transparent")
        search_box.pack(fill="x")

        search_entry = ctk.CTkEntry(search_box, textvariable=self.search_query_var, placeholder_text="🔍 Search video, character, quest...",
                                    font=ctk.CTkFont(family="Segoe UI", size=11), height=30)
        search_entry.pack(side="left", fill="x", expand=True, padx=(0, 6))
        self.search_query_var.trace_add("write", self._on_search_query_change)

        import_btn = ctk.CTkButton(search_box, text="📁 Import...", width=70, height=30,
                                   font=ctk.CTkFont(family="Segoe UI", size=11),
                                   fg_color="#2980b9", hover_color="#20638f",
                                   command=self._import_custom_video)
        import_btn.pack(side="right", padx=(0, 4))

        refresh_btn = ctk.CTkButton(search_box, text="🔄", width=30, height=30,
                                    fg_color="#2c2e38", hover_color="#383a47",
                                    command=self._reload_catalog)
        refresh_btn.pack(side="right")

        # Scrollable list of cutscenes (Paginated to prevent lag)
        self.video_list_frame = ctk.CTkScrollableFrame(left_pane, corner_radius=8, fg_color="#171820")
        self.video_list_frame.pack(fill="both", expand=True, padx=10, pady=(4, 10))

        # ------------------ RIGHT COLUMN: INSPECTOR & CONTROLS ------------------
        right_pane = ctk.CTkFrame(container, corner_radius=10, fg_color="#1e2029")
        right_pane.pack(side="right", fill="both", expand=True, padx=(0, 0), pady=0)

        # 1. Inspector Card ("ดึงข้อมูลว่าดึงอะไรมาใช้")
        self.insp_frame = ctk.CTkFrame(right_pane, corner_radius=10, fg_color="#242631")
        self.insp_frame.pack(fill="x", padx=12, pady=(12, 8))

        insp_header = ctk.CTkFrame(self.insp_frame, fg_color="transparent")
        insp_header.pack(fill="x", padx=14, pady=(12, 4))

        self.insp_title_lbl = ctk.CTkLabel(insp_header, text="Select a Cutscene to Inspect",
                                           font=ctk.CTkFont(family="Segoe UI", size=16, weight="bold"),
                                           anchor="w", text_color="#ffffff")
        self.insp_title_lbl.pack(side="left", fill="x", expand=True)

        self.insp_badge_lbl = ctk.CTkLabel(insp_header, text="Ready", font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"),
                                           fg_color="#34495e", corner_radius=6, padx=8, pady=3)
        self.insp_badge_lbl.pack(side="right")

        # Metadata grid
        grid_frame = ctk.CTkFrame(self.insp_frame, fg_color="transparent")
        grid_frame.pack(fill="x", padx=14, pady=(4, 12))

        # Row 1: VFS Path
        vfs_title = ctk.CTkLabel(grid_frame, text="Internal Game VFS:", font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"), text_color="#8c909e", width=140, anchor="w")
        vfs_title.grid(row=0, column=0, sticky="w", pady=2)
        self.lbl_meta_vfs = ctk.CTkLabel(grid_frame, text="-", font=ctk.CTkFont(family="Consolas", size=11), text_color="#3498db", anchor="w")
        self.lbl_meta_vfs.grid(row=0, column=1, sticky="w", pady=2)

        # Row 2: Character / Quest Tag
        tag_title = ctk.CTkLabel(grid_frame, text="Entity / Quest Tag:", font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"), text_color="#8c909e", width=140, anchor="w")
        tag_title.grid(row=1, column=0, sticky="w", pady=2)
        self.lbl_meta_tag = ctk.CTkLabel(grid_frame, text="-", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#f1c40f", anchor="w")
        self.lbl_meta_tag.grid(row=1, column=1, sticky="w", pady=2)

        # Row 3: Video Specs
        specs_title = ctk.CTkLabel(grid_frame, text="Resolution & Format:", font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"), text_color="#8c909e", width=140, anchor="w")
        specs_title.grid(row=2, column=0, sticky="w", pady=2)
        self.lbl_meta_specs = ctk.CTkLabel(grid_frame, text="-", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#e0e2ec", anchor="w")
        self.lbl_meta_specs.grid(row=2, column=1, sticky="w", pady=2)

        # Row 4: Native Audio Status
        audio_title = ctk.CTkLabel(grid_frame, text="Native Audio Track:", font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"), text_color="#8c909e", width=140, anchor="w")
        audio_title.grid(row=3, column=0, sticky="w", pady=2)
        self.lbl_meta_audio = ctk.CTkLabel(grid_frame, text="-", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#e67e22", anchor="w")
        self.lbl_meta_audio.grid(row=3, column=1, sticky="w", pady=2)

        # Row 5: Linked SoundBank
        bank_title = ctk.CTkLabel(grid_frame, text="Linked SoundBank:", font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"), text_color="#8c909e", width=140, anchor="w")
        bank_title.grid(row=4, column=0, sticky="w", pady=2)
        self.lbl_meta_bank = ctk.CTkLabel(grid_frame, text="-", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#9b59b6", anchor="w")
        self.lbl_meta_bank.grid(row=4, column=1, sticky="w", pady=2)

        # Summary text
        self.lbl_meta_summary = ctk.CTkLabel(self.insp_frame, text="Select any cutscene to examine asset dependencies and playback audio options.",
                                             font=ctk.CTkFont(family="Segoe UI", size=11), text_color="#8c909e", justify="left", wraplength=620, anchor="w")
        self.lbl_meta_summary.pack(fill="x", padx=14, pady=(0, 12))

        # 2. Audio Track & Language Selector Card (Strict, Honest, No Fake Mappings)
        self.lang_card = ctk.CTkFrame(right_pane, corner_radius=10, fg_color="#242631")
        self.lang_card.pack(fill="x", padx=12, pady=6)

        lang_header = ctk.CTkFrame(self.lang_card, fg_color="transparent")
        lang_header.pack(fill="x", padx=14, pady=(10, 4))

        self.lang_card_title = ctk.CTkLabel(lang_header, text="Audio Track Selection (เลือกแทร็กเสียง):",
                                           font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"))
        self.lang_card_title.pack(side="left")

        pick_custom_btn = ctk.CTkButton(lang_header, text="🎵 Custom Audio...", font=ctk.CTkFont(family="Segoe UI", size=11),
                                        width=110, height=26, fg_color="#34495e", hover_color="#2c3e50",
                                        command=self._choose_custom_audio)
        pick_custom_btn.pack(side="right")

        # Segmented Button - dynamically populated with ONLY available genuine tracks
        self.lang_seg = ctk.CTkSegmentedButton(self.lang_card,
                                              values=["🎬 Original"],
                                              font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
                                              height=36,
                                              command=self._on_lang_segmented_change)
        self.lang_seg.pack(fill="x", padx=14, pady=4)
        self.lang_seg.set("🎬 Original")

        # Current audio file description
        self.lbl_current_audio_track = ctk.CTkLabel(self.lang_card, text="Audio Track: Ready",
                                                    font=ctk.CTkFont(family="Consolas", size=11),
                                                    text_color="#2ecc71", anchor="w")
        self.lbl_current_audio_track.pack(fill="x", padx=14, pady=(4, 10))

        # 3. Action Buttons & Controls Card
        action_card = ctk.CTkFrame(right_pane, corner_radius=10, fg_color="#242631")
        action_card.pack(fill="x", padx=12, pady=6)

        btn_grid = ctk.CTkFrame(action_card, fg_color="transparent")
        btn_grid.pack(fill="x", padx=14, pady=12)

        self.btn_play = ctk.CTkButton(btn_grid, text="▶️ เล่นวิดีโอ (Play Video)",
                                      font=ctk.CTkFont(family="Segoe UI", size=14, weight="bold"),
                                      fg_color="#27ae60", hover_color="#219150", height=44, corner_radius=8,
                                      command=self._play_current_cutscene)
        self.btn_play.pack(side="left", fill="x", expand=True, padx=(0, 6))

        self.btn_export = ctk.CTkButton(btn_grid, text="⚡ บันทึกไฟล์พร้อมเสียง (Export MP4)",
                                        font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
                                        fg_color="#2980b9", hover_color="#20638f", height=44, corner_radius=8,
                                        command=self._export_current_cutscene)
        self.btn_export.pack(side="left", fill="x", expand=True, padx=6)

        self.btn_reveal = ctk.CTkButton(btn_grid, text="📂 เปิดโฟลเดอร์",
                                        font=ctk.CTkFont(family="Segoe UI", size=12),
                                        fg_color="#34495e", hover_color="#2c3e50", height=44, width=110, corner_radius=8,
                                        command=self._reveal_current_cutscene)
        self.btn_reveal.pack(side="right", padx=(6, 0))

        # 4. Player Status Box
        status_box = ctk.CTkFrame(right_pane, corner_radius=8, fg_color="#171820")
        status_box.pack(fill="both", expand=True, padx=12, pady=(6, 12))

        st_header = ctk.CTkLabel(status_box, text="⚡ Fast Mux & Playback Status:", font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"), text_color="#8c909e")
        st_header.pack(anchor="w", padx=12, pady=(8, 2))

        self.player_log_lbl = ctk.CTkLabel(status_box, textvariable=self.player_status_var,
                                           font=ctk.CTkFont(family="Consolas", size=11),
                                           text_color="#e0e2ec", justify="left", anchor="nw")
        self.player_log_lbl.pack(fill="both", expand=True, padx=12, pady=(0, 8))

    def _init_player_catalog(self):
        """Load catalog in background and populate UI."""
        def load():
            try:
                items = self.catalog.scan()
                cats = ["All"] + self.catalog.get_categories()
                self.after(0, lambda: self.cat_menu.configure(values=cats))
                self.after(0, lambda: self._update_video_list(reset_page=True))
                if items:
                    self.after(0, lambda: self._select_cutscene(items[0]))
            except Exception as e:
                self.log(f"[WARN] Catalog init failed: {e}")

        threading.Thread(target=load, daemon=True).start()

    def _reload_catalog(self):
        """Force rescan of video catalog."""
        self.player_status_var.set("Rescanning video directory and audio library...")
        def rescan():
            try:
                self.catalog.scan(force_refresh=True)
                cats = ["All"] + self.catalog.get_categories()
                self.after(0, lambda: self.cat_menu.configure(values=cats))
                self.after(0, lambda: self._update_video_list(reset_page=True))
                self.after(0, lambda: self.player_status_var.set("Catalog refreshed successfully!"))
            except Exception as e:
                self.after(0, lambda: self.player_status_var.set(f"Rescan error: {e}"))
        threading.Thread(target=rescan, daemon=True).start()

    def _import_custom_video(self):
        """Import an external video from anywhere on disk."""
        path = filedialog.askopenfilename(
            title="Import Any Video File",
            filetypes=[("Video Files", "*.mp4;*.webm;*.usm;*.bk2;*.mkv;*.avi"), ("All Files", "*.*")]
        )
        if path:
            meta = self.catalog.import_custom_video(path)
            if meta:
                cats = ["All"] + self.catalog.get_categories()
                self.cat_menu.configure(values=cats)
                self.cat_filter_var.set("All")
                self._update_video_list(reset_page=True)
                self._select_cutscene(meta)
                self.player_status_var.set(f"✅ Imported custom video: {os.path.basename(path)}")

    def _choose_custom_audio(self):
        """Allow user to pick any custom audio file for the active video."""
        path = filedialog.askopenfilename(
            title="Select Custom Audio Track",
            filetypes=[("Audio Files", "*.wav;*.mp3;*.ogg;*.flac;*.m4a;*.wem"), ("All Files", "*.*")]
        )
        if path and self.selected_cutscene:
            self.custom_audio_override = path
            name = os.path.basename(path)
            size = format_size(os.path.getsize(path))
            self._refresh_language_segmented_options()
            self.player_status_var.set(f"Custom audio track assigned: {name}")

    def _on_search_query_change(self, *args):
        """Debounce search query to prevent lag when typing."""
        if hasattr(self, "_search_timer") and self._search_timer:
            self.after_cancel(self._search_timer)
        self._search_timer = self.after(250, lambda: self._update_video_list(reset_page=True))

    def _update_video_list(self, reset_page: bool = True):
        """
        Update scrollable list with pagination (25 items per chunk).
        Ensures silky-smooth 120/144Hz performance when moving window across screens.
        """
        if reset_page:
            self.rendered_count = 0
            for widget in self.video_list_frame.winfo_children():
                widget.destroy()
        else:
            if hasattr(self, "load_more_btn") and self.load_more_btn and self.load_more_btn.winfo_exists():
                self.load_more_btn.destroy()

        category = self.cat_filter_var.get()
        query = self.search_query_var.get()
        self.filtered_videos = self.catalog.filter(category=category, query=query)
        total_count = len(self.filtered_videos)

        start_idx = self.rendered_count
        end_idx = min(start_idx + 25, total_count)

        for idx in range(start_idx, end_idx):
            item = self.filtered_videos[idx]
            card = ctk.CTkFrame(self.video_list_frame, corner_radius=8, fg_color="#242631")
            card.pack(fill="x", pady=4, padx=2)

            top_row = ctk.CTkFrame(card, fg_color="transparent")
            top_row.pack(fill="x", padx=10, pady=(8, 2))

            title_lbl = ctk.CTkLabel(top_row, text=item.title, font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
                                     anchor="w", text_color="#ffffff")
            title_lbl.pack(side="left", fill="x", expand=True)

            if item.audio_status == "native_audio":
                badge_text = "🔊 Native"
                badge_color = "#27ae60"
            elif item.audio_status == "silent_dummy":
                badge_text = "🔇 Localized"
                badge_color = "#d35400"
            else:
                badge_text = "🔇 No Audio"
                badge_color = "#7f8c8d"

            badge = ctk.CTkLabel(top_row, text=badge_text, font=ctk.CTkFont(family="Segoe UI", size=10, weight="bold"),
                                 fg_color=badge_color, corner_radius=4, padx=6, pady=2)
            badge.pack(side="right")

            sub_row = ctk.CTkFrame(card, fg_color="transparent")
            sub_row.pack(fill="x", padx=10, pady=(0, 6))

            info_text = f"⏱️ {item.duration_str}  |  💾 {item.file_size_fmt}  |  {item.resolution}"
            info_lbl = ctk.CTkLabel(sub_row, text=info_text, font=ctk.CTkFont(family="Segoe UI", size=10), text_color="#8c909e", anchor="w")
            info_lbl.pack(side="left")

            def make_click_handler(meta):
                return lambda e: self._select_cutscene(meta)

            card.bind("<Button-1>", make_click_handler(item))
            title_lbl.bind("<Button-1>", make_click_handler(item))
            info_lbl.bind("<Button-1>", make_click_handler(item))

        self.rendered_count = end_idx

        if self.rendered_count < total_count:
            self.load_more_btn = ctk.CTkButton(
                self.video_list_frame,
                text=f"⬇️ โหลดเพิ่มอีก 25 รายการ (กำลังแสดง {self.rendered_count} จาก {total_count} คลิป)",
                font=ctk.CTkFont(family="Segoe UI", size=11, weight="bold"),
                fg_color="#2c2e38", hover_color="#383a47", height=32,
                command=lambda: self._update_video_list(reset_page=False)
            )
            self.load_more_btn.pack(fill="x", pady=(8, 12), padx=4)

    def _select_cutscene(self, meta: CutsceneMetadata):
        """Display selected cutscene details in the right inspector pane."""
        self.selected_cutscene = meta
        self.custom_audio_override = None

        self.insp_title_lbl.configure(text=meta.title)
        self.lbl_meta_vfs.configure(text=meta.vfs_path)
        self.lbl_meta_tag.configure(text=f"{meta.entity_tag} ({meta.category})")
        self.lbl_meta_specs.configure(text=f"{meta.resolution} | Duration: {meta.duration_str} | Size: {meta.file_size_fmt}")
        
        if meta.audio_status == "native_audio":
            self.lbl_meta_audio.configure(text=f"มีเสียงในตัวสมบูรณ์ ({meta.audio_bitrate_kbps} kb/s) - ไม่จำเป็นต้องซิงค์เสียงแยก", text_color="#2ecc71")
            self.insp_badge_lbl.configure(text="🔊 มีเสียงต้นฉบับในตัว", fg_color="#27ae60")
        elif meta.audio_status == "silent_dummy":
            self.lbl_meta_audio.configure(text=f"Silent Dummy Track ({meta.audio_bitrate_kbps} kb/s) - เสียงในเกมจริงสตรีมผ่าน Wwise", text_color="#e67e22")
            self.insp_badge_lbl.configure(text="🔇 คลิปไม่มีเสียงในตัว", fg_color="#d35400")
        else:
            self.lbl_meta_audio.configure(text="ไม่มีสตรีมเสียงในไฟล์", text_color="#7f8c8d")
            self.insp_badge_lbl.configure(text="🔇 ไม่มีเสียง", fg_color="#7f8c8d")

        self.lbl_meta_bank.configure(text=meta.linked_soundbank)
        self.lbl_meta_summary.configure(text=meta.summary or f"Extracted video from {meta.rel_path}")

        # Update language selector options strictly based on genuine availability
        self._refresh_language_segmented_options()

    def _refresh_language_segmented_options(self):
        """Only show genuine, available audio options. Never show fake/random tracks."""
        if not self.selected_cutscene:
            return

        meta = self.selected_cutscene
        options = []

        if meta.audio_status == "native_audio":
            options.append("🎬 Original (มีเสียงในตัว)")
            if self.custom_audio_override:
                options.append("🎵 Custom Audio")
            self.lang_seg.configure(values=options)
            chosen = "🎵 Custom Audio" if self.custom_audio_override else "🎬 Original (มีเสียงในตัว)"
            self.lang_seg.set(chosen)
            self.selected_lang_var.set("custom" if self.custom_audio_override else "orig")
        else:
            # Silent Dummy / No audio clip
            options.append("🎬 Original (ไม่มีเสียง)")
            if "ja" in meta.mapped_tracks:
                options.append("🇯🇵 日本語 (JP)")
            if "zh" in meta.mapped_tracks:
                options.append("🇨🇳 中文 (CN)")
            if "en" in meta.mapped_tracks:
                options.append("🇺🇸 English (EN)")
            if "bgm" in meta.mapped_tracks:
                options.append("🎼 BGM Only")
            if self.custom_audio_override:
                options.append("🎵 Custom Audio")

            self.lang_seg.configure(values=options)
            if self.custom_audio_override:
                self.lang_seg.set("🎵 Custom Audio")
                self.selected_lang_var.set("custom")
            elif "ja" in meta.mapped_tracks:
                self.lang_seg.set("🇯🇵 日本語 (JP)")
                self.selected_lang_var.set("ja")
            else:
                self.lang_seg.set("🎬 Original (ไม่มีเสียง)")
                self.selected_lang_var.set("orig")

        self._update_audio_selection_display()

    def _on_lang_segmented_change(self, value):
        """Map segmented button choice to language key."""
        lang_map = {
            "🎬 Original (มีเสียงในตัว)": "orig",
            "🎬 Original (ไม่มีเสียง)": "orig",
            "🇯🇵 日本語 (JP)": "ja",
            "🇨🇳 中文 (CN)": "zh",
            "🇺🇸 English (EN)": "en",
            "🎼 BGM Only": "bgm",
            "🎵 Custom Audio": "custom"
        }
        key = lang_map.get(value, "orig")
        self.selected_lang_var.set(key)
        self._update_audio_selection_display()

    def _update_audio_selection_display(self):
        """Update label and play button state strictly based on active selection."""
        if not self.selected_cutscene:
            return

        meta = self.selected_cutscene
        lang = self.selected_lang_var.get()

        # 1. Custom Audio Override
        if lang == "custom" and self.custom_audio_override:
            name = os.path.basename(self.custom_audio_override)
            size = format_size(os.path.getsize(self.custom_audio_override))
            self.lbl_current_audio_track.configure(text=f"Custom Track: {name} ({size}) [พร้อมซิงค์ & เล่น]", text_color="#f1c40f")
            self.btn_play.configure(state="normal", text="▶️ รวมและเล่นเสียง Custom (Play Synced)")
            self.player_status_var.set(f"พร้อมรวมเสียง Custom '{name}' เข้ากับวิดีโอ")
            return

        # 2. Original Audio
        if lang == "orig":
            if meta.audio_status == "native_audio":
                self.lbl_current_audio_track.configure(text="ใช้แทร็กเสียงเดิม: มีเสียงต้นฉบับสมบูรณ์ในตัว (AAC Stereo)", text_color="#2ecc71")
                self.btn_play.configure(state="normal", text="▶️ เล่นวิดีโอพร้อมเสียงต้นฉบับ (Play Video)")
                self.player_status_var.set(f"วิดีโอนี้มีเสียงในตัวอยู่แล้ว ({meta.audio_bitrate_kbps} kbps) พร้อมเปิดเล่นทันที")
            else:
                self.lbl_current_audio_track.configure(text="ใช้แทร็กเสียงเดิม: วิดีโอนี้ไม่มีเสียง (Silent Dummy) หากต้องการเสียงกรุณาเลือก 'Custom Audio'", text_color="#e67e22")
                self.btn_play.configure(state="normal", text="▶️ เล่นวิดีโอ (ไม่มีเสียง / Silent)")
                self.player_status_var.set(f"คลิปนี้ไม่มีเสียงในตัว (หากต้องการเสียงให้กด '🎵 Custom Audio...' เพื่อเลือกไฟล์เสียง)")
            return

        # 3. Verified Language Tracks
        track_path = meta.mapped_tracks.get(lang)
        if track_path and os.path.exists(track_path):
            name = os.path.basename(track_path)
            size = format_size(os.path.getsize(track_path))
            self.lbl_current_audio_track.configure(text=f"แทร็กเสียงที่ตรงกัน: {name} ({size}) [พร้อมเล่น]", text_color="#2ecc71")
            self.btn_play.configure(state="normal", text=f"▶️ รวมและเล่นเสียง {lang.upper()} (Play Synced)")
            self.player_status_var.set(f"พร้อมรวมเสียง {lang.upper()} เข้ากับวิดีโอ")
        else:
            self.lbl_current_audio_track.configure(text=f"❌ ไม่มีไฟล์เสียงที่ตรงกับภาษานี้สำหรับคลิปนี้ (คลิก 'Custom Audio...' เพื่อเลือกไฟล์เสียง)", text_color="#e74c3c")
            self.btn_play.configure(state="disabled", text="⚠️ ไม่มีไฟล์เสียงสำหรับภาษานี้")
            self.player_status_var.set(f"คลิปนี้ไม่มีไฟล์เสียง {lang.upper()} ที่ตรงกัน กรุณาเลือก Custom Audio หรือ Original")

    def _play_current_cutscene(self):
        """Play cutscene immediately, prioritizing native audio without unnecessary muxing."""
        if not self.selected_cutscene:
            messagebox.showinfo("No Video", "Please select a cutscene from the list first.")
            return

        meta = self.selected_cutscene
        lang = self.selected_lang_var.get()

        # If native audio and user chose original, play immediately without muxing!
        if lang == "orig" and meta.audio_status == "native_audio":
            self.player_status_var.set(f"▶️ กำลังเปิดเล่นวิดีโอพร้อมเสียงต้นฉบับ: {meta.filename}")
            self.player_engine.play_media(meta.file_path)
            return

        # If user chose original on silent video, play directly
        if lang == "orig":
            self.player_status_var.set(f"▶️ กำลังเปิดเล่นวิดีโอ (ไม่มีเสียง): {meta.filename}")
            self.player_engine.play_media(meta.file_path)
            return

        # Otherwise mux with selected track
        audio_path = self.custom_audio_override if lang == "custom" else meta.mapped_tracks.get(lang)
        if not audio_path or not os.path.exists(audio_path):
            messagebox.showwarning("No Audio", "ไม่มีไฟล์เสียงสำหรับตัวเลือกนี้ กรุณาเลือก 'Custom Audio...'")
            return

        self.btn_play.configure(state="disabled", text="⏳ Muxing Audio...")
        self.player_status_var.set(f"⚡ Muxing video '{meta.filename}' with audio via FFmpeg...")

        def worker():
            t0 = time.time()
            ok, media_path, elapsed = self.player_engine.mux_video_with_audio(meta.file_path, audio_path, lang_code=lang)
            if ok:
                self.after(0, lambda: self.player_status_var.set(f"✅ Muxed in {elapsed:.2f}s! Launching media player...\nPlaying: {os.path.basename(media_path)}"))
                self.player_engine.play_media(media_path)
            else:
                self.after(0, lambda: self.player_status_var.set(f"❌ Playback failed: {media_path}"))
            self.after(0, self._update_audio_selection_display)

        threading.Thread(target=worker, daemon=True).start()

    def _export_current_cutscene(self):
        """Export synced MP4 to custom location."""
        if not self.selected_cutscene:
            messagebox.showinfo("No Video", "Please select a cutscene first.")
            return

        meta = self.selected_cutscene
        lang = self.selected_lang_var.get()

        stem = os.path.splitext(meta.filename)[0]
        default_name = f"{stem}_{lang}.mp4"

        dest = filedialog.asksaveasfilename(initialfile=default_name,
                                            defaultextension=".mp4",
                                            filetypes=[("MP4 Video", "*.mp4"), ("All Files", "*.*")],
                                            title="Export Video")
        if not dest:
            return

        # If native audio, copy directly
        if lang == "orig":
            shutil.copy2(meta.file_path, dest)
            messagebox.showinfo("Export Successful", f"Saved video to:\n{dest}")
            self.player_status_var.set(f"✅ Exported: {dest}")
            return

        audio_path = self.custom_audio_override if lang == "custom" else meta.mapped_tracks.get(lang)
        if not audio_path or not os.path.exists(audio_path):
            messagebox.showwarning("No Audio", "ไม่มีไฟล์เสียงสำหรับตัวเลือกนี้")
            return

        self.btn_export.configure(state="disabled", text="⏳ Exporting...")
        self.player_status_var.set(f"Exporting synced MP4 to {dest}...")

        def worker():
            ok, msg = self.player_engine.export_synced_video(meta.file_path, audio_path, dest)
            if ok:
                self.after(0, lambda: self.player_status_var.set(f"✅ Export completed!\nSaved to: {dest}"))
                self.after(0, lambda: messagebox.showinfo("Export Successful", f"Video saved with synced audio!\n\nDestination:\n{dest}"))
            else:
                self.after(0, lambda: self.player_status_var.set(f"❌ Export failed: {msg}"))
            self.after(0, lambda: self.btn_export.configure(state="normal", text="⚡ บันทึกไฟล์พร้อมเสียง (Export MP4)"))

        threading.Thread(target=worker, daemon=True).start()

    def _reveal_current_cutscene(self):
        """Highlight current video file in Windows Explorer."""
        if not self.selected_cutscene:
            return
        p = self.selected_cutscene.file_path
        if os.path.exists(p):
            if sys.platform == "win32":
                subprocess.run(["explorer", "/select,", os.path.normpath(p)])
            else:
                os.startfile(os.path.dirname(p))

    # =========================================================================
    # TAB 3: VIDEOS
    # =========================================================================
    def _build_videos_tab(self):
        p = self.tab_vids

        desc = ctk.CTkLabel(p, text="Universal video extraction suite. Scans and pulls embedded videos (MP4, USM, WebM, BK2, MKV, AVI) from the target game or any custom folder.",
                            font=ctk.CTkFont(family="Segoe UI", size=13), text_color="#8c909e", justify="left")
        desc.pack(anchor="w", padx=16, pady=(16, 12))

        btn_vids = ctk.CTkButton(p, text="🎬 Extract All Videos from Target Game (สแกนและดึงวิดีโอจากเกมที่เลือก)",
                                 font=ctk.CTkFont(family="Segoe UI", size=14, weight="bold"),
                                 fg_color="#2980b9", hover_color="#20638f", height=44, corner_radius=8,
                                 command=lambda: self._run_job(self._job_extract_videos))
        btn_vids.pack(fill="x", padx=16, pady=8)

        btn_univ_vids = ctk.CTkButton(p, text="🌐 Scan Custom Directory for Videos... (เลือกโฟลเดอร์อื่นเพื่อสแกนวิดีโอ)",
                                      font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
                                      fg_color="#16a085", hover_color="#117a65", height=40, corner_radius=8,
                                      command=self._scan_universal_videos)
        btn_univ_vids.pack(fill="x", padx=16, pady=6)

        # USM Cutscene Decryptor & Remuxer Card
        usm_card = ctk.CTkFrame(p, fg_color="#1e212b", corner_radius=10, border_width=1, border_color="#303545")
        usm_card.pack(fill="x", padx=16, pady=10)

        usm_title = ctk.CTkLabel(usm_card, text="🔐 USM Cutscene Decryptor & Remuxer (CRI Sofdec2 Engine)",
                                 font=ctk.CTkFont(family="Segoe UI", size=14, weight="bold"), text_color="#ffffff")
        usm_title.pack(anchor="w", padx=14, pady=(12, 4))

        usm_desc = ctk.CTkLabel(usm_card, text="ถอดรหัสและแปลงไฟล์ .usm เป็น .mp4 พร้อมเสียงพากย์แท้ 4 ภาษา (จีน, อังกฤษ, ญี่ปุ่น, เกาหลี) ไร้เสียงซ่า 100% ด้วยฐานข้อมูล 896+ Keys ในตัว (CRI Sofdec2 ใช้ใน Honkai: Star Rail, Sega, Unity ฯลฯ)",
                                font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#9da5b4")
        usm_desc.pack(anchor="w", padx=14, pady=(0, 10))

        opt_row = ctk.CTkFrame(usm_card, fg_color="transparent")
        opt_row.pack(fill="x", padx=14, pady=(0, 10))

        ctk.CTkLabel(opt_row, text="ภาษาเสียง (Audio Track):", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#d0d4dc").pack(side="left", padx=(0, 10))
        self.usm_lang_var = ctk.StringVar(value="🌐 Multi-Track (รวมทุกภาษา สลับได้ใน Player)")
        self.usm_lang_dropdown = ctk.CTkOptionMenu(
            opt_row,
            values=[
                "🌐 Multi-Track (รวมทุกภาษา สลับได้ใน Player)",
                "🇨🇳 Chinese (จีน)",
                "🇺🇸 English (อังกฤษ)",
                "🇯🇵 Japanese (ญี่ปุ่น)",
                "🇰🇷 Korean (เกาหลี)"
            ],
            variable=self.usm_lang_var,
            width=320, height=32,
            fg_color="#2c3e50", button_color="#34495e"
        )
        self.usm_lang_dropdown.pack(side="left")

        # Chapter Filter Selection Row
        chap_row = ctk.CTkFrame(usm_card, fg_color="transparent")
        chap_row.pack(fill="x", padx=14, pady=(0, 10))

        ctk.CTkLabel(chap_row, text="เลือกบท (Chapter Filter):", font=ctk.CTkFont(family="Segoe UI", size=12), text_color="#d0d4dc").pack(side="left", padx=(0, 10))
        self.usm_chapter_var = ctk.StringVar(value="🌐 ทั้งหมด (All Chapters & Videos)")
        self.usm_chapter_dropdown = ctk.CTkOptionMenu(
            chap_row,
            values=[
                "🌐 ทั้งหมด (All Chapters & Videos)",
                "🚀 บทนำ / Chapter 0: Herta Space Station (Chap00)",
                "❄️ บทที่ 1 / Chapter 1: Jarilo-VI Belobog (Chap01)",
                "🏮 บทที่ 2 / Chapter 2: Xianzhou Luofu (Chap02)",
                "🎭 บทที่ 3 / Chapter 3: Penacony (Chap03)",
                "🏛️ บทที่ 4 / Chapter 4: Amphoreus (Chap04)",
                "🔍 อื่นๆ / ทั่วไป (Non-Chapter / Guides / Others)",
                "✏️ กำหนดคำค้นหาเอง (Custom Keyword Filter)"
            ],
            variable=self.usm_chapter_var,
            width=360, height=32,
            fg_color="#2c3e50", button_color="#34495e",
            command=self._on_usm_chapter_change
        )
        self.usm_chapter_dropdown.pack(side="left", padx=(0, 8))

        self.usm_custom_chap_var = ctk.StringVar(value="")
        self.usm_custom_chap_entry = ctk.CTkEntry(
            chap_row,
            textvariable=self.usm_custom_chap_var,
            placeholder_text="พิมพ์คำค้นหา (เช่น Chap01, Act)...",
            font=ctk.CTkFont(family="Segoe UI", size=11),
            width=220, height=32
        )

        usm_btn_row = ctk.CTkFrame(usm_card, fg_color="transparent")
        usm_btn_row.pack(fill="x", padx=14, pady=(0, 12))

        btn_conv_all_usm = ctk.CTkButton(
            usm_btn_row,
            text="⚡ Convert .usm to .mp4 (แปลงไฟล์ตามบทที่เลือก / ทั้งหมด)",
            font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
            fg_color="#e67e22", hover_color="#d35400", height=38, corner_radius=8,
            command=lambda: self._run_job(self._job_convert_all_usm)
        )
        btn_conv_all_usm.pack(side="left", fill="x", expand=True, padx=(0, 6))

        btn_select_usm = ctk.CTkButton(
            usm_btn_row,
            text="📁 Select Specific .usm File(s)... (เลือกไฟล์ USM เพื่อแปลง)",
            font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
            fg_color="#27ae60", hover_color="#219653", height=38, corner_radius=8,
            command=self._select_and_convert_usm
        )
        btn_select_usm.pack(side="right", fill="x", expand=True, padx=(6, 0))

        btn_upscale = ctk.CTkButton(p, text="✨ Upscale Extracted Videos to 4K UHD (3840x2160 Lanczos via FFmpeg)",
                                    font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
                                    fg_color="#8e44ad", hover_color="#73368c", height=40, corner_radius=8,
                                    command=lambda: self._run_job(self._job_upscale_videos))
        btn_upscale.pack(fill="x", padx=16, pady=6)

        btn_stop_v = ctk.CTkButton(p, text="⏹️ STOP RUNNING TASK (หยุดการสกัด)",
                                   font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
                                   fg_color="#343746", hover_color="#424659", height=38, corner_radius=8,
                                   command=self.stop_current_job, state="disabled")
        btn_stop_v.pack(fill="x", padx=16, pady=(10, 6))
        self.stop_buttons.append(btn_stop_v)

    # =========================================================================
    # TAB 4: 3D MODELS
    # =========================================================================
    def _build_models_tab(self):
        p = self.tab_mods

        desc = ctk.CTkLabel(p, text="Extract 3D models and textures from Unity Asset archives using AnimeStudio and Il2Cpp DummyDlls.",
                            font=ctk.CTkFont(family="Segoe UI", size=13), text_color="#8c909e", justify="left")
        desc.pack(anchor="w", padx=16, pady=(16, 12))

        btn_m = ctk.CTkButton(p, text="🧊 Extract 3D Models (Mesh, GameObject -> OBJ/glTF)",
                              font=ctk.CTkFont(family="Segoe UI", size=14, weight="bold"),
                              fg_color="#8e44ad", hover_color="#6c3483", height=44, corner_radius=8,
                              command=lambda: self._run_job(self._job_extract_models))
        btn_m.pack(fill="x", padx=16, pady=8)

        btn_t = ctk.CTkButton(p, text="🖼️ Extract Textures & UI Sprites (Texture2D, Sprite -> PNG)",
                              font=ctk.CTkFont(family="Segoe UI", size=13),
                              fg_color="#34495e", hover_color="#2c3e50", height=38, corner_radius=8,
                              command=lambda: self._run_job(self._job_extract_textures))
        btn_t.pack(fill="x", padx=16, pady=6)

        btn_stop_m = ctk.CTkButton(p, text="⏹️ STOP RUNNING TASK (หยุดการสกัด)",
                                   font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
                                   fg_color="#343746", hover_color="#424659", height=38, corner_radius=8,
                                   command=self.stop_current_job, state="disabled")
        btn_stop_m.pack(fill="x", padx=16, pady=(10, 6))
        self.stop_buttons.append(btn_stop_m)

    # =========================================================================
    # TAB 5: AUDIO & VOICES
    # =========================================================================
    def _build_audio_tab(self):
        p = self.tab_audi

        desc = ctk.CTkLabel(p, text="Universal audio suite. Unpacks Wwise SoundBanks (*.pck, *.bnk) and converts voice lines & music to standard WAV.",
                            font=ctk.CTkFont(family="Segoe UI", size=13), text_color="#8c909e", justify="left")
        desc.pack(anchor="w", padx=16, pady=(16, 12))

        btn_all_audio = ctk.CTkButton(p, text="🎵 Extract All Audio from Target Game (สแกนและแปลงเสียงทั้งหมดจากเกมที่เลือก)",
                                      font=ctk.CTkFont(family="Segoe UI", size=14, weight="bold"),
                                      fg_color="#d35400", hover_color="#a04000", height=44, corner_radius=8,
                                      command=lambda: self._run_job(self._job_extract_all_audio))
        btn_all_audio.pack(fill="x", padx=16, pady=8)

        btn_univ_audi = ctk.CTkButton(p, text="🌐 Scan Custom Directory for Audio... (เลือกโฟลเดอร์อื่นเพื่อสแกน Wwise / PCK / BNK)",
                                      font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
                                      fg_color="#16a085", hover_color="#117a65", height=40, corner_radius=8,
                                      command=self._scan_universal_audio)
        btn_univ_audi.pack(fill="x", padx=16, pady=6)

        sub_btns = ctk.CTkFrame(p, fg_color="transparent")
        sub_btns.pack(fill="x", padx=16, pady=6)

        ctk.CTkButton(sub_btns, text="🇨🇳 Chinese Voices", font=ctk.CTkFont(family="Segoe UI", size=12), height=36,
                      fg_color="#34495e", hover_color="#2c3e50",
                      command=lambda: self._run_job(lambda lg: self._job_extract_audio_cat("chinese_voice", lg))).pack(side="left", fill="x", expand=True, padx=4)

        ctk.CTkButton(sub_btns, text="🇯🇵 Japanese Voices", font=ctk.CTkFont(family="Segoe UI", size=12), height=36,
                      fg_color="#34495e", hover_color="#2c3e50",
                      command=lambda: self._run_job(lambda lg: self._job_extract_audio_cat("japanese_voice", lg))).pack(side="left", fill="x", expand=True, padx=4)

        ctk.CTkButton(sub_btns, text="🇺🇸 English Voices", font=ctk.CTkFont(family="Segoe UI", size=12), height=36,
                      fg_color="#34495e", hover_color="#2c3e50",
                      command=lambda: self._run_job(lambda lg: self._job_extract_audio_cat("english_voice", lg))).pack(side="left", fill="x", expand=True, padx=4)

        ctk.CTkButton(sub_btns, text="🎼 BGM Streams", font=ctk.CTkFont(family="Segoe UI", size=12), height=36,
                      fg_color="#34495e", hover_color="#2c3e50",
                      command=lambda: self._run_job(lambda lg: self._job_extract_audio_cat("bgm_streams", lg))).pack(side="left", fill="x", expand=True, padx=4)

        btn_stop_a = ctk.CTkButton(p, text="⏹️ STOP RUNNING TASK (หยุดการสกัด)",
                                   font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
                                   fg_color="#343746", hover_color="#424659", height=38, corner_radius=8,
                                   command=self.stop_current_job, state="disabled")
        btn_stop_a.pack(fill="x", padx=16, pady=(10, 6))
        self.stop_buttons.append(btn_stop_a)

    # =========================================================================
    # TAB 6: DATAMINE
    # =========================================================================
    def _build_datamine_tab(self):
        p = self.tab_data

        desc = ctk.CTkLabel(p, text="Export game configuration tables, world item coordinates, vehicle parameters, and protocol definitions.",
                            font=ctk.CTkFont(family="Segoe UI", size=13), text_color="#8c909e", justify="left")
        desc.pack(anchor="w", padx=16, pady=(16, 12))

        btn_all_data = ctk.CTkButton(p, text="📦 Export All Datamine Tables & Manifests",
                                     font=ctk.CTkFont(family="Segoe UI", size=14, weight="bold"),
                                     fg_color="#2980b9", hover_color="#20638f", height=44, corner_radius=8,
                                     command=lambda: self._run_job(self._job_extract_datamine))
        btn_all_data.pack(fill="x", padx=16, pady=8)

        btn_vfs = ctk.CTkButton(p, text="📋 Dump Native Game VFS Manifest (CoreLib Engine)",
                                font=ctk.CTkFont(family="Segoe UI", size=13),
                                fg_color="#34495e", hover_color="#2c3e50", height=38, corner_radius=8,
                                command=lambda: self._run_job(self._job_dump_vfs))
        btn_vfs.pack(fill="x", padx=16, pady=6)

        btn_world = ctk.CTkButton(p, text="🗺️ Export World Placement & NPC Coords (sceneitem_placements.json)",
                                  font=ctk.CTkFont(family="Segoe UI", size=13),
                                  fg_color="#34495e", hover_color="#2c3e50", height=38, corner_radius=8,
                                  command=lambda: self._run_job(self._job_export_world))
        btn_world.pack(fill="x", padx=16, pady=6)

        btn_stop_d = ctk.CTkButton(p, text="⏹️ STOP RUNNING TASK (หยุดการสกัด)",
                                   font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
                                   fg_color="#343746", hover_color="#424659", height=38, corner_radius=8,
                                   command=self.stop_current_job, state="disabled")
        btn_stop_d.pack(fill="x", padx=16, pady=(10, 6))
        self.stop_buttons.append(btn_stop_d)

    # =========================================================================
    # HELPERS & SYSTEM CALLS
    # =========================================================================
    def _browse_game_root(self):
        """Allow user to point to ANY game folder."""
        d = filedialog.askdirectory(initialdir=self.game_root_var.get(), title="Select Target Game Directory")
        if d:
            self.game_root_var.set(d)
            self.cfg["game_root"] = d
            
            # Check for StreamingAssets inside selected game (Universal Unity support)
            sa_candidate = d
            direct_sa = os.path.join(d, "StreamingAssets")
            if os.path.exists(direct_sa):
                sa_candidate = direct_sa
            else:
                try:
                    for sub in os.listdir(d):
                        if sub.endswith("_Data") and os.path.isdir(os.path.join(d, sub)):
                            sa_test = os.path.join(d, sub, "StreamingAssets")
                            if os.path.exists(sa_test):
                                sa_candidate = sa_test
                                break
                except Exception:
                    pass

            self.cfg["streaming_assets"] = sa_candidate
            save_config(self.cfg)
            self._check_environment()
            self.log(f"[OK] Target game directory switched to: {d}")
            messagebox.showinfo("Game Directory Updated", f"Target game directory set to:\n{d}\nStreamingAssets: {sa_candidate}")

    # =========================================================================
    # TAB 7: FILE WATCHER
    # =========================================================================
    def _build_watcher_tab(self):
        p = self.tab_watch

        # ---- Header Card ----
        header_card = ctk.CTkFrame(p, corner_radius=10, fg_color="#242631")
        header_card.pack(fill="x", padx=12, pady=(10, 6))

        title_lbl = ctk.CTkLabel(
            header_card,
            text="👁️  File Watcher — จับไฟล์วิดีโอขณะเกมกำลังเล่น",
            font=ctk.CTkFont(family="Segoe UI", size=14, weight="bold"),
        )
        title_lbl.pack(anchor="w", padx=16, pady=(12, 2))

        desc_lbl = ctk.CTkLabel(
            header_card,
            text="เปิดโปรแกรมทิ้งไว้ขณะเล่นเกม — ระบบจะ monitor โฟลเดอร์เกมและ copy ไฟล์ .usm / .mp4 ออกมาทันทีที่เกมโหลดมา ก่อนที่เกมจะลบทิ้ง",
            font=ctk.CTkFont(family="Segoe UI", size=11),
            text_color="#8c909e",
            wraplength=700,
            justify="left",
        )
        desc_lbl.pack(anchor="w", padx=16, pady=(0, 10))

        # ---- Folder Picker ----
        folder_card = ctk.CTkFrame(p, corner_radius=10, fg_color="#242631")
        folder_card.pack(fill="x", padx=12, pady=6)

        folder_title = ctk.CTkLabel(
            folder_card,
            text="📁  โฟลเดอร์เกมที่จะ Monitor",
            font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
        )
        folder_title.pack(anchor="w", padx=16, pady=(10, 4))

        folder_row = ctk.CTkFrame(folder_card, fg_color="transparent")
        folder_row.pack(fill="x", padx=16, pady=(0, 10))

        folder_entry = ctk.CTkEntry(
            folder_row,
            textvariable=self.watcher_folder_var,
            font=ctk.CTkFont(family="Segoe UI", size=12),
            height=34,
            placeholder_text="เลือกโฟลเดอร์ติดตั้งเกม เช่น D:\\Games\\...",
        )
        folder_entry.pack(side="left", fill="x", expand=True, padx=(0, 10))

        browse_w_btn = ctk.CTkButton(
            folder_row,
            text="📂  Browse...",
            font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
            fg_color="#343746",
            hover_color="#424659",
            width=110,
            height=34,
            command=self._watcher_browse,
        )
        browse_w_btn.pack(side="right")

        # ---- Output info ----
        out_info = ctk.CTkLabel(
            folder_card,
            text="📤  ไฟล์ที่จับได้จะถูก copy ไปที่:  output/watched/",
            font=ctk.CTkFont(family="Segoe UI", size=11),
            text_color="#5dade2",
            anchor="w",
        )
        out_info.pack(anchor="w", padx=16, pady=(0, 10))

        # ---- File type filter row ----
        filter_card = ctk.CTkFrame(p, corner_radius=10, fg_color="#242631")
        filter_card.pack(fill="x", padx=12, pady=6)

        filter_title = ctk.CTkLabel(
            filter_card,
            text="🎛️  ประเภทไฟล์ที่ต้องการจับ",
            font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
        )
        filter_title.pack(anchor="w", padx=16, pady=(10, 6))

        filter_row = ctk.CTkFrame(filter_card, fg_color="transparent")
        filter_row.pack(fill="x", padx=16, pady=(0, 10))

        self.watch_usm_var = ctk.BooleanVar(value=True)
        self.watch_mp4_var = ctk.BooleanVar(value=True)
        self.watch_bk2_var = ctk.BooleanVar(value=False)
        self.watch_min_size_var = ctk.StringVar(value="500")

        ctk.CTkCheckBox(filter_row, text=".usm (CRI Cutscenes)", variable=self.watch_usm_var,
                        font=ctk.CTkFont(family="Segoe UI", size=12)).pack(side="left", padx=(0, 20))
        ctk.CTkCheckBox(filter_row, text=".mp4 (Pre-rendered)", variable=self.watch_mp4_var,
                        font=ctk.CTkFont(family="Segoe UI", size=12)).pack(side="left", padx=(0, 20))
        ctk.CTkCheckBox(filter_row, text=".bk2 (Bink Video)", variable=self.watch_bk2_var,
                        font=ctk.CTkFont(family="Segoe UI", size=12)).pack(side="left", padx=(0, 30))

        ctk.CTkLabel(filter_row, text="ขนาดไฟล์ขั้นต่ำ (KB):",
                     font=ctk.CTkFont(family="Segoe UI", size=11), text_color="#8c909e").pack(side="left")
        ctk.CTkEntry(filter_row, textvariable=self.watch_min_size_var, width=70, height=28,
                     font=ctk.CTkFont(family="Segoe UI", size=11)).pack(side="left", padx=8)

        # ---- Status & Control ----
        ctrl_card = ctk.CTkFrame(p, corner_radius=10, fg_color="#242631")
        ctrl_card.pack(fill="x", padx=12, pady=6)

        ctrl_row = ctk.CTkFrame(ctrl_card, fg_color="transparent")
        ctrl_row.pack(fill="x", padx=16, pady=12)

        self.btn_watch_start = ctk.CTkButton(
            ctrl_row,
            text="▶️  เริ่ม Watching",
            font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
            fg_color="#27ae60",
            hover_color="#219150",
            height=40,
            width=170,
            command=self._watcher_start,
        )
        self.btn_watch_start.pack(side="left", padx=(0, 12))

        self.btn_watch_stop = ctk.CTkButton(
            ctrl_row,
            text="⏹️  หยุด",
            font=ctk.CTkFont(family="Segoe UI", size=13, weight="bold"),
            fg_color="#7f8c8d",
            hover_color="#95a5a6",
            height=40,
            width=120,
            state="disabled",
            command=self._watcher_stop,
        )
        self.btn_watch_stop.pack(side="left", padx=(0, 20))

        status_box = ctk.CTkFrame(ctrl_row, fg_color="transparent")
        status_box.pack(side="left", fill="x", expand=True)

        self.watcher_status_lbl = ctk.CTkLabel(
            status_box,
            textvariable=self.watcher_status_var,
            font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
            text_color="#f39c12",
            anchor="w",
        )
        self.watcher_status_lbl.pack(anchor="w")

        self.watcher_count_lbl = ctk.CTkLabel(
            status_box,
            textvariable=self.watcher_count_var,
            font=ctk.CTkFont(family="Segoe UI", size=11),
            text_color="#5dade2",
            anchor="w",
        )
        self.watcher_count_lbl.pack(anchor="w")

        # ---- Webcache Repair Card ----
        repair_card = ctk.CTkFrame(p, corner_radius=10, fg_color="#1e2a1e")
        repair_card.pack(fill="x", padx=12, pady=6)

        repair_title = ctk.CTkLabel(
            repair_card,
            text="🔧  Repair Webcache Videos — แก้ไฟล์ที่ดูได้แค่แปปเดียวแล้วขึ้น Unsupported Coding",
            font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
            text_color="#2ecc71",
        )
        repair_title.pack(anchor="w", padx=16, pady=(10, 2))

        repair_desc = ctk.CTkLabel(
            repair_card,
            text="ใช้ FFmpeg remux DASH fragment → progressive MP4  |  VP9/AV1 → H.264  |  รองรับไฟล์จาก output/watched/ หรือเลือกโฟลเดอร์เอง",
            font=ctk.CTkFont(family="Segoe UI", size=11),
            text_color="#7dcea0",
            anchor="w",
        )
        repair_desc.pack(anchor="w", padx=16, pady=(0, 8))

        repair_row = ctk.CTkFrame(repair_card, fg_color="transparent")
        repair_row.pack(fill="x", padx=16, pady=(0, 10))

        self.btn_repair_watched = ctk.CTkButton(
            repair_row,
            text="🔧  Repair ไฟล์ใน output/watched/",
            font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
            fg_color="#1a6b35",
            hover_color="#145a2c",
            height=36,
            command=self._repair_watched_videos,
        )
        self.btn_repair_watched.pack(side="left", padx=(0, 10))

        self.btn_repair_custom = ctk.CTkButton(
            repair_row,
            text="📂  เลือกโฟลเดอร์เอง...",
            font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold"),
            fg_color="#343746",
            hover_color="#424659",
            height=36,
            command=self._repair_custom_folder,
        )
        self.btn_repair_custom.pack(side="left", padx=(0, 10))

        self.repair_transcode_var = ctk.BooleanVar(value=True)
        ctk.CTkCheckBox(
            repair_row,
            text="แปลง VP9/AV1 → H.264 อัตโนมัติ",
            variable=self.repair_transcode_var,
            font=ctk.CTkFont(family="Segoe UI", size=11),
        ).pack(side="left", padx=(10, 0))

        # ---- Watcher Log ----
        log_card = ctk.CTkFrame(p, corner_radius=10, fg_color="#1a1b22")
        log_card.pack(fill="both", expand=True, padx=12, pady=(6, 10))


        log_header = ctk.CTkFrame(log_card, fg_color="transparent")
        log_header.pack(fill="x", padx=12, pady=(8, 0))

        ctk.CTkLabel(log_header, text="📋  Activity Log", font=ctk.CTkFont(family="Segoe UI", size=12, weight="bold")).pack(side="left")

        clear_w_btn = ctk.CTkButton(
            log_header, text="Clear",
            font=ctk.CTkFont(family="Segoe UI", size=11),
            fg_color="#2c2e38", hover_color="#383a47",
            width=60, height=24,
            command=lambda: self.watcher_log.delete("1.0", "end"),
        )
        clear_w_btn.pack(side="right")

        open_w_btn = ctk.CTkButton(
            log_header, text="📂 Open Output",
            font=ctk.CTkFont(family="Segoe UI", size=11),
            fg_color="#2b5c8f", hover_color="#1f4268",
            width=110, height=24,
            command=self._watcher_open_output,
        )
        open_w_btn.pack(side="right", padx=(0, 8))

        self.watcher_log = ctk.CTkTextbox(
            log_card,
            font=ctk.CTkFont(family="Consolas", size=11),
            fg_color="#0e0f13",
            text_color="#e0e2ec",
            corner_radius=8,
        )
        self.watcher_log.pack(fill="both", expand=True, padx=12, pady=(6, 12))

    # ---- Watcher helpers ----
    def _watcher_browse(self):
        d = filedialog.askdirectory(title="เลือกโฟลเดอร์ติดตั้งเกม")
        if d:
            self.watcher_folder_var.set(d)

    def _watcher_open_output(self):
        out = os.path.join(self.output_dir_var.get(), "watched")
        os.makedirs(out, exist_ok=True)
        os.startfile(out)

    def _watcher_log_msg(self, msg: str):
        """Thread-safe log write to watcher log textbox."""
        def _write():
            ts = time.strftime("%H:%M:%S")
            self.watcher_log.insert("end", f"[{ts}] {msg}\n")
            self.watcher_log.see("end")
        self.after(0, _write)

    def _watcher_start(self):
        watch_dir = self.watcher_folder_var.get().strip()
        if not watch_dir:
            watch_dir = self.game_root_var.get().strip()
            if watch_dir:
                self.watcher_folder_var.set(watch_dir)
        if not watch_dir or not os.path.isdir(watch_dir):
            messagebox.showwarning("File Watcher", "กรุณาเลือกโฟลเดอร์เกมก่อน")
            return

        self._watcher_running = True
        self._watcher_watch_dir = watch_dir
        self._watcher_seen = set()
        self._watcher_captured = 0

        self.btn_watch_start.configure(state="disabled")
        self.btn_watch_stop.configure(state="normal")
        self.watcher_status_var.set("🟢  กำลัง Watching...")
        self.watcher_status_lbl.configure(text_color="#2ecc71")
        self.watcher_count_var.set("จับได้ 0 ไฟล์")
        self._watcher_log_msg(f"▶ เริ่ม monitoring: {watch_dir}")
        self._watcher_log_msg(f"   ประเภทที่จับ: {self._watcher_extensions()}")

        self._watcher_thread = threading.Thread(target=self._watcher_loop, daemon=True)
        self._watcher_thread.start()

    def _watcher_stop(self):
        self._watcher_running = False
        self.btn_watch_start.configure(state="normal")
        self.btn_watch_stop.configure(state="disabled")
        self.watcher_status_var.set("⏸️  หยุดแล้ว")
        self.watcher_status_lbl.configure(text_color="#f39c12")
        self._watcher_log_msg("⏹ หยุด Watching")

    def _watcher_extensions(self) -> list:
        exts = []
        if self.watch_usm_var.get():
            exts.append(".usm")
        if self.watch_mp4_var.get():
            exts.append(".mp4")
        if self.watch_bk2_var.get():
            exts.append(".bk2")
        return exts if exts else [".usm"]

    def _watcher_loop(self):
        """Background thread: poll game directory every second for new media files."""
        out_dir = os.path.join(self.output_dir_var.get(), "watched")
        os.makedirs(out_dir, exist_ok=True)
        watch_dir = self._watcher_watch_dir
        captured = 0

        try:
            min_kb = int(self.watch_min_size_var.get()) * 1024
        except Exception:
            min_kb = 512 * 1024

        exts = self._watcher_extensions()

        # Seed seen set with existing files so we don't re-copy old files
        for root, _, files in os.walk(watch_dir):
            for f in files:
                if any(f.lower().endswith(e) for e in exts):
                    self._watcher_seen.add(os.path.join(root, f))

        self._watcher_log_msg(f"   Indexed {len(self._watcher_seen)} existing files (will skip these)")

        while self._watcher_running:
            try:
                for root, _, files in os.walk(watch_dir):
                    if not self._watcher_running:
                        break
                    for fname in files:
                        if not self._watcher_running:
                            break
                        if not any(fname.lower().endswith(e) for e in exts):
                            continue
                        full_path = os.path.join(root, fname)
                        if full_path in self._watcher_seen:
                            continue
                        try:
                            size = os.path.getsize(full_path)
                        except Exception:
                            continue
                        if size < min_kb:
                            continue

                        # New file detected — wait briefly for write to finish
                        time.sleep(0.3)
                        try:
                            new_size = os.path.getsize(full_path)
                        except Exception:
                            new_size = size
                        if new_size < min_kb:
                            self._watcher_seen.add(full_path)
                            continue

                        # Copy to output
                        self._watcher_seen.add(full_path)
                        dest = os.path.join(out_dir, fname)
                        # Avoid overwrite collision
                        if os.path.exists(dest):
                            stem, ext2 = os.path.splitext(fname)
                            dest = os.path.join(out_dir, f"{stem}_{int(time.time())}{ext2}")
                        try:
                            shutil.copy2(full_path, dest)
                            captured += 1
                            mb = round(size / 1048576, 1)
                            self._watcher_log_msg(f"✅ จับได้: {fname}  ({mb} MB) → {os.path.basename(dest)}")
                            self.after(0, lambda c=captured: self.watcher_count_var.set(f"จับได้ {c} ไฟล์"))
                        except Exception as e:
                            self._watcher_log_msg(f"⚠️ Copy ไม่ได้: {fname} — {e}")

            except Exception as e:
                self._watcher_log_msg(f"[ERROR] Watcher loop error: {e}")

            time.sleep(1.0)  # Poll every 1 second

    # ---- Webcache Repair methods ----
    def _repair_watched_videos(self):
        """Repair all videos in output/watched/ folder."""
        watched_dir = os.path.join(self.output_dir_var.get(), "watched")
        if not os.path.isdir(watched_dir):
            messagebox.showwarning("Repair", "ไม่พบโฟลเดอร์ output/watched/\nลอง Watching ก่อนแล้วค่อย Repair ครับ")
            return
        self._run_repair_job(watched_dir)

    def _repair_custom_folder(self):
        """Repair videos in a user-selected folder."""
        folder = filedialog.askdirectory(title="เลือกโฟลเดอร์ที่มีวิดีโอ Webcache ที่ต้องการซ่อม")
        if folder:
            self._run_repair_job(folder)

    def _run_repair_job(self, source_dir: str):
        transcode = self.repair_transcode_var.get()
        def job(logger):
            self._job_repair_videos(source_dir, logger, transcode=transcode)
        self._run_job(job)

    def _job_repair_videos(self, source_dir: str, logger, transcode: bool = True):
        """
        Repair broken webcache video files using FFmpeg.
        Strategy:
          1. Try fast remux (-c copy) → progressive MP4
          2. If remux fails or output is tiny → transcode VP9/AV1 → H.264
        """
        ffmpeg = self.cfg.get("ffmpeg")
        if not ffmpeg or not os.path.exists(ffmpeg):
            logger.log("[ERROR] FFmpeg not configured. ไปที่ Dashboard → ตั้งค่า FFmpeg ก่อนครับ")
            return

        out_dir = os.path.join(source_dir, "repaired")
        os.makedirs(out_dir, exist_ok=True)

        # Collect candidate files
        video_exts = {".mp4", ".webm", ".mkv", ".ts", ".m4s", ".m4v"}
        candidates = []
        for root, _, files in os.walk(source_dir):
            if os.path.normpath(root) == os.path.normpath(out_dir):
                continue  # skip output folder itself
            for f in files:
                ext = os.path.splitext(f)[1].lower()
                if ext in video_exts:
                    fp = os.path.join(root, f)
                    if os.path.getsize(fp) > 50 * 1024:  # skip < 50 KB
                        candidates.append(fp)

        if not candidates:
            logger.log(f"[*] ไม่พบไฟล์วิดีโอใน: {source_dir}")
            return

        logger.log(f"=== 🔧 WEBCACHE VIDEO REPAIR ({len(candidates)} ไฟล์) ===")
        logger.log(f"    Source : {source_dir}")
        logger.log(f"    Output : {out_dir}")
        logger.log(f"    Mode   : {'remux + transcode fallback' if transcode else 'remux only'}\n")

        fixed = 0
        failed = 0

        for idx, src in enumerate(candidates):
            if logger.is_cancelled:
                logger.log("[CANCEL] Repair stopped by user.")
                break

            fname = os.path.basename(src)
            stem = os.path.splitext(fname)[0]
            out_path = os.path.join(out_dir, f"{stem}_repaired.mp4")
            logger.log(f"[{idx+1}/{len(candidates)}] {fname} ...", (idx + 1) / len(candidates))

            # --- Step 1: Probe file ---
            probe_cmd = [ffmpeg, "-v", "error", "-i", src, "-f", "null", "-"]
            try:
                probe = subprocess.run(probe_cmd, capture_output=True, timeout=15)
                probe_ok = probe.returncode == 0
            except Exception:
                probe_ok = False

            # --- Step 2: Try fast remux (-c copy) ---
            remux_ok = False
            remux_cmd = [
                ffmpeg, "-y", "-fflags", "+genpts+igndts",
                "-i", src,
                "-c:v", "copy", "-c:a", "copy",
                "-movflags", "+faststart",
                out_path
            ]
            proc = None
            try:
                proc = subprocess.Popen(remux_cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
                logger.register_process(proc)
                _, stderr_data = proc.communicate(timeout=60)
                logger.unregister_process(proc)
                if proc.returncode == 0 and os.path.exists(out_path) and os.path.getsize(out_path) > 100 * 1024:
                    remux_ok = True
                    size_mb = round(os.path.getsize(out_path) / 1048576, 1)
                    logger.log(f"  ✅ Remux สำเร็จ: {os.path.basename(out_path)} ({size_mb} MB)")
                    fixed += 1
                    continue
            except subprocess.TimeoutExpired:
                if proc:
                    proc.kill()
                    logger.unregister_process(proc)
            except Exception:
                if proc:
                    try:
                        logger.unregister_process(proc)
                    except Exception:
                        pass

            if not transcode:
                logger.log(f"  ⚠️ Remux ล้มเหลว (ข้ามเพราะไม่ได้เปิด transcode)")
                failed += 1
                continue

            # --- Step 3: Transcode fallback (VP9/AV1 → H.264) ---
            if os.path.exists(out_path):
                os.remove(out_path)

            logger.log(f"  🔄 Remux ล้มเหลว → กำลัง transcode เป็น H.264...")
            transcode_cmd = [
                ffmpeg, "-y", "-fflags", "+genpts+igndts",
                "-i", src,
                "-c:v", "libx264", "-preset", "fast", "-crf", "23",
                "-c:a", "aac", "-b:a", "192k",
                "-movflags", "+faststart",
                out_path
            ]
            proc = None
            try:
                proc = subprocess.Popen(transcode_cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
                logger.register_process(proc)
                _, stderr_data = proc.communicate(timeout=300)
                logger.unregister_process(proc)
                if proc.returncode == 0 and os.path.exists(out_path) and os.path.getsize(out_path) > 100 * 1024:
                    size_mb = round(os.path.getsize(out_path) / 1048576, 1)
                    logger.log(f"  ✅ Transcode สำเร็จ: {os.path.basename(out_path)} ({size_mb} MB)")
                    fixed += 1
                else:
                    err_snippet = stderr_data[-300:].decode("utf-8", errors="ignore").strip() if stderr_data else ""
                    logger.log(f"  ❌ Transcode ล้มเหลว: {err_snippet[-120:]}")
                    failed += 1
            except subprocess.TimeoutExpired:
                if proc:
                    proc.kill()
                    logger.unregister_process(proc)
                logger.log(f"  ❌ Timeout ขณะ transcode")
                failed += 1
            except Exception as e:
                if proc:
                    try:
                        logger.unregister_process(proc)
                    except Exception:
                        pass
                logger.log(f"  ❌ Error: {e}")
                failed += 1

        logger.log(f"\n[DONE] Repair เสร็จ! ✅ {fixed} สำเร็จ  ❌ {failed} ล้มเหลว")
        logger.log(f"       ไฟล์ที่ซ่อมแล้วอยู่ใน: {out_dir}")
        if fixed > 0:
            try:
                os.startfile(out_dir)
            except Exception:
                pass

    def _check_environment(self):
        gr = self.cfg.get("game_root", "")
        if os.path.exists(gr):
            self.lbl_game.configure(text=f"Target Game:  [OK] Found at {gr}", text_color="#2ecc71")
        else:
            self.lbl_game.configure(text=f"Target Game:  [NOT FOUND]", text_color="#e67e22")

        corelib = self.cfg.get("corelib_dll", "")
        if os.path.exists(corelib):
            self.lbl_vfs.configure(text="Native VFS Core (CoreLib.dll):  [OK] Ready", text_color="#2ecc71")
        else:
            self.lbl_vfs.configure(text="Native VFS Core (CoreLib.dll):  [NOT FOUND / Non-Mugen]", text_color="#e67e22")

        anime = self.cfg.get("animestudio_cli", "")
        if os.path.exists(anime):
            self.lbl_anime.configure(text="AnimeStudio Engine:  [OK] Ready", text_color="#2ecc71")
        else:
            self.lbl_anime.configure(text="AnimeStudio Engine:  [NOT FOUND]", text_color="#e67e22")

        vgm = self.cfg.get("vgmstream", "")
        ff = self.cfg.get("ffmpeg", "")
        if os.path.exists(vgm) and os.path.exists(ff):
            self.lbl_wwise.configure(text="Audio Decoders (vgmstream & ffmpeg):  [OK] Ready", text_color="#2ecc71")
        else:
            self.lbl_wwise.configure(text="Audio Decoders:  [PARTIAL OR MISSING]", text_color="#e67e22")

    def _browse_output(self):
        d = filedialog.askdirectory(initialdir=self.output_dir_var.get(), title="Select Output Folder")
        if d:
            self.output_dir_var.set(d)
            self.cfg["output_dir"] = d
            save_config(self.cfg)
            self.catalog = CutsceneCatalog(d, ffmpeg_path=self.cfg.get("ffmpeg"))
            self.player_engine = CutscenePlayerEngine(d, ffmpeg_path=self.cfg.get("ffmpeg"))
            self._apply_hsr_filters()
            self._reload_catalog()

    def open_output_folder(self):
        out = self.output_dir_var.get()
        os.makedirs(out, exist_ok=True)
        if sys.platform == "win32":
            os.startfile(out)
        else:
            subprocess.run(["open" if sys.platform == "darwin" else "xdg-open", out])

    def _calc_output_stats(self, out_dir: str) -> dict:
        """Scan output folder subdirectories to gather file counts and disk usage."""
        def get_dir_stats(path):
            if not os.path.exists(path):
                return 0, 0
            cnt = 0
            sz = 0
            for r, d, files in os.walk(path):
                for f in files:
                    cnt += 1
                    try:
                        sz += os.path.getsize(os.path.join(r, f))
                    except Exception:
                        pass
            return cnt, sz

        g_cnt, g_sz = get_dir_stats(os.path.join(out_dir, "videos", "generic"))
        a_v_cnt, a_v_sz = 0, 0
        for sub in ["gameplay_and_guides", "login"]:
            c, s = get_dir_stats(os.path.join(out_dir, "videos", sub))
            a_v_cnt += c
            a_v_sz += s

        aud_cnt, aud_sz = get_dir_stats(os.path.join(out_dir, "audio"))
        mod_cnt, mod_sz = get_dir_stats(os.path.join(out_dir, "models_and_textures"))
        dat_cnt, dat_sz = get_dir_stats(os.path.join(out_dir, "datamine"))
        tot_cnt, tot_sz = get_dir_stats(out_dir)

        return {
            "generic": {"cnt": g_cnt, "sz": g_sz, "fmt": format_size(g_sz)},
            "numpath": {"cnt": a_v_cnt, "sz": a_v_sz, "fmt": format_size(a_v_sz)},
            "audio": {"cnt": aud_cnt, "sz": aud_sz, "fmt": format_size(aud_sz)},
            "models": {"cnt": mod_cnt, "sz": mod_sz, "fmt": format_size(mod_sz)},
            "datamine": {"cnt": dat_cnt, "sz": dat_sz, "fmt": format_size(dat_sz)},
            "total": {"cnt": tot_cnt, "sz": tot_sz, "fmt": format_size(tot_sz)},
        }

    def _execute_purge_generic(self, out_dir: str, gen_stats: dict):
        """Purge only generic scanned videos from folder scans, keeping other extracted videos intact."""
        gen_dir = os.path.join(out_dir, "videos", "generic")
        self.log(f"[*] Deleting generic scanned videos in: {gen_dir} ...")
        if os.path.exists(gen_dir):
            shutil.rmtree(gen_dir, ignore_errors=True)

        cache_dir = os.path.join(out_dir, "videos", ".player_cache")
        if os.path.exists(cache_dir):
            shutil.rmtree(cache_dir, ignore_errors=True)

        self.catalog = CutsceneCatalog(out_dir, ffmpeg_path=self.cfg.get("ffmpeg"))
        self.player_engine = CutscenePlayerEngine(out_dir, ffmpeg_path=self.cfg.get("ffmpeg"))
        self._reload_catalog()

        freed_str = gen_stats["fmt"]
        cnt = gen_stats["cnt"]
        self.log(f"[CLEANED] Successfully deleted generic extracted assets! Freed {freed_str} ({cnt:,} files).")
        self.status_var.set(f"Deleted generic assets ({freed_str} freed)")
        self.status_lbl.configure(text_color="#2ecc71")
        self.progress_bar.set(0)

        messagebox.showinfo(
            "Purge Complete / ลบไฟล์สำเร็จ",
            f"✅ ลบไฟล์จากการสแกนทั่วไป (Generic Scanned Videos) เรียบร้อยแล้ว!\n\n"
            f"คืนพื้นที่: {freed_str}\n"
            f"จำนวนไฟล์ที่ลบ: {cnt:,} รายการ\n\n"
            f"🎬 ไฟล์คัตซีนและ asset อื่นๆ ใน output/ ยังคงอยู่ครบถ้วน!"
        )

    def _execute_purge_all(self, out_dir: str, tot_stats: dict):
        """Purge all extracted assets inside the output directory."""
        self.log(f"[*] Purging all extracted assets in: {out_dir} ...")

        for item in os.listdir(out_dir):
            item_path = os.path.join(out_dir, item)
            try:
                if os.path.isdir(item_path):
                    shutil.rmtree(item_path, ignore_errors=True)
                else:
                    os.remove(item_path)
            except Exception as e:
                self.log(f"[WARN] Failed to delete {item}: {e}")

        # Ensure empty output directory still exists
        os.makedirs(out_dir, exist_ok=True)

        self.catalog = CutsceneCatalog(out_dir, ffmpeg_path=self.cfg.get("ffmpeg"))
        self.player_engine = CutscenePlayerEngine(out_dir, ffmpeg_path=self.cfg.get("ffmpeg"))
        self._reload_catalog()

        freed_str = tot_stats["fmt"]
        cnt = tot_stats["cnt"]
        self.log(f"[CLEANED] Successfully purged all extracted assets! Cleared {cnt:,} files ({freed_str}).")
        self.status_var.set(f"Deleted {cnt:,} extracted files ({freed_str} freed)")
        self.status_lbl.configure(text_color="#2ecc71")
        self.progress_bar.set(0)

        messagebox.showinfo(
            "Purge Complete / ลบไฟล์สำเร็จ",
            f"✅ ลบสิ่งที่สกัดมาทั้งหมดเรียบร้อยแล้ว!\n\n"
            f"คืนพื้นที่: {freed_str}\n"
            f"จำนวนไฟล์ที่ลบ: {cnt:,} รายการ"
        )

    def purge_extracted_assets(self):
        """One-click manage and purge extracted assets inside the output directory."""
        if self.is_running:
            messagebox.showwarning("Task Busy", "An extraction job is currently running! Please stop it before deleting assets.\nกำลังมีงานสกัดไฟล์ทำงานอยู่ กรุณากดหยุดก่อนลบไฟล์")
            return

        out_dir = os.path.normpath(resolve_path(self.output_dir_var.get()))
        if not os.path.exists(out_dir):
            messagebox.showinfo("Directory Empty", f"Output folder does not exist:\n{out_dir}\nยังไม่มีโฟลเดอร์ผลลัพธ์")
            return

        # Safety check: prevent accidental deletion of critical system or user root directories!
        prohibited_roots = [
            os.path.normpath("C:\\"), os.path.normpath("D:\\"), os.path.normpath("E:\\"),
            os.path.normpath(os.environ.get("SystemRoot", "C:\\Windows")),
            os.path.normpath(os.path.expanduser("~")),
            os.path.normpath(os.path.join(os.path.expanduser("~"), "Desktop")),
            os.path.normpath(os.path.join(os.path.expanduser("~"), "Documents")),
            os.path.normpath(os.path.join(os.path.expanduser("~"), "Downloads")),
        ]
        if out_dir in prohibited_roots:
            messagebox.showerror("Action Prohibited", f"Safety Protection: Cannot purge root system or user directory:\n{out_dir}")
            return

        stats = self._calc_output_stats(out_dir)
        if stats["total"]["cnt"] == 0:
            messagebox.showinfo("No Files", f"No extracted assets found in:\n{out_dir}\nไม่มีไฟล์ที่ต้องลบในโฟลเดอร์นี้")
            return

        def handle_action(action: str):
            if action == "generic":
                self._execute_purge_generic(out_dir, stats["generic"])
            elif action == "all":
                self._execute_purge_all(out_dir, stats["total"])

        PurgeConfirmModal(self, out_dir, stats, handle_action)

    def log(self, message: str, progress: float = -1.0):
        self.after(0, self._append_log, message, progress)

    def _append_log(self, message: str, progress: float):
        self.log_text.insert("end", message + "\n")
        self.log_text.see("end")
        if progress >= 0.0:
            self.progress_bar.set(progress)

    def _clear_log(self):
        self.log_text.delete("1.0", "end")

    def _run_job(self, target_func, *, refresh_catalog=True, on_success=None):
        if self.is_running:
            messagebox.showwarning("Task Busy", "An extraction job is already running! Please wait or click 'STOP'.\nกำลังมีงานสกัดไฟล์ทำงานอยู่ กรุณารอหรือกดปุ่ม 'STOP'")
            return

        self.is_running = True
        self.status_var.set("Running...")
        self.status_lbl.configure(text_color="#e67e22")
        self.progress_bar.set(0)

        # Enable all stop buttons and highlight them in red
        for btn in self.stop_buttons:
            try:
                btn.configure(state="normal", fg_color="#c0392b", hover_color="#962d22", text="⏹️ STOP (หยุดการสกัด)")
            except Exception:
                pass

        logger = ProgressLogger(callback=self.log)
        self.current_logger = logger

        def worker():
            try:
                result = target_func(logger)
                if logger.is_cancelled:
                    self.after(0, lambda: self.status_var.set("Cancelled by User"))
                    self.after(0, lambda: self.status_lbl.configure(text_color="#e74c3c"))
                    self.after(0, lambda: self.log("[STOPPED] Extraction was cancelled by user."))
                else:
                    self.after(0, lambda: self.status_var.set("Completed Successfully"))
                    self.after(0, lambda: self.status_lbl.configure(text_color="#2ecc71"))
                    self.after(0, lambda: self.progress_bar.set(1.0))
                    if on_success is not None:
                        self.after(0, lambda: on_success(result))
                if refresh_catalog:
                    self.after(0, self._reload_catalog)
            except InterruptedJobError:
                self.after(0, lambda: self.status_var.set("Cancelled by User"))
                self.after(0, lambda: self.status_lbl.configure(text_color="#e74c3c"))
                self.after(0, lambda: self.log("[STOPPED] Extraction process aborted by user."))
                if refresh_catalog:
                    self.after(0, self._reload_catalog)
            except Exception as e:
                logger.log(f"[EXCEPTION] Task failed: {e}")
                self.after(0, lambda: self.status_var.set("Error"))
                self.after(0, lambda: self.status_lbl.configure(text_color="#e74c3c"))
            finally:
                self.is_running = False
                self.current_logger = None
                self.after(0, self._reset_stop_buttons)

        threading.Thread(target=worker, daemon=True).start()

    def stop_current_job(self):
        """Immediately stop the ongoing extraction job and terminate any active subprocesses."""
        if not self.is_running or not self.current_logger:
            return

        self.log("[!] Stop signal requested. Halting extraction processes...")
        self.status_var.set("Stopping...")
        self.status_lbl.configure(text_color="#e74c3c")

        for btn in self.stop_buttons:
            try:
                btn.configure(state="disabled", fg_color="#d35400", text="⏳ Stopping...")
            except Exception:
                pass

        self.current_logger.cancel()

    def _reset_stop_buttons(self):
        """Reset all stop buttons back to disabled state."""
        for btn in self.stop_buttons:
            try:
                btn.configure(state="disabled", fg_color="#343746", hover_color="#424659", text="⏹️ STOP (หยุดการสกัด)")
            except Exception:
                pass

    # Universal scanner callbacks
    def _scan_universal_videos(self):
        folder = filedialog.askdirectory(title="Select Any Game / Folder to Scan for Videos")
        if not folder:
            return
        def job(logger):
            v = VideoExtractor(
                self.cfg.get("streaming_assets", folder),
                self.output_dir_var.get(),
                ffmpeg_path=self.cfg.get("ffmpeg"),
                vgmstream_path=self.cfg.get("vgmstream"),
                logger=logger,
                lazy_load_usm=True,
                perf_logging=True,
            )
            v.scan_generic_directory(folder)
        self._run_job(job)

    def _on_usm_chapter_change(self, choice: str):
        if "Custom" in choice or "กำหนดคำค้นหาเอง" in choice:
            self.usm_custom_chap_entry.pack(side="left", padx=4)
        else:
            self.usm_custom_chap_entry.pack_forget()

    def _get_selected_usm_chapter(self) -> Optional[str]:
        val = getattr(self, "usm_chapter_var", None)
        if not val:
            return None
        txt = val.get()
        if "ทั้งหมด" in txt or "All" in txt:
            return None
        if "Chap00" in txt:
            return "chap00"
        if "Chap01" in txt:
            return "chap01"
        if "Chap02" in txt:
            return "chap02"
        if "Chap03" in txt:
            return "chap03"
        if "Chap04" in txt:
            return "chap04"
        if "Non-Chapter" in txt or "อื่นๆ" in txt:
            return "other"
        if "Custom" in txt or "กำหนดคำค้นหาเอง" in txt:
            custom_val = self.usm_custom_chap_var.get().strip()
            return custom_val if custom_val else None
        return None

    def _get_selected_usm_lang(self) -> str:
        val = getattr(self, "usm_lang_var", None)
        if not val:
            return "multi"
        txt = val.get()
        if "Chinese" in txt:
            return "cn"
        if "English" in txt:
            return "en"
        if "Japanese" in txt:
            return "jp"
        if "Korean" in txt:
            return "kr"
        return "multi"

    def _job_convert_all_usm(self, logger):
        target = self.cfg.get("streaming_assets") or self.game_root_var.get()
        v = VideoExtractor(
            target,
            self.output_dir_var.get(),
            ffmpeg_path=self.cfg.get("ffmpeg"),
            vgmstream_path=self.cfg.get("vgmstream"),
            logger=logger,
            lazy_load_usm=False,  # USM converter required immediately
            perf_logging=True,
        )
        pref = self._get_selected_usm_lang()
        chap = self._get_selected_usm_chapter()
        v.convert_all_usm(preferred_audio=pref, chapter_filter=chap)

    def _select_and_convert_usm(self):
        files = filedialog.askopenfilenames(
            title="Select USM Video Files to Decrypt and Convert",
            filetypes=[("CRI USM Files", "*.usm"), ("All Files", "*.*")]
        )
        if not files:
            return
        pref = self._get_selected_usm_lang()
        def job(logger):
            target = self.cfg.get("streaming_assets") or self.game_root_var.get()
            v = VideoExtractor(
                target,
                self.output_dir_var.get(),
                ffmpeg_path=self.cfg.get("ffmpeg"),
                vgmstream_path=self.cfg.get("vgmstream"),
                logger=logger,
                lazy_load_usm=False,  # USM converter required immediately
                perf_logging=True,
            )
            v.convert_all_usm(usm_files=list(files), preferred_audio=pref)
        self._run_job(job)

    def _scan_universal_audio(self):
        folder = filedialog.askdirectory(title="Select Any Game / Folder to Scan for Audio/SoundBanks")
        if not folder:
            return
        def job(logger):
            a = AudioExtractor(self.cfg.get("streaming_assets", folder), self.output_dir_var.get(), vgmstream_path=self.cfg["vgmstream"], ffmpeg_path=self.cfg.get("ffmpeg"), logger=logger)
            a.scan_generic_directory(folder)
        self._run_job(job)

    # Job implementations
    def _job_extract_videos(self, logger):
        target = self.cfg.get("streaming_assets") or self.game_root_var.get()
        v = VideoExtractor(
            target,
            self.output_dir_var.get(),
            ffmpeg_path=self.cfg.get("ffmpeg"),
            vgmstream_path=self.cfg.get("vgmstream"),
            logger=logger,
            lazy_load_usm=True,
            perf_logging=True,
        )
        numpath = os.path.join(target, "numPath")
        if os.path.exists(numpath):
            v.extract_all()
        else:
            game_folder = self.game_root_var.get() or target
            logger.log(f"[*] Auto-scanning target game folder for videos: {game_folder}...")
            v.scan_generic_directory(game_folder)

    def _job_upscale_videos(self, logger):
        target = self.cfg.get("streaming_assets") or self.game_root_var.get()
        v = VideoExtractor(
            target,
            self.output_dir_var.get(),
            ffmpeg_path=self.cfg.get("ffmpeg"),
            vgmstream_path=self.cfg.get("vgmstream"),
            logger=logger,
            lazy_load_usm=True,
            perf_logging=False,  # upscaling doesn't need perf logs
        )
        vid_dir = os.path.join(self.output_dir_var.get(), "videos")
        login_v = os.path.join(vid_dir, "login", "v02_login_bg.mp4")
        if os.path.exists(login_v):
            v.upscale_to_4k(login_v)
        gp_dir = os.path.join(vid_dir, "gameplay_and_guides")
        if os.path.exists(gp_dir):
            count = 0
            for root, _, files in os.walk(gp_dir):
                for f in files:
                    if f.endswith(".mp4"):
                        p = os.path.join(root, f)
                        if os.path.getsize(p) > 2 * 1024 * 1024:
                            v.upscale_to_4k(p)
                            count += 1
                            if count >= 3:
                                break
                if count >= 3:
                    break

    def _job_extract_models(self, logger):
        m = ModelExtractor(self.cfg["animestudio_cli"], self.cfg.get("dummy_dlls"), self.output_dir_var.get(), logger=logger)
        target = os.path.join(self.cfg.get("streaming_assets", self.game_root_var.get()), "Blocks")
        if not os.path.exists(target):
            target = self.game_root_var.get()
        m.extract_3d_models(target)

    def _job_extract_textures(self, logger):
        m = ModelExtractor(self.cfg["animestudio_cli"], self.cfg.get("dummy_dlls"), self.output_dir_var.get(), logger=logger)
        target = os.path.join(self.cfg.get("streaming_assets", self.game_root_var.get()), "Blocks")
        if not os.path.exists(target):
            target = self.game_root_var.get()
        m.extract_textures(target)

    def _job_extract_all_audio(self, logger):
        target = self.cfg.get("streaming_assets") or self.game_root_var.get()
        a = AudioExtractor(target, self.output_dir_var.get(), vgmstream_path=self.cfg["vgmstream"], ffmpeg_path=self.cfg.get("ffmpeg"), logger=logger)
        pck_map = a.find_pck_files()
        has_pcks = any(len(files) > 0 for files in pck_map.values())
        if has_pcks:
            a.extract_all()
        else:
            game_folder = self.game_root_var.get() or target
            logger.log(f"[*] Scanning target game folder for Wwise audio archives (.pck, .bnk, .wem): {game_folder}...")
            a.scan_generic_directory(game_folder)

    def _job_extract_audio_cat(self, cat, logger):
        target = self.cfg.get("streaming_assets") or self.game_root_var.get()
        a = AudioExtractor(target, self.output_dir_var.get(), vgmstream_path=self.cfg["vgmstream"], ffmpeg_path=self.cfg.get("ffmpeg"), logger=logger)
        a.extract_category(cat)

    def _job_extract_datamine(self, logger):
        target = self.cfg.get("streaming_assets") or self.game_root_var.get()
        corelib = self.cfg.get("corelib_dll", "")
        if os.path.exists(corelib):
            d = DatamineExtractor(target, corelib, self.output_dir_var.get(), logger=logger)
            d.export_all()
        else:
            logger.log("[SKIP] CoreLib native bridge not present for this game engine. Skipping VFS dump.")

    def _job_dump_vfs(self, logger):
        target = self.cfg.get("streaming_assets") or self.game_root_var.get()
        corelib = self.cfg.get("corelib_dll", "")
        if os.path.exists(corelib):
            d = DatamineExtractor(target, corelib, self.output_dir_var.get(), logger=logger)
            d.dump_vfs_manifest()
        else:
            logger.log("[SKIP] CoreLib.dll not found. Native VFS dumping is only applicable for games with CoreLib.")

    def _job_export_world(self, logger):
        target = self.cfg.get("streaming_assets") or self.game_root_var.get()
        corelib = self.cfg.get("corelib_dll", "")
        d = DatamineExtractor(target, corelib, self.output_dir_var.get(), logger=logger)
        d.export_world_data()

    def start_extract_all(self):
        def all_worker(logger):
            logger.log("==============================================")
            logger.log("   INFINITELAYGU EXTRACTOR - ALL-IN-ONE PIPELINE")
            logger.log("==============================================")
            logger.log("[STAGE 1/4] Extracting Game Videos...")
            self._job_extract_videos(logger)
            logger.check_cancelled()

            logger.log("\n[STAGE 2/4] Extracting Voiceovers & BGM...")
            self._job_extract_all_audio(logger)
            logger.check_cancelled()

            logger.log("\n[STAGE 3/4] Extracting 3D Models & Textures...")
            animestudio = self.cfg.get("animestudio_cli", "")
            if os.path.exists(animestudio):
                target_sa = self.cfg.get("streaming_assets") or self.game_root_var.get()
                blocks_path = os.path.join(target_sa, "Blocks")
                m = ModelExtractor(animestudio, self.cfg.get("dummy_dlls"), self.output_dir_var.get(), logger=logger)
                target = blocks_path if os.path.exists(blocks_path) else target_sa
                m.extract_all_types(target)
            else:
                logger.log("[SKIP] AnimeStudio engine not found. Skipping 3D models.")
            logger.check_cancelled()

            corelib = self.cfg.get("corelib_dll", "")
            if os.path.exists(corelib):
                logger.log("\n[STAGE 4/4] Exporting Datamine Tables & VFS...")
                self._job_extract_datamine(logger)
            else:
                logger.log("\n[STAGE 4/4] Datamine manifest not applicable for current game engine (Skipped).")
            logger.check_cancelled()

            logger.log("\n[SUCCESS] Universal extraction completed successfully!")

        self._run_job(all_worker)

def main():
    app = InfiniteLayguApp()
    app.mainloop()

if __name__ == "__main__":
    main()
