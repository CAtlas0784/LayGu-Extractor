# LayGu Viewer

**ภาษาไทย** | [English](docs/README.en.md)

แอปสำหรับเปิดดูคัตซีน (CRI USM) ของ Honkai: Star Rail และ Honkai: Nexus Anima บน Windows
เปิดแอปแล้วจะเห็นคัตซีนทั้งหมดในเครื่องพร้อมภาพตัวอย่าง กดดูได้เลย สลับเสียงพากย์ได้ และพอเกมอัปเดต แอปจะสแกนใหม่เองแล้วบอกว่าแพตช์นี้มีอะไรเพิ่มหรือเปลี่ยน

เวอร์ชันนี้เขียนใหม่ด้วย Rust + Tauri แทนตัวเดิมที่เป็น Python/Tkinter ซึ่งเลื่อนแล้วกระตุกเมื่อมีไฟล์เยอะ

![คลังคัตซีน Honkai: Star Rail](docs/screenshots/library-hsr.jpg)

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/player.jpg" alt="ตัวเล่นในแอป" /></td>
    <td width="50%"><img src="docs/screenshots/library-nexus-anima.jpg" alt="คลังคัตซีน Honkai: Nexus Anima" /></td>
  </tr>
  <tr>
    <td align="center"><sub>ตัวเล่น: สลับภาษาเสียงได้ แสดง VideoID และที่มาของคีย์</sub></td>
    <td align="center"><sub>Nexus Anima: 51 คัตซีน ชื่อไฟล์เป็น hash</sub></td>
  </tr>
</table>

## เกมที่รองรับ

| เกม | ไฟล์ที่ทดสอบ | รายละเอียด |
|---|---|---|
| Honkai: Star Rail | 1,236 ไฟล์ (v4.7) | legacy mask, VideoAES (AES-128-CTR), เสียง HCA/ADX 4 ภาษา |
| Honkai: Nexus Anima | 51 ไฟล์ (v0.75) | VP9 + ADX 4 แทร็ก ไม่เข้ารหัส |

## ทำอะไรได้บ้าง

**หาเกมเอง** ค้นหา `StarRail.exe` / `NexusAnima.exe` ในโฟลเดอร์ HoYoPlay และ Program Files ทุกไดรฟ์ แล้วอ่านเวอร์ชันจาก `config.ini` ถ้าหาไม่เจอก็ตั้ง path เองได้ในหน้าตั้งค่า

**ติดตามแพตช์** แอปจำทุกไฟล์ที่เคยเห็นไว้ในเครื่อง เมื่อไฟล์ `.usm` หรือ `config.ini` เปลี่ยน จะสแกนใหม่ภายในราว 3 วินาที ติดป้าย NEW / UPDATED และมีตัวกรอง "ใหม่ในแพตช์นี้"
ครั้งแรกที่เปิด แอปดูจากเวลาของไฟล์ว่าชุดไหนมากับแพตช์ล่าสุด ส่วนไฟล์ HSR เก่าจะได้เวอร์ชันจาก `keys_latest.json` ถ้ามี

**กริดที่เลื่อนลื่น** สร้างเฉพาะแถวที่อยู่บนจอ ภาพตัวอย่างทำเบื้องหลัง (ของที่เห็นอยู่ก่อน) และเก็บแคชไว้

**เล่นในแอป** ถอดรหัสแล้วรวมเสียงเป็น MP4 (H.264/AAC) หรือ WebM (VP9/Opus) สลับภาษาเสียงระหว่างดูได้โดยเล่นต่อจากเวลาเดิม ผลลัพธ์เก็บแคชไว้และจำกัดขนาดได้

**ส่งออก** กดปุ่ม "เลือกหลายรายการ" แล้วคลิกการ์ด (Shift-คลิกเพื่อเลือกเป็นช่วง) หรือใช้ "เลือกทั้งหมดที่แสดง" / "เลือกเฉพาะใหม่" จากนั้นกดส่งออก
หน้าต่างส่งออกจำโฟลเดอร์ล่าสุดไว้ เลือก MP4 หรือ MKV ได้ และข้ามไฟล์ที่มีอยู่แล้วได้ ไฟล์ที่ได้มีเสียงครบทุกภาษาพร้อม metadata ภาษา

**คีย์ถอดรหัส** ลำดับแหล่งคีย์และกฎจับคู่ชื่อเหมือนตัว Python เดิม (runtime capture, AES catalog, user import, keys_latest, bundled) มีปุ่มอัปเดตคีย์จากออนไลน์ (`hkrpg_keys.json` ของ hoyo-files) และนำเข้าไฟล์คีย์ JSON ได้
คีย์ AES จากภายนอกต้องถอดแพ็กเก็ตแรกแล้วเจอ H.264 start code ก่อนถึงจะใช้ ส่วนคีย์ legacy ที่มีหลายตัวเลือกจะลองถอดด้วย ffmpeg `-err_detect explode` แล้วเลือกตัวที่ไม่มี error

