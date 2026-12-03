<div align="center">

<img src="icon.png" width="96" alt="LayGu Viewer" />

# LayGu Viewer

Watch the CRI USM cutscenes already on your PC. No extracting, no waiting for someone else to upload them.

[![Windows](https://img.shields.io/badge/Windows-10%20%7C%2011-0b0b0c?style=flat-square)](#getting-started)
[![Rust](https://img.shields.io/badge/Rust-Tauri%202-e3b45c?style=flat-square)](../viewer)
[![License](https://img.shields.io/badge/license-LGPL--3.0-0b0b0c?style=flat-square)](../LICENSE)

[ภาษาไทย](../README.md) · **English**

</div>

![Star Rail library](screenshots/library-hsr.jpg)

Open the app and every cutscene on your machine is there with a thumbnail. Click a card to watch it and switch the voice language while it plays.
When the game updates, the app notices the changed files within seconds and tags them **NEW** / **UPDATED**.

<table>
  <tr>
    <td width="50%"><img src="screenshots/player.jpg" alt="Player" /></td>
    <td width="50%"><img src="screenshots/library-nexus-anima.jpg" alt="Nexus Anima library" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Four voice languages, switching keeps your place</sub></td>
    <td align="center"><sub>Nexus Anima support (VP9 + ADX)</sub></td>
  </tr>
</table>

## Getting started

Double-click **`LayGu Viewer.bat`** in the repository root. The first run builds the app (needs [Node.js](https://nodejs.org) and [Rust](https://rustup.rs)); after that it opens straight away.

You also need `ffmpeg.exe` (with `libopus`) and `vgmstream-cli.exe`, placed in `viewer\target\release\tools\` or `%LOCALAPPDATA%\LayguViewer\tools\`, or set their paths in Settings.

The app finds the games itself under HoYoPlay and Program Files on every drive.

## Features

| | |
|---|---|
| **Patch tracking** | Remembers every file it has seen, rescans when game files change, tags and filters what is new |
| **Smooth grid** | Renders only the rows on screen, so thousands of files scroll cleanly; thumbnails are built in the background and cached |
| **Built-in player** | Decrypts and plays as MP4 / WebM, switch audio instantly |
| **Music page** | Every track from the game's Wwise packages: play it in the app, name it, export FLAC / WAV, and see which cutscenes use it and when |
| **Batch export** | Select mode with select all / select new, MP4 or MKV with every audio language, skips files already exported |
| **Decryption keys** | Legacy mask and VideoAES (AES-128-CTR); every key is checked against the first packet before use |
| **Subtitles** | Read from the installed game, shown in the game's own font, any installed language; embed in MKV / MP4 or save as .srt |
| **Two languages** | Thai / English |

| Game | Files | Format |
|---|---|---|
| Honkai: Star Rail | 1,236 (v4.7) | H.264 · HCA/ADX in 4 languages · legacy mask / VideoAES |
| Genshin Impact | 279 (v7.2) | VP9 · 4 languages · subtitles for 261 cutscenes in 15 languages |
| Zenless Zone Zero | 1,506 (v3.4) | Silent files; the app assembles the sound from the game's packages · subtitles for 169 cutscenes in 13 languages |
| Honkai: Nexus Anima | 51 (v0.75) | VP9 · 4 ADX tracks · not encrypted |

## Music in cutscenes

**Zenless Zone Zero**: the game data says which sounds each cutscene plays, so nothing has to be analysed.

The other games mix their music into the video and have no table saying which cutscene uses which track, so the app works it out: it listens to every cutscene and compares it with every music track using audio fingerprints (the idea behind Shazam). This runs in the background after a scan, and later patches only analyse the files that changed.

- Star Rail: 1,201 tracks (32 hours) from `Music*.pck`; the first run takes about 10 minutes
- Nexus Anima: 195 tracks from `*Stream*.pck`
- Cutscenes whose score is mixed straight into the video (not taken from the music packages) show no tracks

## Limitations

- **VideoAES keys for new Star Rail patches** are sent by the game server at login and are not in the game files. For now the app uses keys it already has, with hoyo-files as the fallback.
- **Nexus Anima cutscene names**: the data that holds them (all 430 asset bundles and the metadata) is encrypted, so files show as hashes.
- The language of each Nexus Anima audio track is unknown; you can name them in Settings.
- **Track names**: the game files store music by numeric ID only, so tracks show as `BGM <id>` until you name them.

<details>
<summary><b>For developers</b></summary>

### Build

```powershell
cd viewer\app
npm install
npx tauri build      # viewer\target\release\laygu-viewer.exe (~12 MB)
npx tauri dev        # development mode
```

### Repository layout

```
LayGu Viewer.bat   opens the app
viewer/            Rust + Tauri app
  crates/usm-core    USM demux, Sofdec2 mask, VideoAES, key resolver, library diff
  crates/usm-cli     usm scan | index | inspect | demux | export | thumb | keystat
  app/               Tauri backend + React 19 UI
assets/            keys and the VideoConfig table the app reads
legacy/            the original Python tool, kept as a correctness oracle
docs/              this README and screenshots
```

### App data

`%APPDATA%\com.laygu.viewer\` holds `settings.json`, per-game file history (`library-*.json`), `thumbs\`, `cache\` and `keys\`.

### Correctness

`usm demux` matches the original Python decryptor's sha1 on every stream across 6 sample files (legacy, AES catalog, AES runtime, Persistent, plain, Nexus Anima).

```powershell
python viewer\tests\python_oracle.py <file.usm>
viewer\target\release\usm.exe demux <file.usm> <out_dir> --keys .
```

</details>

## License

[LGPL-3.0](../LICENSE)
