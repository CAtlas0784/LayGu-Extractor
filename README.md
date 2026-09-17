# InfiniteLaygu Extractor (Universal Game Asset & Cutscene Suite)

> **InfiniteLaygu Extractor** (ตั้งตามชื่อ *Infinite / Anan / Laygu* 🚀)  
> แอปพลิเคชันและชุดเครื่องมือสำหรับสกัด Asset, ทำ Data Mining, และโปรแกรมเล่นคัตซีนพร้อมระบบรวมเสียงพากย์หลายภาษา **รองรับทั้งเกม Ananta และเกม Unity / Unreal / หรือโฟลเดอร์ทั่วไปแบบ Universal (มั้งนะ)**

---

<div align="center">
  <img src="assets/showcase.png" alt="InfiniteLaygu Extractor UI Showcase" width="100%" />
  <p><i> In-App Cutscene Player & Multilingual Audio Inspector</i></p>
</div>

---

## 🌟 ฟีเจอร์หลัก (Key Features)

### 1. 🌐 Universal Multi-Game Support (ใช้งานได้กับทุกเกม (มั้ง))
- **เปลี่ยนโฟลเดอร์เกมเป้าหมายได้อย่างอิสระ**: มีปุ่ม `🎮 Change Game...` ให้ชี้ไปยังโฟลเดอร์เกมใดก็ได้บนเครื่อง
- **Universal Video Scanner**: สแกนค้นหาวิดีโอที่ฝังอยู่ในไฟล์ข้อมูลของเกมใดๆ (ตรวจจับ MP4, CRI USM, WebM, MKV, Bink BK2, AVI จาก Magic Bytes โดยตรง)
- **Universal Audio Scanner**: สแกนค้นหา Wwise SoundBanks (`.pck`, `.bnk`) หรือเสียง RIFF ในโฟลเดอร์เกมใดๆ และแปลงเป็น `.wav` ผ่าน `vgmstream`
- **Import Video จากภายนอก**: มีปุ่ม `📁 Import Video...` ให้ดึงวิดีโอจากที่ใดก็ได้ในเครื่องเข้ามาตรวจสอบสเปก และจับคู่เสียงได้ทันที
- **Pair Custom Audio**: มีปุ่ม `🎵 Custom Audio...` ให้เลือกไฟล์เสียงเพลง/เสียงพูดใดๆ มาซิงค์เข้ากับวิดีโอได้อิสระ
- **⏹️ Instant Stop / Cancel Extraction**: ปุ่มหยุดการทำงานสีแดงสดในแถบสถานะล่างและทุกแท็บ สั่ง Kill โปรเซสภายนอกทันทีและหยุดการสกัดแบบ Real-time
- **🗑️ One-Click Delete Extracted Assets**: ปุ่มล้างและลบสิ่งที่สกัดมาทั้งหมดในคลิกเดียว พร้อมระบบป้องกันโฟลเดอร์ระบบและคำนวณพื้นที่ที่ได้คืนอัตโนมัติ

### 2. 🎬 In-App Cutscene Player & Asset Inspector
- **ตรวจจับข้อมูล Asset เชิงลึก**: แสดงที่อยู่ไฟล์ VFS ในเกม (`Movies/...`), ตัวละคร/เควสต์ที่เกี่ยวข้อง, ความละเอียด, เฟรมเรต, ความยาว และขนาดไฟล์
- **ตรวจสอบสถานะเสียง**: ระบุวิดีโอที่เป็น Silent Dummy Track (1-2 kbps) และชี้เป้า Wwise SoundBank ที่เกมเรียกใช้
- **Multilingual Audio Syncer**: สลับเลือกฟังเสียงพากย์ได้ทันที:
  - 🇯🇵 **日本語 (JP)**: เสียงพากย์ภาษาญี่ปุ่น
  - 🇨🇳 **中文 (CN)**: เสียงพากย์ภาษาจีน
  - 🇺🇸 **English (EN)**: เสียงพากย์ภาษาอังกฤษ
  - 🎼 **BGM Only**: เพลงประกอบฉาก
  - 🎬 **Original**: เสียงต้นฉบับ
  - 🎵 **Custom**: ไฟล์เสียงใดๆ จากเครื่องของผู้ใช้
- **Fast Lossless Muxing (< 0.5s)**: รวมเสียงกับภาพด้วย FFmpeg Stream Copy ไม่ต้องเรนเดอร์ใหม่ ภาพคมชัดระดับ Bit-perfect 100%
- **เปิดดูและ Export ทันที**: มีปุ่มเล่นวิดีโอบนเครื่องทันที และปุ่มเซฟเป็นไฟล์ MP4 พร้อมเสียง

