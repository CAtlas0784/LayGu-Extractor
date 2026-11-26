# LayGu Viewer — Honkai Cutscene Viewer

> แอปเปิดดูคัตซีน (CRI USM) ของเกมตระกูล **Honkai** แบบอัตโนมัติ — เปิดแอปแล้วเจอคัตซีนทั้งหมดพร้อมภาพตัวอย่าง กดดูได้ทันทีพร้อมเสียงพากย์ทุกภาษา และเมื่อเกมอัปเดต แอปจะสแกนใหม่เองแล้วติดป้าย **ใหม่ / อัปเดต** ให้คัตซีนของแพตช์นั้น
>
> เขียนใหม่ทั้งหมดด้วย **Rust + Tauri** (เดิมเป็น Python/Tkinter ที่เลื่อนแล้วกระตุก) — กริดแบบ virtualized เลื่อนลื่นแม้มีหลายพันไฟล์

![คลังคัตซีน Honkai: Star Rail](docs/screenshots/library-hsr.jpg)

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/player.jpg" alt="เล่นคัตซีนพร้อมสลับเสียงพากย์ 4 ภาษา" /></td>
    <td width="50%"><img src="docs/screenshots/library-nexus-anima.jpg" alt="คลังคัตซีน Honkai: Nexus Anima" /></td>
  </tr>
  <tr>
    <td align="center"><sub>ตัวเล่นในแอป — สลับภาษาเสียงได้, แสดง VideoID และที่มาของคีย์</sub></td>
    <td align="center"><sub>Honkai: Nexus Anima — 51 คัตซีน (ชื่อไฟล์เป็น hash)</sub></td>
  </tr>
</table>

| เกม | สถานะ | หมายเหตุ |
|---|---|---|
| **Honkai: Star Rail** | ✅ รองรับเต็ม | 1,236 ไฟล์ (v4.7) — legacy mask, VideoAES (AES-128-CTR), เสียง HCA/ADX 4 ภาษา |
| **Honkai: Nexus Anima** | ✅ รองรับ | 51 ไฟล์ (v0.75) — VP9 + ADX 4 แทร็ก, ไม่เข้ารหัส, ชื่อไฟล์เป็น hash |

---

## ✨ ฟีเจอร์

- **ตรวจหาเกมอัตโนมัติ** — หา `StarRail.exe` / `NexusAnima.exe` ในโฟลเดอร์ HoYoPlay / Program Files ทุกไดรฟ์ อ่านเวอร์ชันจาก `config.ini` (ตั้ง path เองได้ในหน้าตั้งค่า)
- **ติดตามทุกแพตช์อัตโนมัติ** — จำทุกไฟล์ที่เคยเห็นไว้ใน library ของแต่ละเกม เมื่อเกมอัปเดต (ไฟล์ `.usm` หรือ `config.ini` เปลี่ยน) แอปจะสแกนใหม่เองภายใน ~3 วินาที แล้วแจ้งเตือน "พบคัตซีนใหม่ N ไฟล์" พร้อมติดป้าย **NEW / UPDATED** และตัวกรอง *ใหม่ในแพตช์นี้*
  - ไฟล์ HSR เก่าจะได้เวอร์ชันที่เริ่มมีไฟล์นั้นจากฐานคีย์ `keys_latest.json` (เช่น `0.7`, `2.3`) จึงกรองตามเวอร์ชันได้ตั้งแต่วันแรก
- **กริดภาพตัวอย่างลื่นไหล** — render เฉพาะแถวที่มองเห็น, ภาพตัวอย่างสร้างเบื้องหลัง (ของที่อยู่บนจอก่อน แล้วค่อยทยอยทั้งคลัง) และแคชไว้ถาวร
- **เล่นในแอป** — ถอดรหัส + รวมเสียงเป็น MP4 (H.264/AAC) หรือ WebM (VP9/Opus) แล้วเล่นด้วย `<video>` ปกติ สลับภาษาเสียงได้ระหว่างดู (เล่นต่อจากเวลาเดิม) แคชผลไว้ จำกัดขนาดได้
- **ส่งออก** — เลือกหลายไฟล์ (Ctrl/Shift-click) แล้วส่งออก MP4 ที่มีเสียงทุกภาษาพร้อม metadata ภาษา, มีแถบความคืบหน้า/ยกเลิกได้
- **คีย์ถอดรหัส** — ใช้แหล่งคีย์และกฎจับคู่ชื่อเดียวกับเวอร์ชัน Python (runtime capture → AES catalog → user import → keys_latest → bundled) + ปุ่ม *อัปเดตคีย์จากออนไลน์* (hoyo-files `hkrpg_keys.json`) และนำเข้าไฟล์คีย์ JSON ได้หลายรูปแบบ
  - คีย์ AES จากภายนอกต้องผ่าน oracle (ถอดแพ็กเก็ตแรกแล้วต้องเจอ H.264 start code) ก่อนใช้งานจริง, คีย์ legacy หลายตัวเลือกจะถูก probe ด้วย ffmpeg `-err_detect explode` แล้วเลือกตัวที่ถอดได้สะอาด
