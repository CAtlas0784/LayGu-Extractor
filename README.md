# InfiniteLaygu Extractor (Universal Game Asset & Cutscene Suite) maybe LOL

> **InfiniteLaygu Extractor** (Universal Game Asset Suite) 🚀  
> แอปพลิเคชันและชุดเครื่องมือสำหรับสกัด Asset, ทำ Data Mining, ถอดรหัสวิดีโอคัตซีน CRI Sofdec2 (.usm) และโปรแกรมเล่นคัตซีนพร้อมระบบรวมเสียงพากย์หลายภาษา **รองรับทุกเกม (Universal) ทั้งเกม Unity / Unreal / NetEase / HoYoverse หรือโฟลเดอร์ทั่วไปบนเครื่อง**

---

<div align="center">
  <img src="assets/showcase.png" alt="InfiniteLaygu Extractor UI Showcase" width="100%" />
  <p><i> In-App Cutscene Player & Multilingual Audio Inspector</i></p>
</div>

---

## 🌟 ฟีเจอร์หลัก (Key Features)

### 1. 🌐 Universal Multi-Game Support (ใช้งานได้กับทุกเกม (มั้ง))
- **เปลี่ยนโฟลเดอร์เกมเป้าหมายได้อย่างอิสระ**: มีปุ่ม `🎮 Change Game...` ชี้ไปยังโฟลเดอร์ติดตั้งเกมใดก็ได้ในเครื่อง พร้อมตรวจหาโฟลเดอร์ `StreamingAssets` ของ Unity อัตโนมัติ
- **Universal Video Scanner**: สแกนค้นหาวิดีโอที่ฝังอยู่ในไฟล์ข้อมูลของเกมใดๆ (ตรวจจับ MP4, CRI USM, WebM, MKV, Bink BK2, AVI จาก Magic Bytes โดยตรง)
- **Universal Audio Scanner**: สแกนค้นหา Wwise SoundBanks (`.pck`, `.bnk`) หรือเสียง RIFF ในโฟลเดอร์เกมใดๆ และแปลงเป็น `.wav` ผ่าน `vgmstream`
- **Import Video จากภายนอก**: มีปุ่ม `📁 Import Video...` ให้ดึงวิดีโอจากที่ใดก็ได้ในเครื่องเข้ามาตรวจสอบสเปก และจับคู่เสียงได้ทันที
- **Pair Custom Audio**: มีปุ่ม `🎵 Custom Audio...` ให้เลือกไฟล์เสียงเพลง/เสียงพูดใดๆ มาซิงค์เข้ากับวิดีโอได้อิสระ
- **⏹️ Instant Stop / Cancel Extraction**: ปุ่มหยุดการทำงานสีแดงสดในแถบสถานะล่างและทุกแท็บ สั่ง Kill โปรเซสภายนอกทันทีและหยุดการสกัดแบบ Real-time
- **🗑️ Safe One-Click Purge**: ปุ่มล้างและลบสิ่งที่สกัดมาเพื่อคืนพื้นที่ฮาร์ดดิสก์ พร้อมระบบแยกหมวดหมู่ลบเฉพาะไฟล์ Generic Scanned หรือลบทั้งหมด ปลอดภัย 100% ไม่แตะต้องซอร์สโค้ดของโปรแกรม

---

### 2. 🔐 USM Cutscene Decryptor & Remuxer (CRI Sofdec2 Engine) SR
- **บรรจุคีย์ถอดรหัสในตัว 896+ Keys**: รวบรวมและผสานฐานข้อมูลรหัสของ *Honkai: Star Rail* ครบทุกแพตช์ (ตั้งแต่ CBT v0.7 ถึง v4.5+) รองรับทั้งตัวละครหญิง (`_f`) และชาย (`_m`) รวมถึงเกมอื่นๆ ที่ใช้ CRI Sofdec2
- **🗂️ ตัวกรองเลือกบท (Chapter Filter)**:
  - 🌐 **ทั้งหมด (All Chapters & Videos)** — แปลงไฟล์ `.usm` ทั้งหมดที่พบ
  - 🚀 **บทนำ / Chapter 0 (Chap00)** — Herta Space Station
  - ❄️ **บทที่ 1 / Chapter 1 (Chap01)** — Jarilo-VI Belobog
  - 🏮 **บทที่ 2 / Chapter 2 (Chap02)** — Xianzhou Luofu
  - 🎭 **บทที่ 3 / Chapter 3 (Chap03)** — Penacony
  - 🏛️ **บทที่ 4 / Chapter 4 (Chap04)** — Amphoreus
  - 🔍 **วิดีโออื่นๆ ที่ไม่ใช่บทหลัก (Non-Chapter / Others)**
  - ✏️ **กำหนดคำค้นหาเอง (Custom Keyword Filter)** — พิมพ์ค้นหาตาม Act หรือชื่อเฉพาะได้อิสระ
