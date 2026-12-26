//! WalkieRust Beta 0.11 — Fase 5: Audio del escritorio independiente (WASAPI loopback).
//! NUNCA se mezcla ni bloquea la ruta crítica del micrófono ni la voz P2P.
//! Flujo propio: Opus 48 kHz mono en stream uni independiente (`DESKTOP_AUDIO = 7`),
//! volumen independiente y silenciado local sin afectar a la voz.

use crate::media_contract::{decode_desktop_audio_packet, encode_desktop_audio_packet};
use crate::protocol::{AUDIO_FRAME_SAMPLES, SAMPLE_RATE};
use crate::spsc::Spsc;
use crate::state::{get_f32, set_f32};
use rusty_opus::{Application, OpusDecoder, OpusEncoder};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const DESK_RING_CAP: usize = 1 << 14; // 64 KB (~340 ms mono @ 48 kHz)

pub struct DesktopAudioCtl {
    pub share_enabled: AtomicBool,
    pub muted_local: AtomicBool,
    pub capture_active: AtomicBool,
    pub exclude_walkierust: AtomicBool,
    /// Bits de f32 (0.0..=2.0).
    pub volume: AtomicU32,
    pub level: AtomicU32,
    pub tx_bytes: AtomicU64,
    pub rx_bytes: AtomicU64,
    pub seq: AtomicU32,
}

impl Default for DesktopAudioCtl {
    fn default() -> Self {
        Self {
            share_enabled: AtomicBool::new(false),
            muted_local: AtomicBool::new(false),
            capture_active: AtomicBool::new(false),
            exclude_walkierust: AtomicBool::new(true),
            volume: AtomicU32::new(0.85f32.to_bits()),
            level: AtomicU32::new(0),
            tx_bytes: AtomicU64::new(0),
            rx_bytes: AtomicU64::new(0),
            seq: AtomicU32::new(0),
        }
    }
}

impl DesktopAudioCtl {
    pub fn volume(&self) -> f32 {
        get_f32(&self.volume).clamp(0.0, 2.0)
    }

    pub fn set_volume(&self, v: f32) {
        set_f32(&self.volume, v.clamp(0.0, 2.0));
    }

    pub fn status_label(&self) -> &'static str {
        if self.capture_active.load(Ordering::Relaxed) {
            if self.muted_local.load(Ordering::Relaxed) {
                "capturando (silenciado)"
            } else {
                "activo"
            }
        } else if self.share_enabled.load(Ordering::Relaxed) {
            "en espera"
        } else {
            "apagado"
        }
    }
}

/// Receptor independiente para audio del escritorio remoto (0 impacto en voz).
pub struct DesktopAudioRx {
    decoder: OpusDecoder,
    ring: Arc<Spsc>,
}

impl DesktopAudioRx {
    pub fn new() -> anyhow::Result<Self> {
        let decoder = OpusDecoder::new(SAMPLE_RATE as i32, 1)
            .map_err(|e| anyhow::anyhow!("opus desktop decoder: {e:?}"))?;
        Ok(Self {
            decoder,
            ring: Arc::new(Spsc::new(DESK_RING_CAP)),
        })
    }

    pub fn push_packet(&mut self, raw: &[u8], ctl: &DesktopAudioCtl) -> bool {
        let Some((_seq, opus)) = decode_desktop_audio_packet(raw) else {
            return false;
        };
        ctl.rx_bytes.fetch_add(raw.len() as u64, Ordering::Relaxed);
        if ctl.muted_local.load(Ordering::Relaxed) {
            return true;
        }
        let mut pcm = [0.0f32; AUDIO_FRAME_SAMPLES];
        if self
            .decoder
            .decode(opus, AUDIO_FRAME_SAMPLES, &mut pcm)
            .is_ok()
        {
            let vol = ctl.volume();
            let mut acc = 0.0f32;
            for s in pcm.iter_mut() {
                *s = (*s * vol).clamp(-1.0, 1.0);
                acc += *s * *s;
            }
            set_f32(&ctl.level, (acc / AUDIO_FRAME_SAMPLES as f32).sqrt());
            self.ring.push_slice(&pcm);
            true
        } else {
            false
        }
    }

