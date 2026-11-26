# LayGu Viewer

[ภาษาไทย](../README.md) | **English**

A Windows app for browsing the CRI USM cutscenes of Honkai: Star Rail and Honkai: Nexus Anima.
Open it and every cutscene on your machine is there with a thumbnail. Click one to watch it, switch the voice language while it plays, and after a game update the app rescans on its own and marks what the patch added or changed.

This version is a rewrite in Rust + Tauri. The earlier Python/Tkinter app stuttered when scrolling through large libraries.

![Honkai: Star Rail library](screenshots/library-hsr.jpg)

<table>
  <tr>
    <td width="50%"><img src="screenshots/player.jpg" alt="In-app player" /></td>
    <td width="50%"><img src="screenshots/library-nexus-anima.jpg" alt="Honkai: Nexus Anima library" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Player: switch voice language, shows VideoID and key source</sub></td>
    <td align="center"><sub>Nexus Anima: 51 cutscenes, file names are hashes</sub></td>
  </tr>
</table>

## Supported games

| Game | Tested with | Details |
|---|---|---|
| Honkai: Star Rail | 1,236 files (v4.7) | legacy mask, VideoAES (AES-128-CTR), HCA/ADX audio in 4 languages |
| Honkai: Nexus Anima | 51 files (v0.75) | VP9 + 4 ADX tracks, not encrypted |

## What it does

**Finds the games.** Looks for `StarRail.exe` / `NexusAnima.exe` under HoYoPlay and Program Files on every drive and reads the version from `config.ini`. You can set the path yourself in Settings.

**Tracks patches.** The app remembers every file it has seen. When a `.usm` file or `config.ini` changes, it rescans within about 3 seconds, tags files NEW / UPDATED and offers a "New this patch" filter.
On the first run it uses file timestamps to tell which batch arrived with the latest patch. Older HSR files get their version from `keys_latest.json` when it is available.

**Smooth grid.** Only the rows on screen are rendered. Thumbnails are made in the background, visible ones first, and cached.

**In-app playback.** Decrypts and muxes to MP4 (H.264/AAC) or WebM (VP9/Opus). Switching the voice language keeps the playback position. Results are cached, with a size limit.

**Export.** Press "Select", then click cards (Shift-click for a range), or use "Select all shown" / "Select new only", then Export.
The export dialog remembers the last folder, lets you pick MP4 or MKV and can skip files that already exist. Exported files carry every audio language with language metadata.

**Decryption keys.** Same key sources and name-matching rules as the old Python tool (runtime capture, AES catalog, user import, keys_latest, bundled). There is a button to update keys from online (hoyo-files `hkrpg_keys.json`) and you can import key files in JSON.
An external AES key is only used after the first packet decrypts to an H.264 start code. When several legacy keys are possible, each is tried with ffmpeg `-err_detect explode` and the one that decodes cleanly wins.

**Languages.** Thai and English.

## Getting started

Requirements:

- Windows 10/11 (WebView2 ships with Windows 11)
- `ffmpeg.exe` built with `libopus`, and `vgmstream-cli.exe`

The app looks for ffmpeg/vgmstream in this order: the path in Settings, a `tools\` folder next to the exe, `%LOCALAPPDATA%\LayguViewer\tools\`, this project's `config.json`, Preload Peeking's vgmstream.

### Build

```powershell
cd viewer\app
npm install
npx tauri build
```

Output: `viewer\target\release\laygu-viewer.exe`, a single file of about 12 MB with no installer.
For development use `npx tauri dev`.

### App data

Stored in `%APPDATA%\com.laygu.viewer\`

| File | Purpose |
|---|---|
| `settings.json` | Settings, including the export folder and format |
| `library-hsr.json`, `library-nexus_anima.json` | Per-version file history; delete to start tracking again |
| `thumbs\`, `cache\` | Thumbnails and decoded videos; can be cleared in Settings |
| `keys\` | Imported keys (`hsr-user-keys.json`) and the downloaded catalog (`hkrpg_keys.json`) |

When the exe runs from inside this repo it also reads keys from the project root (`assets/usm_keys.json`, `keys_latest.json`, `assets/usm_aes_catalog.json`, `output/videos/runtime_video_keys.jsonl`).

## Layout

```
viewer/
├─ crates/usm-core        USM demux, Sofdec2 mask, VideoAES CTR, PBKDF2, key resolver,
│                         game adapters, library diff, ffmpeg/vgmstream pipeline
├─ crates/usm-cli         Test CLI: usm scan|index|inspect|demux|export|thumb|keystat
├─ app/src-tauri          Tauri backend: state, thumbnails, watcher, commands
├─ app/src                React 19 + Tailwind v4 UI
└─ tests/python_oracle.py Compares output with the old Python decryptor
```

### Correctness

`usm demux` produces the same sha1 for every elementary stream as `tests/python_oracle.py`, byte for byte, on 6 sample files: HSR legacy VP9 + 4×ADX, catalog AES, runtime-capture AES, a Persistent file, a plain file and a Nexus Anima file.

```powershell
$env:LAYGU_FFMPEG = "path\to\ffmpeg.exe"
python viewer\tests\python_oracle.py <file.usm>
viewer\target\release\usm.exe demux <file.usm> <out_dir> --keys .
```

`usm index hsr --keys .` on a v4.7 install: 1,236 files, 134 VideoAES (all keyed), 792 legacy, 310 plain.

## Limitations

- New-patch HSR VideoAES cutscenes show as missing a key until the online catalog has it, or you import it.
- Nexus Anima has no readable name table. Everything that would hold names (all 430 asset bundles, `global-metadata.dat`, `VideoDownloadManifest.bin`) is encrypted, so files show as hashes.
- The language of Nexus Anima audio tracks 1–4 is unknown. You can name them in Settings.
- HSR files installed together in one go cannot be told apart by version from their timestamps.
- ffmpeg 3.4 works, but a newer build is recommended.

## Old Python tool

The Python code (`app.py`, `core/`, `tools/`) stays in the repo as a reference for correctness checks. It still runs with `run_app.bat` but is no longer developed.

## License

[LGPL-3.0](../LICENSE)