- **แก้ปัญหาเสียงซ่า/เสียงดิจิทัลรบกวน 100%**: ด้วยระบบถอดรหัส CRI ADX / HCA Audio Key Masking แบบสมบูรณ์ แปลงเป็นสัญญาณเสียง 48,000 Hz Stereo คมชัดระดับสตูดิโอ ไร้เสียง Noise รบกวน
- **Multi-Track Audio Muxing**: เลือกรวมเสียงพากย์ 4 ภาษา (🇨🇳 จีน, 🇺🇸 อังกฤษ, 🇯🇵 ญี่ปุ่น, 🇰🇷 เกาหลี) ลงในไฟล์ MP4 เดียวกัน โดยสามารถกดสลับแทร็กภาษาใน Player (เช่น VLC, MPC-HC, Windows Media Player) ได้ทันที หรือเลือกแปลงเฉพาะภาษาที่ต้องการ
- **Lossless Stream Copying**: ถอดรหัสและ Pack กลับเป็น MP4 ด้วย FFmpeg ในเวลาเพียงไม่กี่วินาทีโดยไม่ต้อง Encode วิดีโอใหม่ (รักษาความคมชัด 2K/4K เดิมไว้ 100%)
- **ฝังอัลกอริทึม Hash ในตัว (`compute_hsr_key`)**: คำนวณคีย์ 64-bit Rolling Hash ตามสูตรมาตรฐานสำหรับวิดีโอในแพตช์อนาคตได้ทันที

---

### 3. 👁️ Real-time File Watcher (จับไฟล์ขณะเกมกำลังเล่น)
- สำหรับเกมที่มีระบบ **On-Demand Streaming Cutscenes** (ดาวน์โหลดวิดีโอมาเฉพาะตอนเล่นถึงบทนั้นๆ แล้วลบทิ้งอัตโนมัติ)
- เปิดแท็บ **👁️ File Watcher** ทิ้งไว้ขณะเล่นเกม ระบบจะคอยสอดส่องและคัดลอกไฟล์ `.usm` และ `.mp4` ออกมาเก็บไว้ใน `output/watched/` ทันทีที่เกมโหลดลงเครื่อง ก่อนที่ตัวเกมจะลบทิ้ง

---

### 4. 🎬 In-App Cutscene Player & Asset Inspector
- **ตรวจจับข้อมูล Asset เชิงลึก**: แสดงที่อยู่ไฟล์ VFS ในเกม (`Movies/...`), ตัวละคร/เควสต์ที่เกี่ยวข้อง, ความละเอียด, เฟรมเรต, ความยาว และขนาดไฟล์
- **แยกหมวดหมู่ตามบท (Chapter Categories)**: ตรวจจับบทของคัตซีน (Chapter 0 ถึง 4) ให้อัตโนมัติในช่อง Category Filter
- **ตรวจสอบสถานะเสียง**: ระบุวิดีโอที่เป็น Silent Dummy Track (1-2 kbps) และชี้เป้า Wwise SoundBank ที่เกมเรียกใช้
- **Multilingual Audio Syncer**: สลับเลือกฟังเสียงพากย์ได้ทันที (JP, CN, EN, BGM Only, Original, Custom)
- **Fast Lossless Muxing (< 0.5s)**: รวมเสียงกับภาพด้วย FFmpeg Stream Copy ไม่ต้องเรนเดอร์ใหม่ ภาพคมชัดระดับ Bit-perfect 100%

---

### 5. 📹 Video Extractor (Generic & numPath)
- สกัดคลิปวิดีโอเกมเพลย์และสกิลไกด์ **186+ คลิป** จาก `StreamingAssets/numPath/*.data` ออกมาเป็นไฟล์ MP4 แท้
- กู้คืนชื่อและโครงสร้างไดเรกทอรีเดิมตามที่ระบุในไฟล์ดัชนีของตัวเกม (`Movies/Mobile/Guide/...`, `SceneEffect/...`, `UI/...`)
- มีระบบ **4K Upscaling** ด้วย Lanczos Algorithm ผ่าน FFmpeg

---