    pub fn drain_into(&self, out: &mut [f32]) {
        for s in out.iter_mut() {
            if let Some(v) = self.ring.pop() {
                *s = (*s + v).clamp(-1.0, 1.0);
            } else {
                break;
            }
        }
    }

    pub fn clear(&self) {
        self.ring.clear();
    }
}

/// Arranca un hilo ligero de captura WASAPI loopback que envía paquetes Opus
/// independientes mientras `running` sea true. Al ponerse en false libera COM/Opus.
pub fn spawn_loopback_capture(
    running: Arc<AtomicBool>,
    ctl: Arc<DesktopAudioCtl>,
    tx: std::sync::mpsc::Sender<Vec<u8>>,
) {
    let _ = std::thread::Builder::new()
        .name("desk-audio".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            ctl.capture_active.store(true, Ordering::Relaxed);
            #[cfg(windows)]
            win::run_loopback(running.clone(), ctl.clone(), tx);
            #[cfg(not(windows))]
            {
                let _ = tx;
                while running.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(80));
                }
            }
            ctl.capture_active.store(false, Ordering::Relaxed);
            set_f32(&ctl.level, 0.0);
        });
}

/// Codificador de prueba/utilidad para paquetes de audio del escritorio.
pub fn encode_frame(
    enc: &mut OpusEncoder,
    pcm: &[f32; AUDIO_FRAME_SAMPLES],
    ctl: &DesktopAudioCtl,
) -> Option<Vec<u8>> {
    let mut opus = [0u8; 256];
    let n = enc.encode(pcm, AUDIO_FRAME_SAMPLES, &mut opus).ok()?;
    let seq = ctl.seq.fetch_add(1, Ordering::Relaxed);
    let pkt = encode_desktop_audio_packet(seq, &opus[..n]);
    ctl.tx_bytes.fetch_add(pkt.len() as u64, Ordering::Relaxed);
    Some(pkt)
}