**ภาษา** ไทยและอังกฤษ

## เริ่มใช้งาน

ต้องมี

- Windows 10/11 (Windows 11 มี WebView2 อยู่แล้ว)
- `ffmpeg.exe` ที่มี `libopus` และ `vgmstream-cli.exe`

แอปหา ffmpeg/vgmstream ตามลำดับนี้: ค่าในหน้าตั้งค่า, โฟลเดอร์ `tools\` ข้าง exe, `%LOCALAPPDATA%\LayguViewer\tools\`, `config.json` ของโปรเจกต์นี้, vgmstream ของ Preload Peeking

### Build

```powershell
cd viewer\app
npm install
npx tauri build
```

ได้ไฟล์ `viewer\target\release\laygu-viewer.exe` ไฟล์เดียว ประมาณ 12 MB ไม่ต้องติดตั้ง
ระหว่างพัฒนาใช้ `npx tauri dev`

### ข้อมูลของแอป

เก็บที่ `%APPDATA%\com.laygu.viewer\`

| ไฟล์ | ใช้ทำอะไร |
|---|---|
| `settings.json` | ค่าตั้งค่า รวมถึงโฟลเดอร์และรูปแบบไฟล์ส่งออก |
| `library-hsr.json`, `library-nexus_anima.json` | ประวัติไฟล์ต่อเวอร์ชัน ลบทิ้งเพื่อเริ่มติดตามใหม่ |
| `thumbs\`, `cache\` | ภาพตัวอย่างและวิดีโอที่ถอดแล้ว ล้างได้จากหน้าตั้งค่า |
| `keys\` | คีย์ที่นำเข้า (`hsr-user-keys.json`) และ catalog ที่ดาวน์โหลด (`hkrpg_keys.json`) |

ถ้ารัน exe จากใน repo แอปจะอ่านคีย์จากรากโปรเจกต์ด้วย (`assets/usm_keys.json`, `keys_latest.json`, `assets/usm_aes_catalog.json`, `output/videos/runtime_video_keys.jsonl`)

## โครงสร้าง

```
viewer/
├─ crates/usm-core        USM demux, Sofdec2 mask, VideoAES CTR, PBKDF2, key resolver,
│                         game adapters, library diff, ffmpeg/vgmstream pipeline
├─ crates/usm-cli         CLI สำหรับทดสอบ: usm scan|index|inspect|demux|export|thumb|keystat
├─ app/src-tauri          Tauri backend: state, ภาพตัวอย่าง, watcher, commands
├─ app/src                UI ด้วย React 19 + Tailwind v4
└─ tests/python_oracle.py เทียบผลกับตัวถอดรหัส Python เดิม
```

### ตรวจความถูกต้อง

`usm demux` ให้ sha1 ของทุก elementary stream ตรงกับ `tests/python_oracle.py` ทุกไบต์ ใน 6 ไฟล์ตัวอย่าง: HSR legacy VP9 + ADX×4, AES จาก catalog, AES จาก runtime capture, ไฟล์ใน Persistent, ไฟล์ plain และ Nexus Anima

```powershell
$env:LAYGU_FFMPEG = "path\to\ffmpeg.exe"
python viewer\tests\python_oracle.py <file.usm>
viewer\target\release\usm.exe demux <file.usm> <out_dir> --keys .
```

`usm index hsr --keys .` กับเกม v4.7 ได้ 1,236 ไฟล์: VideoAES 134 (มีคีย์ครบ), legacy 792, plain 310

## ข้อจำกัด

- คัตซีน HSR แบบ VideoAES ของแพตช์ใหม่จะขึ้นว่าไม่มีคีย์ จนกว่า catalog ออนไลน์จะมีคีย์ หรือนำเข้าคีย์เอง
- Nexus Anima ไม่มีตารางชื่อที่อ่านได้ ข้อมูลที่น่าจะมีชื่อ (asset bundle ทั้ง 430 ไฟล์, `global-metadata.dat`, `VideoDownloadManifest.bin`) ถูกเข้ารหัสทั้งหมด จึงแสดงเป็น hash
- ยังไม่รู้ว่าแทร็กเสียง 1–4 ของ Nexus Anima เป็นภาษาอะไร ตั้งชื่อเองได้ในหน้าตั้งค่า
- ไฟล์ HSR ที่ติดตั้งพร้อมกันในครั้งเดียวแยกเวอร์ชันจากเวลาไฟล์ไม่ได้
- ใช้ ffmpeg 3.4 ได้ แต่แนะนำรุ่นใหม่กว่า

## เครื่องมือ Python เดิม

โค้ด Python (`app.py`, `core/`, `tools/`) ยังอยู่ใน repo ไว้เป็นตัวอ้างอิงสำหรับตรวจความถูกต้อง รันได้ด้วย `run_app.bat` แต่จะไม่พัฒนาต่อ

## License

[LGPL-3.0](LICENSE)