### 6. 🎵 Audio & Voiceovers Extractor
- Unpack กล่องเสียง Wwise SoundBanks (`.pck`, `.bnk`)
- สกัดและแปลงเสียงพากย์ 3 ภาษา (จีน, ญี่ปุ่น, อังกฤษ) เป็นไฟล์ `.wav` คุณภาพสูง 48kHz ด้วย `vgmstream`
- ดึงเพลงประกอบ BGM (Streams) และเอฟเฟกต์เสียง SFX ครบถ้วน

---

### 7. 🧊 3D Models & Textures
- ดึงโมเดล 3D (Mesh, GameObject) ออกมาเป็นไฟล์ `.obj` / `.gltf`
- ดึง Texture2D และ UI Sprites ออกมาเป็น `.png`
- รองรับการทำงานร่วมกับ **AnimeStudio Engine** (`--game NetEase`) และ Type Definitions จาก `DummyDlls`

---

### 8. 📦 Data Mining & Game Configs
- ดึงสารบัญ VFS ดั้งเดิม **227,378 ไฟล์** ผ่าน C++ Native VFS Bridge เชื่อมต่อ `CoreLib.dll`
- Export พิกัดตำแหน่ง NPC และจุดเกิดยานพาหนะทั่วแผนที่โลก (`sceneitem_placements.json`)
- Export ตาราง Lua RPC signatures, Game Constants, และ Handlers

---

## 🚀 วิธีการติดตั้งและเปิดใช้งาน

### ข้อกำหนดเบื้องต้น (Prerequisites)
- Python 3.10+
- FFmpeg (ติดตั้งในระบบหรือระบุ path ใน `config.json`)
- VGMStream (สำหรับถอดรหัส Wwise `.wem` -> `.wav`)

### ติดตั้ง Libraries
```powershell
pip install -r requirements.txt
```

### การเปิดใช้งาน (Launch GUI)
ดับเบิลคลิกไฟล์:
```
run_app.bat
```
*(มีระบบ Auto-detect Python 3.10+ ในตัว)*  
หรือรันผ่าน PowerShell / Terminal:
```powershell
python app.py
```

### การรันผ่าน Command Line (CLI)
```powershell
# สกัดเฉพาะวิดีโอ
python cli.py --videos

# สกัดเฉพาะเสียงพากย์และเพลง
python cli.py --audio

# สกัดตารางข้อมูล Datamine
python cli.py --datamine

# สกัดโมเดล 3D และ Texture
python cli.py --models --textures

# สกัดทั้งหมดพร้อมกัน
python cli.py --all
```

---

## 📁 โครงสร้างโปรเจกต์ (Repository Structure)

```
InfiniteLaygu-Extractor/
├── app.py                     # 4K High-DPI Desktop GUI (CustomTkinter)
├── cli.py                     # Command-line interface
├── run_app.bat                # Windows Batch launcher (Auto Python detection)
├── config.json                # เส้นทาง Game Client และ Tools
├── config.example.json        # ตัวอย่างไฟล์ Config
├── requirements.txt           # รายการ Python dependencies
├── assets/
│   ├── usm_keys.json          # ฐานข้อมูลรหัสถอดรหัส CRI USM (896+ คีย์)
│   └── showcase.png           # ภาพประกอบ UI
├── core/
│   ├── usm_converter.py       # CRI Sofdec2 Decryptor & Remuxer Engine
│   ├── cutscene_syncer.py     # ตัววิเคราะห์คัตซีน + Muxing Engine + จัดหมวดหมู่ตามบท
│   ├── video_extractor.py     # ตัวสกัดวิดีโอ + Universal Video Scanner + Chapter Filter
│   ├── audio_extractor.py     # ตัวสกัดเสียง Wwise SoundBanks + Universal Audio Scanner
│   ├── model_extractor.py     # บริดจ์เชื่อมต่อ AnimeStudio ดึงโมเดล 3D
│   ├── datamine_extractor.py  # ตัวดึงข้อมูล Datamine และพิกัดโลก
│   ├── vfs_core.py            # C++ Native VFS Bridge สำหรับ CoreLib.dll
│   └── utils.py               # ฟังก์ชันยูทิลิตี้และ Logger
└── output/                    # โฟลเดอร์ปลายทางที่เก็บผลลัพธ์
    ├── videos/
    ├── audio/
    ├── datamine/
    ├── models_and_textures/
    └── watched/
```

---

## ⚖️ License & Disclaimer
โปรเจกต์นี้จัดทำขึ้นเพื่อการศึกษาและการวิจัยทางวิศวกรรมย้อนกลับ (Reverse Engineering & Educational Datamining)
