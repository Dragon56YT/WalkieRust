<div align="center">

<img src="assets/icon.png" alt="WalkieRust Logo" width="176" />

# WalkieRust

**Ultra-lightweight P2P voice, screen sharing, and chat for gamers — built in Rust.**  
*Calculator-level RAM. Radio-level latency. Zero servers. End-to-end encrypted.*

<p>
  <img alt="Version" src="https://img.shields.io/badge/version-0.12.7-F5A53D?style=for-the-badge&logo=rust&logoColor=white" />
  <img alt="Platform" src="https://img.shields.io/badge/Windows-10%20%7C%2011-181C24?style=for-the-badge&logo=windows&logoColor=3DDC84" />
  <img alt="Audio" src="https://img.shields.io/badge/Opus%2048kHz-10ms%20Frames-181C24?style=for-the-badge" />
  <img alt="Encryption" src="https://img.shields.io/badge/E2E-QUIC%20%2F%20TLS%201.3-3DDC84?style=for-the-badge" />
  <img alt="License" src="https://img.shields.io/badge/License-Non--Commercial-768092?style=for-the-badge" />
</p>

<p>
  <a href="#-download"><strong>Download</strong></a> ·
  <a href="#-highlights"><strong>Features</strong></a> ·
  <a href="#-architecture--performance"><strong>Performance</strong></a> ·
  <a href="#-build-from-source"><strong>Build</strong></a> ·
  <a href="#-automated-qa"><strong>QA</strong></a> ·
  <a href="CHANGELOG.md"><strong>Changelog</strong></a> ·
  <a href="CONTRIBUTING.md"><strong>Contributing</strong></a>
</p>

</div>

---

## Why WalkieRust?

Most voice chat apps eat **hundreds of megabytes of RAM**, spawn browser processes, hook into your GPU, and add noticeable audio delay — all while routing your calls through someone else's servers.

**WalkieRust** takes the opposite path:

- **Zero GPU overhead** — Pure software-rendered UI (`slint` `renderer-software`). No Chromium, no Electron, no WebView2, no OpenGL drivers loaded into memory.
- **Zero servers, zero accounts** — Direct peer-to-peer mesh over [`iroh`](https://iroh.computer) (QUIC + TLS 1.3). Share a friend code or a `walkie://` invite link and talk.
- **Zero cost when idle** — Echo cancellation, noise suppression, screen capture, webcam, desktop audio, and Debug Mode allocate **0 threads and 0 extra buffers** until you turn them on.
- **Bilingual out of the box** — Starts in **English** by default; switch to **Español** anytime during the first-run wizard or in **Settings**.

---

## 📊 At a Glance

| Metric | Target / Observed |
|---|---|
| **Idle RAM (open)** | `< 10 MB` Working Set (`~6.5–8 MB` observed on Windows) |
| **Minimized / tray RAM** | `< 3 MB` Working Set (`~1.2–3 MB` observed on Windows) |
| **Idle CPU** | `0 %` (`0–0.3 %` minimized) |
| **Direct P2P Ping** | `~4–15 ms` (depends on network route / LAN) |
| **Voice Codec** | Pure-Rust Opus **48 kHz mono · 10 ms · 64 kbps** (FEC + DTX + PLC) |
| **Jitter Buffer Start** | **10 ms** initial target (adapts only if packets drop) |
| **Video Transport** | H.264 Media Foundation (**HW → SW → JPEG** fallback), up to 12 Mbps |
| **File Transfers** | Up to **1 GB**, streaming 64 KB chunks, BLAKE3 verified, lower QUIC priority than voice |

> *Measured figures vary by hardware and network. Run the included automated QA workflow to capture fresh metrics on every build.*

---

## ✨ Highlights

### Voice & Calls
- **Direct 1:1 & Group Mesh** — Call friends directly or spin up instant rooms with shareable `walkie://` invite links (host approves, locks, kicks, or transfers host).
- **Studio-grade Audio DSP (pure Rust)** — Optional [`sonora`](https://crates.io/crates/sonora) WebRTC **AEC3** echo cancellation, **Noise Suppression** (Low / Medium / High + wet/dry mix), **High-Pass Filter**, gentle **Auto Voice Leveler**, **Mic Gain**, **Master Volume**, and local zero-hop **Mic Sidetone**.
- **Passive Hotkeys** — Push-to-Talk (hold or toggle), Mute, and Deafen bindings that **never steal keys** from your game (`F1–F24`, `Mouse3–5`, modifiers, safety auto-release).
- **Smart Call Controls** — One-click **Solo** (ducks others to 15 %), per-peer scroll-wheel volume, **Hold**, incoming **2nd call alert**, **Do Not Disturb**, hot-swap audio devices mid-call, and automatic headset reconnect.
- **Minimal CABINA v2 UI** — Clean 6-control floating call dock (`Mic`, `Audio`, `Screen`, `Camera`, `More`, `Leave`), fixed-column participant cards with `⋯` menus, and instant **Basic / Advanced** settings search.

### Screen Sharing, Camera & Desktop Audio
- **Screen, Window & Region Capture** — Choose 480p–4K, 15/30/60 FPS, and Low/Medium/High quality. Option to **exclude the WalkieRust window** from capture.
- **Expand & Fullscreen Viewer** — One-click inline expand or OS fullscreen (`Esc` / double-click to exit).
- **Webcam Support** — Media Foundation camera capture (`RGB32` / `NV12` / `YUY2` fallback) with automatic LED shutdown on stop.
- **Echo-free Desktop Audio** — Windows **WASAPI process loopback** excludes WalkieRust itself (Windows 10 20348+ / 11) so friends hear your game or music without hearing their own voices echo back.

### Ephemeral Chat & File Sharing
- **In-call E2E Chat** — Clears automatically when the call ends; never stored on disk or servers.
- **Accept / Save As / Decline Offers** — Send clipboard images or files up to **1 GB** (configurable: 25 MB / 100 MB / 250 MB / 1 GB). Receivers choose **Save**, **Choose…**, or **Decline**, with built-in **View** (image viewer), **Open**, and **Save as…**.
- **Voice Always Wins** — File transfers use lower QUIC stream priority (`-10`) so voice latency stays flat even during huge transfers.

### Gaming QoL, Diagnostics & Updates
- **Click-through In-Game Overlay** — Win32 layered GDI overlay (0 GPU): configurable corner, opacity, S/M/L scale, primary/secondary monitor, ping, names, and auto-hide.
- **Dynamic System Tray & Gaming Mode** — Live tray icons (idle / in call / muted), answer/decline from the tray menu, and one-click **Gaming Mode**.
- **Audio Presets & Backups** — Built-in **Gaming / Chat / Night** presets plus your own custom presets, and encrypted/portable account backup export & import.
- **On-Demand Debug Mode** — Live CPU, RAM, RTT, jitter, Opus, DSP, and video telemetry panel with sanitized `.txt` reports and post-call quality summary (0 overhead when disabled).
- **Signed Auto-Updates** — Cryptographically verified updates from GitHub Releases with clear download/install progress so updates never look like a crash.

---

## 📥 Download

1. Grab the latest `WalkieRust-v0.12.7.exe` from **[GitHub Releases](../../releases)**.
2. Double-click to run — no installer, no admin rights, no account required.
3. On first launch, the **4-step setup wizard** lets you:
   - Keep **English** (default) or switch to **Español**
   - Pick your display name
   - Select and test your microphone
   - Copy your unique friend code or create a `walkie://` room link

> **Note:** Binaries are currently unsigned with an Authenticode certificate, so Windows SmartScreen may show a prompt on first launch (*More info → Run anyway*). You can always verify the code and build from source via GitHub Actions.

---

## 🏗 Architecture & Performance

```text
WalkieRust
├── ui/
│   ├── theme.slint         # Palette, exported structs & reactive Lang global (EN/ES)
│   ├── components.slint    # Reusable SVG-icon components (renderer-software)
│   ├── debug.slint         # On-demand Debug Mode telemetry window
│   └── app.slint           # MainWindow (CABINA v2 minimal layout)
├── src/
│   ├── main.rs             # Instant startup, single-instance mutex, thread layout
│   ├── call.rs             # Call & room state machine, friend requests, E2E tests
│   ├── net.rs              # iroh QUIC transport, ping/pong, low-latency voice thread
│   ├── protocol.rs         # Wire framing, tickets, SAS BLAKE3 verification
│   ├── audio.rs            # CPAL/WASAPI capture & playback, Opus, AEC3/NS, sidetone
│   ├── jitter.rs           # Adaptive 10 ms jitter buffer with FEC, PLC & soft drift trim
│   ├── capture.rs          # Screen/window/region capture (single-pass reused buffer)
│   ├── camera_mf.rs        # Lazy-loaded Media Foundation webcam backend
│   ├── h264_mf.rs          # Low-latency H.264 MFT (HW → SW fallback)
│   ├── video.rs            # Fragmentation, flat zero-churn reassembler, Arc<[u8]> frames
│   ├── loopback.rs         # WASAPI process loopback (excludes WalkieRust)
│   ├── xfer.rs             # 64 KB chunked P2P file transfers + BLAKE3 integrity
│   ├── overlay.rs          # Click-through Win32 GDI game overlay
│   ├── tray.rs             # Dynamic Windows system tray integration
│   ├── hotkeys.rs          # Passive Windows hotkey listener
│   ├── diag.rs             # Zero-cost-when-off telemetry engine
│   ├── update.rs           # Signed GitHub Releases auto-updater
│   └── friends.rs          # Atomic local store, presets, backup & bilingual search
├── qa/run_qa.py            # Automated Windows QA runner & screenshot capture
└── .github/workflows/      # Manual CI, QA, and signed Release workflows
```

### Privacy & Security
- **End-to-End Encrypted** — All voice, video, chat, and file streams travel over `iroh` QUIC/TLS 1.3.
- **Identity Verification** — Every peer shows a symmetric **BLAKE3 SAS** code (`XXXX·XXXX`) derived locally with zero extra packets.
- **No Telemetry** — WalkieRust sends nothing to third-party analytics servers. Your secret key lives only in `%APPDATA%\WalkieRust\identidad.key`.
- See **[SECURITY.md](SECURITY.md)** for full details and vulnerability reporting.

---

## 🛠 Build from Source

### Requirements
- **Windows 10 / 11** with **Rust stable** and **MSVC Build Tools** (or use the included GitHub Actions workflows — zero local setup required).

```bash
git clone https://github.com/<your-username>/WalkieRust.git
cd WalkieRust
cargo build --release --locked
```

The release binary is placed at `target/release/WalkieRust.exe`.

### Run Checks & Tests
```bash
cargo fmt --check
cargo clippy --all-targets --locked
cargo test --locked -- --test-threads=2
```

---

## 🧪 Automated QA

WalkieRust ships with a manual GitHub Actions workflow (**Actions → `qa` → Run workflow**) that runs on `windows-latest`:

- Checks formatting and lints (`cargo fmt`, `cargo clippy`)
- Executes unit and real multi-node `iroh` E2E tests (`cargo test`)
- Builds the release `.exe` and launches it in isolated temporary profiles
- Measures **boot time**, **single-instance guard**, **persistence**, and **idle / minimized RAM & CPU**
- Captures real PNG screenshots of the wizard, friends list, settings, and live room screen
- Uploads `informe_qa.txt`, `resumen.md`, screenshots, test logs, and the built `.exe` as a single artifact

---

## 🌍 Languages

- **English** (default)
- **Español** (switchable in the setup wizard or **Settings → Profile & devices**)

---

## 👤 Author

Created by **Dragon56YT**.

## 📜 License

WalkieRust is released under the **Dragon56YT Attribution & Non-Commercial License** — see **[LICENSE](LICENSE)** for the full text.

- **Attribution required** — Credit **Dragon56YT** clearly in all copies, forks, and modifications.
- **Non-commercial use** — Commercial distribution, monetization, or resale requires explicit written permission from **Dragon56YT**.
- **No removal of credits** — Original authorship notices must remain intact in source and UI.
- Third-party crates (`iroh`, `slint`, `cpal`, `rusty-opus`, `sonora`, `tokio`, etc.) remain under their respective open-source licenses.