pub fn new_encoder() -> anyhow::Result<OpusEncoder> {
    let mut e = OpusEncoder::new(SAMPLE_RATE as i32, 1, Application::Voip)
        .map_err(|e| anyhow::anyhow!("opus desktop encoder: {e:?}"))?;
    e.bitrate_bps = 64_000;
    e.complexity = 4;
    e.use_dtx = true;
    Ok(e)
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct WaveFormatEx {
        w_format_tag: u16,
        n_channels: u16,
        n_samples_per_sec: u32,
        n_avg_bytes_per_sec: u32,
        n_block_align: u16,
        w_bits_per_sample: u16,
        cb_size: u16,
    }

    const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid {
        data1: 0xbcde_0395,
        data2: 0xe52f,
        data3: 0x467c,
        data4: [0x8e, 0x3d, 0xc4, 0x57, 0x92, 0x91, 0x69, 0x2e],
    };
    const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid {
        data1: 0xa956_64d2,
        data2: 0x9614,
        data3: 0x4f35,
        data4: [0xa7, 0x46, 0xde, 0x8d, 0xb6, 0x36, 0x17, 0xe6],
    };
    const IID_IAUDIO_CLIENT: Guid = Guid {
        data1: 0x1cb9_ad4c,
        data2: 0xdbfa,
        data3: 0x4c32,
        data4: [0xb1, 0x78, 0xc2, 0xf5, 0x68, 0xa7, 0x03, 0xb2],
    };
    const IID_IAUDIO_CAPTURE_CLIENT: Guid = Guid {
        data1: 0xc8ad_bd64,
        data2: 0xe71e,
        data3: 0x48a0,
        data4: [0xa4, 0xde, 0x18, 0x5c, 0x39, 0x5c, 0xd3, 0x17],
    };

    const COINIT_MULTITHREADED: u32 = 0;
    const CLSCTX_ALL: u32 = 23;
    const E_RENDER: u32 = 0;
    const E_CONSOLE: u32 = 0;
    const AUDCLNT_SHAREMODE_SHARED: u32 = 0;
    const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
    const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;

    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            outer: *mut c_void,
            ctx: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
        fn CoTaskMemFree(pv: *mut c_void);
    }

    unsafe fn vtbl_fn(obj: *mut c_void, idx: usize) -> *const c_void {
        let vtbl = *(obj as *const *const *const c_void);
        *vtbl.add(idx)
    }

    unsafe fn release(obj: *mut c_void) {
        if obj.is_null() {
            return;
        }
        let f: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(vtbl_fn(obj, 2));
        f(obj);
    }

    pub fn run_loopback(
        running: Arc<AtomicBool>,
        ctl: Arc<DesktopAudioCtl>,
        tx: std::sync::mpsc::Sender<Vec<u8>>,
    ) {
        let Ok(mut enc) = new_encoder() else {
            return;
        };
        unsafe {
            let hr_co = CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED);
            let mut enumerator: *mut c_void = std::ptr::null_mut();
            if CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                std::ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut enumerator,
            ) != 0
                || enumerator.is_null()
            {
                if hr_co >= 0 {
                    CoUninitialize();
                }
                return;
            }

            // IMMDeviceEnumerator::GetDefaultAudioEndpoint (vtbl 4)
            let get_def: extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(vtbl_fn(enumerator, 4));
            let mut device: *mut c_void = std::ptr::null_mut();
            if get_def(enumerator, E_RENDER, E_CONSOLE, &mut device) != 0 || device.is_null() {
                release(enumerator);
                if hr_co >= 0 {
                    CoUninitialize();
                }
                return;
            }

            // IMMDevice::Activate (vtbl 3)
            let activate: extern "system" fn(
                *mut c_void,
                *const Guid,
                u32,
                *mut c_void,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(vtbl_fn(device, 3));
            let mut client: *mut c_void = std::ptr::null_mut();
            if activate(
                device,
                &IID_IAUDIO_CLIENT,
                CLSCTX_ALL,
                std::ptr::null_mut(),
                &mut client,
            ) != 0
                || client.is_null()
            {
                release(device);
                release(enumerator);
                if hr_co >= 0 {
                    CoUninitialize();
                }
                return;
            }

            // IAudioClient::GetMixFormat (vtbl 8)
            let get_fmt: extern "system" fn(*mut c_void, *mut *mut WaveFormatEx) -> i32 =
                std::mem::transmute(vtbl_fn(client, 8));
            let mut wfx: *mut WaveFormatEx = std::ptr::null_mut();
            if get_fmt(client, &mut wfx) != 0 || wfx.is_null() {
                release(client);
                release(device);
                release(enumerator);
                if hr_co >= 0 {
                    CoUninitialize();
                }
                return;
            }
            let channels = (*wfx).n_channels.max(1) as usize;
            let bits = (*wfx).w_bits_per_sample;
            let rate = (*wfx).n_samples_per_sec.max(1);

            // IAudioClient::Initialize (vtbl 3) — 100 ms buffer en modo loopback compartido
            let init: extern "system" fn(
                *mut c_void,
                u32,
                u32,
                i64,
                i64,
                *const WaveFormatEx,
                *const Guid,
            ) -> i32 = std::mem::transmute(vtbl_fn(client, 3));
            let init_ok = init(
                client,
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                1_000_000, // 100 ms (unidades de 100 ns)
                0,
                wfx,
                std::ptr::null(),
            ) == 0;
            CoTaskMemFree(wfx as *mut c_void);
            if !init_ok {
                release(client);
                release(device);
                release(enumerator);
                if hr_co >= 0 {
                    CoUninitialize();
                }
                return;
            }

            // IAudioClient::GetService (vtbl 14)
            let get_svc: extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
                std::mem::transmute(vtbl_fn(client, 14));
            let mut cap: *mut c_void = std::ptr::null_mut();
            if get_svc(client, &IID_IAUDIO_CAPTURE_CLIENT, &mut cap) != 0 || cap.is_null() {
                release(client);
                release(device);
                release(enumerator);
                if hr_co >= 0 {
                    CoUninitialize();
                }
                return;
            }

            // IAudioClient::Start (vtbl 10)
            let start: extern "system" fn(*mut c_void) -> i32 =
                std::mem::transmute(vtbl_fn(client, 10));
            let stop: extern "system" fn(*mut c_void) -> i32 =
                std::mem::transmute(vtbl_fn(client, 11));
            let get_next_pkt: extern "system" fn(*mut c_void, *mut u32) -> i32 =
                std::mem::transmute(vtbl_fn(cap, 5));
            let get_buf: extern "system" fn(
                *mut c_void,
                *mut *mut u8,
                *mut u32,
                *mut u32,
                *mut u64,
                *mut u64,
            ) -> i32 = std::mem::transmute(vtbl_fn(cap, 3));
            let rel_buf: extern "system" fn(*mut c_void, u32) -> i32 =
                std::mem::transmute(vtbl_fn(cap, 4));

            if start(client) == 0 {
                let mut accum = [0.0f32; AUDIO_FRAME_SAMPLES];
                let mut have = 0usize;
                let mut step_acc = 0.0f64;
                let ratio = rate as f64 / SAMPLE_RATE as f64;
                while running.load(Ordering::Acquire) {
                    let mut pkt_frames = 0u32;
                    if get_next_pkt(cap, &mut pkt_frames) != 0 || pkt_frames == 0 {
                        std::thread::sleep(Duration::from_millis(8));
                        continue;
                    }
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    let mut dev_pos = 0u64;
                    let mut qpc = 0u64;
                    if get_buf(cap, &mut data, &mut frames, &mut flags, &mut dev_pos, &mut qpc) == 0
                    {
                        let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT) != 0 || data.is_null();
                        let n = frames as usize;
                        for f in 0..n {
                            step_acc += 1.0;
                            if step_acc < ratio {
                                continue;
                            }
                            step_acc -= ratio;
                            let mono = if silent {
                                0.0
                            } else if bits == 32 {
                                let ptr = data as *const f32;
                                let mut sum = 0.0f32;
                                for c in 0..channels {
                                    sum += *ptr.add(f * channels + c);
                                }
                                sum / channels as f32
                            } else if bits == 16 {
                                let ptr = data as *const i16;
                                let mut sum = 0.0f32;
                                for c in 0..channels {
                                    sum += *ptr.add(f * channels + c) as f32 / 32768.0;
                                }
                                sum / channels as f32
                            } else {
                                0.0
                            };
                            accum[have] = mono;
                            have += 1;
                            if have == AUDIO_FRAME_SAMPLES {
                                have = 0;
                                if let Some(pkt) = encode_frame(&mut enc, &accum, &ctl) {
                                    if tx.send(pkt).is_err() {
                                        let _ = rel_buf(cap, frames);
                                        running.store(false, Ordering::Release);
                                        break;
                                    }
                                }
                            }
                        }
                        let _ = rel_buf(cap, frames);
                    }
                }
                let _ = stop(client);
            }

            release(cap);
            release(client);
            release(device);
            release(enumerator);
            if hr_co >= 0 {
                CoUninitialize();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_audio_encode_decode_y_mute_independiente() {
        let ctl = DesktopAudioCtl::default();
        let mut enc = new_encoder().expect("encoder");
        let mut rx = DesktopAudioRx::new().expect("rx");
        let mut frame = [0.0f32; AUDIO_FRAME_SAMPLES];
        for (i, s) in frame.iter_mut().enumerate() {
            *s = ((i as f32 * 0.05).sin()) * 0.2;
        }
        let pkt = encode_frame(&mut enc, &frame, &ctl).expect("pkt");
        assert!(rx.push_packet(&pkt, &ctl));
        let mut out = [0.0f32; AUDIO_FRAME_SAMPLES];
        rx.drain_into(&mut out);
        assert!(out.iter().any(|&v| v.abs() > 0.001));

        ctl.muted_local.store(true, Ordering::Relaxed);
        assert!(rx.push_packet(&pkt, &ctl));
        let mut muted_out = [0.0f32; AUDIO_FRAME_SAMPLES];
        rx.drain_into(&mut muted_out);
        assert!(muted_out.iter().all(|&v| v == 0.0));
    }
}