### 3. 🔐 USM Cutscene Decryptor & Remuxer (Honkai: Star Rail & CRI Sofdec2)
- **ถอดรหัสและแปลงไฟล์ `.usm` เป็น `.mp4` อัตโนมัติ**: รองรับทั้งคัตซีนเนื้อเรื่อง (Story Cutscenes), วิดีโอไกด์ (Guides), และท่าทางตัวละคร (Avatar Show) ของ *Honkai: Star Rail* และเกมที่ใช้ CRI Sofdec2
- **แก้ปัญหาเสียงซ่า/เสียงดิจิทัลรบกวน 100%**: ด้วยระบบถอดรหัส CRI ADX / HCA Audio Key Masking แบบสมบูรณ์ แปลงเป็นสัญญาณเสียง 48,000 Hz Stereo คมชัดระดับสตูดิโอ ไร้เสียง Noise รบกวน
- **บรรจุคีย์ถอดรหัสในตัว 194+ Keys**: ตรวจจับและดึงคีย์ถอดรหัสของคัตซีน HSR ทุกเวอร์ชัน (ตั้งแต่ CBT ถึงปัจจุบัน) อัตโนมัติ พร้อมตรวจจับไฟล์ที่ไม่เข้ารหัสให้อัตโนมัติ
- **Multi-Track Audio Muxing**: เลือกรวมเสียงพากย์ 4 ภาษา (🇨🇳 จีน, 🇺🇸 อังกฤษ, 🇯🇵 ญี่ปุ่น, 🇰🇷 เกาหลี) ลงในไฟล์ MP4 เดียวกัน โดยสามารถกดสลับแทร็กภาษาใน Player (เช่น VLC, Windows Media Player) ได้ทันที หรือเลือกแปลงเฉพาะภาษาที่ต้องการ
- **Lossless Stream Copying**: ถอดรหัสและ Pack กลับเป็น MP4 ด้วย FFmpeg ในเวลาเพียงไม่กี่วินาทีโดยไม่ต้อง Encode วิดีโอใหม่ (รักษาความคมชัด 2K/4K เดิมไว้ 100%)

### 4. 📹 Video Extractor (Ananta & Universal)
- สกัดคลิปวิดีโอเกมเพลย์และสกิลไกด์ **186+ คลิป** จาก `StreamingAssets/numPath/*.data` ออกมาเป็นไฟล์ MP4 แท้
- กู้คืนชื่อและโครงสร้างไดเรกทอรีเดิมตามที่ระบุในไฟล์ดัชนีของตัวเกม (`Movies/Mobile/Guide/...`, `SceneEffect/...`, `UI/...`)
- ดึงวิดีโอหน้าล็อกอินแบบ QHD (`v02_login_bg.mp4`)
- มีระบบ **4K Upscaling** ด้วย Lanczos Algorithm ผ่าน FFmpeg

### 5. 🎵 Audio & Voiceovers Extractor
- Unpack กล่องเสียง Wwise SoundBanks (`.pck`)
- สกัดและแปลงเสียงพากย์ 3 ภาษา (จีน, ญี่ปุ่น, อังกฤษ) เป็นไฟล์ `.wav` คุณภาพสูง 48kHz ด้วย `vgmstream`
- ดึงเพลงประกอบ BGM (Streams) และเอฟเฟกต์เสียง SFX ครบถ้วน

### 6. 🧊 3D Models & Textures
- ดึงโมเดล 3D (Mesh, GameObject) ออกมาเป็นไฟล์ `.obj` / `.gltf`
- ดึง Texture2D และ UI Sprites ออกมาเป็น `.png`
- รองรับการทำงานร่วมกับ **AnimeStudio Engine** (`--game NetEase`) และ Type Definitions จาก `DummyDlls`

### 7. 📦 Data Mining & Game Configs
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
InfiniteLaygu Extractor.bat
```
(หรือ `run_app.bat`)  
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
├── run_app.bat                # Windows Batch launcher
├── config.json                # เส้นทาง Game Client และ Tools
├── config.example.json        # ตัวอย่างไฟล์ Config
├── requirements.txt           # รายการ Python dependencies
├── core/
│   ├── cutscene_syncer.py     # ตัววิเคราะห์คัตซีน + Muxing Engine + ซิงค์เสียงหลายภาษา + Import
│   ├── video_extractor.py     # ตัวสกัดวิดีโอ 186+ คลิป + Universal Video Scanner
│   ├── audio_extractor.py     # ตัวสกัดเสียง Wwise SoundBanks + Universal Audio Scanner
│   ├── model_extractor.py     # บริดจ์เชื่อมต่อ AnimeStudio ดึงโมเดล 3D
│   ├── datamine_extractor.py  # ตัวดึงข้อมูล Datamine และพิกัดโลก
│   ├── vfs_core.py            # C++ Native VFS Bridge สำหรับ CoreLib.dll
│   └── utils.py               # ฟังก์ชันยูทิลิตี้และ Logger
└── output/                    # โฟลเดอร์ปลายทางที่เก็บผลลัพธ์
    ├── videos/
    ├── audio/
    ├── datamine/
    └── models_and_textures/
```

---

## ⚖️ License & Disclaimer
โปรเจกต์นี้จัดทำขึ้นเพื่อการศึกษาและการวิจัยทางวิศวกรรมย้อนกลับ (Reverse Engineering & Educational Datamining)