- **ภาษาไทย / English**, ธีมมืดแบบ AstralOS (เดียวกับ Celestia Peeking)

## 🚀 เริ่มใช้งาน

### สิ่งที่ต้องมี
- Windows 10/11 (มี WebView2 อยู่แล้วใน Windows 11)
- `ffmpeg.exe` (ต้องมี `libopus`) และ `vgmstream-cli.exe` — แอปหาให้อัตโนมัติจาก: ค่าที่ตั้งในแอป → โฟลเดอร์ `tools\` ข้าง exe → `%LOCALAPPDATA%\LayguViewer\tools\` → `config.json` ของโปรเจกต์นี้ → vgmstream ของ Preload Peeking

### Build
```powershell
cd viewer\app
npm install
npx tauri build
```
ไฟล์ที่ได้: `viewer\target\release\laygu-viewer.exe` (ไฟล์เดียว ~12 MB, ไม่ต้องติดตั้ง)

ระหว่างพัฒนา: `npx tauri dev`

### ข้อมูลของแอป
ทุกอย่างอยู่ที่ `%APPDATA%\com.laygu.viewer\`
- `settings.json` — ค่าตั้งค่า
- `library-hsr.json`, `library-nexus_anima.json` — ประวัติไฟล์ต่อเวอร์ชัน (ลบทิ้ง = เริ่มติดตามใหม่)
- `thumbs\`, `cache\` — ภาพตัวอย่างและวิดีโอที่ถอดแล้ว (ล้างได้จากหน้าตั้งค่า)
- `keys\` — คีย์ที่นำเข้า (`hsr-user-keys.json`) และ catalog ที่ดาวน์โหลด (`hkrpg_keys.json`)

แอปยังอ่านคีย์จากรากโปรเจกต์นี้ด้วย (`assets/usm_keys.json`, `keys_latest.json`, `assets/usm_aes_catalog.json`, `output/videos/runtime_video_keys.jsonl`) เมื่อรัน exe จากใน repo

## 🧱 โครงสร้าง

```
viewer/
├─ crates/usm-core     # Rust: USM demux, Sofdec2 mask, VideoAES CTR, PBKDF2, key resolver,
│                      #       game adapters, library diff, ffmpeg/vgmstream pipeline
├─ crates/usm-cli      # CLI ทดสอบ: usm scan|index|inspect|demux|export|thumb|keystat
├─ app/src-tauri       # Tauri backend: state, thumbnail workers, watcher, commands
├─ app/src             # React 19 + Tailwind v4 UI (virtualized grid, player, settings)
└─ tests/python_oracle.py   # oracle เทียบกับตัวถอดรหัส Python เดิม
```

### ความถูกต้อง (parity กับเวอร์ชัน Python)
`usm demux` เทียบกับ `tests/python_oracle.py` — sha1 ของทุก elementary stream ตรงกันทุกไบต์ใน 6 ไฟล์ตัวอย่าง (HSR legacy VP9 + ADX×4, AES จาก catalog, AES จาก runtime capture, ไฟล์ใน Persistent, ไฟล์ plain, Nexus Anima)

```powershell
$env:LAYGU_FFMPEG = "path\to\ffmpeg.exe"
python viewer\tests\python_oracle.py <file.usm>
viewer\target\release\usm.exe demux <file.usm> <out_dir> --keys .
```

`usm index hsr --keys .` บน install v4.7: 1,236 ไฟล์ — VideoAES 134 (มีคีย์ครบ), legacy 792, plain 310

## ⚠️ ข้อจำกัดที่รู้อยู่
- คัตซีน HSR แบบ VideoAES ของแพตช์ใหม่จะขึ้น **ไม่มีคีย์** จนกว่า catalog ออนไลน์จะมีคีย์ หรือจะนำเข้าคีย์เอง
- Nexus Anima: ชื่อไฟล์เป็น hash (ไม่มีตารางชื่อที่อ่านได้) และยังไม่ทราบว่าแทร็กเสียง 1–4 เป็นภาษาอะไร — ตั้งชื่อแทร็กเองได้ในหน้าตั้งค่า
- ffmpeg 3.4 รุ่นเก่าใช้ได้ แต่แนะนำรุ่นใหม่กว่า

---

## 📦 เครื่องมือเดิม (Python, legacy)
โค้ด Python เดิม (`app.py`, `core/`, `tools/`) ยังอยู่ใน repo เป็น reference/oracle สำหรับตรวจความถูกต้อง — รันได้ด้วย `run_app.bat` แต่จะไม่พัฒนาต่อ

## License
[LGPL-3.0](LICENSE)
