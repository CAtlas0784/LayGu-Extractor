<div align="center">

<img src="docs/icon.png" width="96" alt="LayGu Viewer" />

# LayGu Viewer

ดูคัตซีน CRI USM ในเครื่องได้ทันที ไม่ต้องแตกไฟล์ ไม่ต้องรอใครอัปโหลด

[![Windows](https://img.shields.io/badge/Windows-10%20%7C%2011-0b0b0c?style=flat-square)](#เริ่มใช้งาน)
[![Rust](https://img.shields.io/badge/Rust-Tauri%202-e3b45c?style=flat-square)](viewer)
[![License](https://img.shields.io/badge/license-LGPL--3.0-0b0b0c?style=flat-square)](LICENSE)

**ภาษาไทย** · [English](docs/README.en.md)

</div>

![คลังคัตซีน Star Rail](docs/screenshots/library-hsr.jpg)

เปิดแอปแล้วคลังคัตซีนทั้งหมดในเครื่องขึ้นมาพร้อมภาพตัวอย่าง กดการ์ดเพื่อดู สลับเสียงพากย์ได้ระหว่างเล่น
พอเกมอัปเดต แอปเห็นไฟล์ที่เปลี่ยนเองภายในไม่กี่วินาที แล้วติดป้าย **NEW** / **UPDATED** ให้ทันที

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/player.jpg" alt="ตัวเล่น" /></td>
    <td width="50%"><img src="docs/screenshots/library-nexus-anima.jpg" alt="คลัง Nexus Anima" /></td>
  </tr>
  <tr>
    <td align="center"><sub>สลับภาษาเสียง 4 ภาษา เล่นต่อจากเวลาเดิม</sub></td>
    <td align="center"><sub>รองรับ Nexus Anima (VP9 + ADX)</sub></td>
  </tr>
</table>

## เริ่มใช้งาน

ดับเบิลคลิก **`LayGu Viewer.bat`** ที่โฟลเดอร์หลัก ครั้งแรกจะ build ให้เอง (ต้องมี [Node.js](https://nodejs.org) และ [Rust](https://rustup.rs)) ครั้งต่อไปเปิดได้ทันที

ต้องมี `ffmpeg.exe` (มี `libopus`) และ `vgmstream-cli.exe` วางไว้ใน `viewer\target\release\tools\` หรือ `%LOCALAPPDATA%\LayguViewer\tools\` หรือกำหนด path ในหน้าตั้งค่า

แอปหาเกมให้เองจากโฟลเดอร์ HoYoPlay และ Program Files ทุกไดรฟ์

## ความสามารถ

| | |
|---|---|
| **ติดตามแพตช์** | จำทุกไฟล์ที่เคยเห็น สแกนใหม่เองเมื่อไฟล์เกมเปลี่ยน ติดป้ายและกรองเฉพาะของใหม่ได้ |
| **กริดลื่น** | วาดเฉพาะแถวบนจอ เลื่อนหลายพันไฟล์ได้ไม่สะดุด ภาพตัวอย่างทำเบื้องหลังแล้วเก็บแคช |
| **ตัวเล่นในแอป** | ถอดรหัสแล้วเล่นเป็น MP4 / WebM สลับเสียงได้ทันที |
| **หน้าเพลง** | รวมเพลงทั้งหมดจากไฟล์เสียงของเกม (Wwise) เล่นในแอป ตั้งชื่อเองได้ ส่งออก FLAC / WAV และบอกว่าแต่ละเพลงถูกใช้ในคัตซีนไหน ช่วงเวลาไหน |
| **ส่งออกหลายไฟล์** | โหมดเลือกหลายรายการ เลือกทั้งหมดหรือเฉพาะของใหม่ ได้ MP4 / MKV พร้อมเสียงทุกภาษา ข้ามไฟล์ที่ส่งออกแล้ว |
| **คีย์ถอดรหัส** | legacy mask และ VideoAES (AES-128-CTR) ตรวจคีย์ทุกตัวด้วยการถอดแพ็กเก็ตแรกก่อนใช้ |
| **ซับไตเติล** | อ่านจากไฟล์เกมในเครื่อง แสดงด้วยฟอนต์ของเกม เลือกภาษาได้ ฝังใน MKV / MP4 หรือแยกเป็น .srt |
| **สองภาษา** | ไทย / English |

| เกม | ไฟล์ | รูปแบบ |
|---|---|---|
| Honkai: Star Rail | 1,236 (v4.7) | H.264 · HCA/ADX 4 ภาษา · legacy mask / VideoAES |
| Genshin Impact | 279 (v7.2) | VP9 · 4 ภาษา · ซับ 261 คัตซีน 15 ภาษา |
| Zenless Zone Zero | 1,506 (v3.4) | ไม่มีเสียงในไฟล์ แอปประกอบเสียงจากคลังเสียงของเกม · ซับ 169 คัตซีน 13 ภาษา |
| Honkai: Nexus Anima | 51 (v0.75) | VP9 · ADX 4 แทร็ก · ไม่เข้ารหัส |

## เพลงในคัตซีน

**Zenless Zone Zero** ข้อมูลเกมบอกไว้ตรงๆ ว่าคัตซีนไหนใช้เสียงอะไร จึงไม่ต้องวิเคราะห์

เกมอื่นมิกซ์เพลงมากับวิดีโอและไม่มีตารางบอกว่าคัตซีนไหนใช้เพลงอะไร แอปจึงหาเอง: ฟังเสียงของทุกคัตซีนแล้วเทียบกับเพลงทุกเพลงในเกมด้วย audio fingerprint (หลักการเดียวกับ Shazam) ทำงานเบื้องหลังหลังสแกน และวิเคราะห์เฉพาะไฟล์ที่เปลี่ยนในแพตช์ถัดไป

- Star Rail: 1,201 เพลง (32 ชั่วโมง) จาก `Music*.pck` ใช้เวลาครั้งแรกราว 10 นาที
- Nexus Anima: 195 เพลงจาก `*Stream*.pck`
- คัตซีนที่เพลงถูกมิกซ์มากับวิดีโอโดยตรง (ไม่ได้มาจากคลังเพลง) จะไม่มีรายการเพลง

## ข้อจำกัด

- **คีย์ VideoAES ของแพตช์ใหม่ (Star Rail)** เซิร์ฟเวอร์เกมส่งคีย์ให้ตอนล็อกอิน ไม่ได้อยู่ในไฟล์เกม ตอนนี้แอปจึงใช้คีย์จากที่เคยเก็บไว้และ hoyo-files เป็น fallback
- **ชื่อคัตซีน Nexus Anima** ข้อมูลที่มีชื่ออยู่ (asset bundle ทั้ง 430 ไฟล์ และ metadata) ถูกเข้ารหัส จึงแสดงเป็น hash
- ภาษาของแทร็กเสียง Nexus Anima ยังไม่รู้ ตั้งชื่อเองได้ในหน้าตั้งค่า
- **ชื่อเพลง** ไฟล์เกมเก็บเพลงเป็นเลข ID อย่างเดียว แอปจึงแสดงเป็น `BGM <id>` จนกว่าจะตั้งชื่อเอง

<details>
<summary><b>สำหรับนักพัฒนา</b></summary>

### Build เอง

```powershell
cd viewer\app
npm install
npx tauri build      # ได้ viewer\target\release\laygu-viewer.exe (~12 MB)
npx tauri dev        # โหมดพัฒนา
```

### โครงสร้าง repo

```
LayGu Viewer.bat   เปิดแอป
viewer/            แอป Rust + Tauri
  crates/usm-core    USM demux, Sofdec2 mask, VideoAES, key resolver, library diff
  crates/usm-cli     usm scan | index | inspect | demux | export | thumb | keystat
  app/               Tauri backend + React 19 UI
assets/            คีย์และตาราง VideoConfig ที่แอปอ่าน
legacy/            ตัว Python เดิม ใช้เป็น oracle ตรวจความถูกต้อง
docs/              README ภาษาอังกฤษ และภาพหน้าจอ
```

### ข้อมูลของแอป

`%APPDATA%\com.laygu.viewer\` เก็บ `settings.json`, ประวัติไฟล์ต่อเกม (`library-*.json`), `thumbs\`, `cache\` และ `keys\`

### ความถูกต้อง

`usm demux` ให้ sha1 ตรงกับตัว Python เดิมทุก stream ใน 6 ไฟล์ตัวอย่าง (legacy, AES catalog, AES runtime, Persistent, plain, Nexus Anima)

```powershell
python viewer\tests\python_oracle.py <file.usm>
viewer\target\release\usm.exe demux <file.usm> <out_dir> --keys .
```

</details>

## License

[LGPL-3.0](LICENSE)
