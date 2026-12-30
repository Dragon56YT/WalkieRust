# Changelog

All notable changes to **WalkieRust** are documented here.  
The project follows [Semantic Versioning](https://semver.org/).

## [0.12.7] - 2026-12-30

### Added
- **Bilingual UI (English default / Español toggle):** The app now starts in **English** by default. Choose **Keep English** or **Cambiar a español** on step 1 of the first-run wizard, or toggle anytime under **Settings → Profile & devices**.
- **Public GitHub documentation (English):** Redesigned `README.md`, added `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`, and clean `.gitignore`.
- **Automated Windows QA system:** `qa/run_qa.py` + `.github/workflows/qa.yml` to run unit/E2E tests, measure boot time / idle & minimized RAM & CPU, capture real UI screenshots, and upload checklist reports on GitHub Actions.
- **New E2E & unit tests:** file offer limit/reject, online/offline presence probe, call hold/waiting/settings reset, and 3× video stop/restart regression test.

### Changed
- **CABINA v2 modular UI redesign:** Split `ui/` into `theme.slint`, `components.slint`, `debug.slint`, and `app.slint` with crisp SVG icons, a cleaner 6-control floating call dock (`Mic`, `Audio`, `Screen`, `Camera`, `More`, `Leave`), fixed-column participant cards with `⋯` menus, spaced `SettingsCard` sections, and larger crisp header/wizard logo.
- **RAM, CPU & startup optimizations:**
  - Single-pass reused BGRA capture & integer scaling in `capture.rs` (eliminates ~14 MB/frame churn at 1080p).
  - Zero-clone JPEG encoding, flat reusable fragment reassembler (`Asm`), and `Arc<[u8]>` zero-copy video frame sharing in `video.rs`.
  - Single `memcpy` (`SharedPixelBuffer::clone_from_slice`) + per-generation image cache in `ui.rs`.
  - Memory trimming (`trim_working_set`) on hang-up and when video stops.
  - Branchless 2×2 `rgb_to_nv12` and paired `nv12_to_rgb` loops in `yuv.rs`.
  - `opt-level = 3` for `rusty-opus`, `sonora`, `image`, `zune-jpeg`, and `png`.
  - Single-threaded Tokio runtime and background `walkie://` protocol registration for faster startup.
- **Latency & quality tuning:**
  - Jitter buffer starts at **10 ms** (`target = 1`), recovers back to 10 ms in 3 s, and trims clock drift after 300 ms.
  - Opus voice bitrate raised from 48 to **64 kbps** (48 kHz mono, 10 ms, FEC + DTX).
  - QUIC transport tuned (`initial_rtt = 10 ms`, `keep_alive = 3 s`, 256 KB datagram buffers) and 1 s ping loop.
  - Video burst raised to 32 KB, H.264 bitrate cap raised to 12 Mbps, decode queue capped at 2 frames, and hardware encoder sub-ms yield loop.

### Fixed
- **0.12.5 QA report fixes:** video timestamps (`t_us`), immediate `VIDEO_STOP`, monotonic `frame_id` (black screen after stop/restart 3×), late-joiner keyframe reset, Media Foundation camera `RGB32`/`NV12`/`YUY2` fallback, headset unplug/reconnect auto-recovery, echo-free WASAPI process loopback (excludes WalkieRust), file accept/save-as/decline up to 1 GB with image viewer, fullscreen/expand video player, and visible update progress modal.
- **Second bug-hunt pass:** `BUFFER_SILENT` flag (`0x2`), overlay secondary monitor work-area math, test pattern target kind (`3`), search accent normalization, `bring_front()` during active calls, `ptt` reset on call end/shutdown, `ResetSettings`/`SetDevices` sync, tray/hotkey mute persistence, `eq_row` camera comparison, H.264 `HAVE_OUTPUT` drain loop, and 64 KB chunked file transfers without per-packet sleep.

## [0.12.2–0.12.5]
- Media Foundation H.264 hardware → software → JPEG encoder pipeline, event-driven decode/UI wakeups, and field testing.

## [0.12.0–0.12.1]
- Media Foundation webcam backend, dead-capture shutdown protection, and CI measurements.

## [0.11.0]
- Screen, window, and region capture; desktop audio (WASAPI loopback); mic sidetone; and on-demand Debug Mode.

## [0.10.0]
- QoL suite (hold, solo, audio switch, presets, search, gaming mode, dynamic tray, configurable overlay, setup wizard), static/dynamic audits, and bug hunt.

## [0.9.0 and earlier]
- Core P2P voice engine (`iroh` + Opus 48 kHz + `sonora` AEC3/NS), `walkie://` rooms, ephemeral chat, BLAKE3 file transfers, and recent calls.
