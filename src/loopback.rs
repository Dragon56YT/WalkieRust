//! WALKIERUST · Beta 0.11 · Fase 5 — Audio de escritorio (WASAPI loopback).
//!
//! Captura lo que suena en la SALIDA del PC (render loopback) y lo envía como
//! **flujo Opus INDEPENDIENTE del micrófono** (§1: voz / escritorio / vídeo
//! son tres carriles separados; §5: búfer propio, nunca bloquea al micro).
//!
//! Windows: WASAPI en FFI crudo (mismo estilo que `SetThreadExecutionState`
//! en `audio.rs`), GUIDs verificados contra las cabeceras MIDL de Windows:
//! - CLSID_MMDeviceEnumerator {BCDE0395-E52F-467C-8E3D-C4579291692E}
//! - IID_IMMDeviceEnumerator {A95664D2-9614-4F35-A746-DE8DB63617E6}
//! - IID_IAudioClient        {1CB9AD4C-DBFA-4C32-B178-C2F568A703B2}
//! - IID_IAudioCaptureClient {C8ADBD64-E71E-48A0-A4DE-185C395CD317}
//!
//! Aviso antieco (§5): si compartes el escritorio mientras el juego/la
//! llamada suena por ALTAVOCES, los demás se oirán a sí mismos por tu
//! escritorio. Se avisa en la interfaz al activarlo (recomendado: auriculares).
//!
//! Otras plataformas: no disponible (se informa con claridad, sin pánico).

use crate::jitter::{Resampler, RATE};
use crate::log;
use crate::protocol::{encode_desk_end, encode_desk_into, AUDIO_PACKET_MAX};
use crate::state::Peers;
use rusty_opus::{Application, OpusEncoder};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Anillo de captura de escritorio: 16K muestras mono (~340 ms de margen).
const DESK_RING_CAP: usize = 1 << 14;

pub struct DeskStats {
    /// frames Opus de escritorio enviados.
    pub tx_frames: AtomicU64,
    /// ¿activo? (para el panel de diagnóstico y la UI).
    pub active: AtomicBool,
}

pub static STATS: DeskStats = DeskStats {
    tx_frames: AtomicU64::new(0),
    active: AtomicBool::new(false),
};

/// Manejo del envío de audio de escritorio (parar libera todo).
pub struct DeskCtl {
    stop: Arc<AtomicBool>,
}

impl DeskCtl {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        STATS.active.store(false, Ordering::Relaxed);
    }
}

impl DeskCtl {
    /// Parado, pedido o porque el dispositivo de audio desapareció.
    pub fn ended(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

impl Drop for DeskCtl {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Empieza a enviar el audio del escritorio. Requiere acción explícita del
/// usuario (nunca automático). Devuelve el control para pararlo.
pub fn share_desk(peers: Peers) -> anyhow::Result<DeskCtl> {
    let stop = Arc::new(AtomicBool::new(false));
    let (cap_tx, cap_rx) = std::sync::mpsc::sync_channel::<f32>(DESK_RING_CAP);
    let rate = platform::spawn_loopback(cap_tx, stop.clone())?;
    STATS.active.store(true, Ordering::Relaxed);
    let stop2 = stop.clone();
    let _ = std::thread::Builder::new()
        .name("desk-enc".into())
        .stack_size(384 * 1024)
        .spawn(move || {
            encode_loop(peers, cap_rx, rate, stop2);
        });
    log::info(&format!(
        "escritorio: compartiendo audio (loopback {rate} Hz)"
    ));
    crate::diag::event(&format!("audio de escritorio activo ({rate} Hz)"));
    Ok(DeskCtl { stop })
}

/// Hilo codificador: búfer propio, Opus 96 kbps perfil Audio, tramas de 10 ms.
fn encode_loop(
    peers: Peers,
    rx: std::sync::mpsc::Receiver<f32>,
    in_rate: u32,
    stop: Arc<AtomicBool>,
) {
    crate::jitter::boost_net_thread();
    let mut enc: Option<OpusEncoder> = None;
    let mut res = Resampler::new(if in_rate > 0 {
        in_rate as f64 / RATE
    } else {
        1.0
    });
    let mut chunk = [0f32; crate::audio::CHUNK];
    let mut have = 0usize;
    let mut seq = 0u32;
    let mut pkt = [0u8; AUDIO_PACKET_MAX];
    let mut opus_out = [0u8; AUDIO_PACKET_MAX];
    let mut was_sending = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            if was_sending {
                // despedida limpia del carril (el jitter del receptor la usa)
                send_all(&peers, encode_desk_end(seq.wrapping_sub(1)).to_vec());
            }
            return;
        }
        let first = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(s) => s,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                // el loopback murió (dispositivo fuera, sesión cerrada)
                if was_sending {
                    send_all(&peers, encode_desk_end(seq.wrapping_sub(1)).to_vec());
                }
                STATS.active.store(false, Ordering::Relaxed);
                stop.store(true, Ordering::Relaxed);
                return;
            }
        };
        // Drenar lo acumulado sin bloquearse, codificando CADA trama completa:
        // antes todo lo que pasaba de la primera trama se descartaba (cortes).
        let mut next = Some(first);
        while let Some(s) = next {
            res.push(s, |o| {
                chunk[have] = o;
                have += 1;
                if have < chunk.len() {
                    return;
                }
                have = 0;
                let e = enc.get_or_insert_with(|| {
                    let mut e = OpusEncoder::new(RATE as i32, 1, Application::Audio)
                        .expect("opus encoder escritorio");
                    e.bitrate_bps = 96_000; // música: perfil Audio
                    e.complexity = 5;
                    e.use_inband_fec = true;
                    e.packet_loss_perc = 5;
                    e
                });
                if let Ok(n) = e.encode(&chunk, chunk.len(), &mut opus_out) {
                    let len = encode_desk_into(&mut pkt, seq, &opus_out[..n]);
                    seq = seq.wrapping_add(1);
                    STATS.tx_frames.fetch_add(1, Ordering::Relaxed);
                    send_all(&peers, pkt[..len].to_vec());
                    was_sending = true;
                }
            });
            next = rx.try_recv().ok();
        }
    }
}

fn send_all(peers: &Peers, pkt: Vec<u8>) {
    let b = bytes::Bytes::from(pkt);
    let g = peers.lock().unwrap_or_else(|e| e.into_inner());
    for p in g.values() {
        let _ = p.conn.send_datagram(b.clone());
    }
}

// ---------------------------------------------------------------------------
// plataforma
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod platform {
    use super::*;

    // ---- GUIDs verificados (MIDL / cabeceras oficiales) ----
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid(u32, u16, u16, [u8; 8]);

    const CLSID_MMDEV_ENUM: Guid = Guid(
        0xBCDE0395,
        0xE52F,
        0x467C,
        [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
    );
    const IID_IMMDEV_ENUM: Guid = Guid(
        0xA95664D2,
        0x9614,
        0x4F35,
        [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
    );
    const IID_AUDIO_CLIENT: Guid = Guid(
        0x1CB9AD4C,
        0xDBFA,
        0x4C32,
        [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
    );
    const IID_AUDIO_CAPTURE: Guid = Guid(
        0xC8ADBD64,
        0xE71E,
        0x48A0,
        [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
    );

    // ---- tipos ----
    type HResult = i32;
    const S_OK: HResult = 0;
    const CLSCTX_INPROC: u32 = 1;
    const COINIT_MULTITHREADED: u32 = 0;
    const E_RENDER: u32 = 0; // eDataFlow::eRender
    const E_CONSOLE: u32 = 0; // eRole::eConsole
    const SHAREMODE_SHARED: u32 = 0;
    const LOOPBACK_FLAG: u32 = 0x0002_0000; // AUDCLNT_STREAMFLAGS_LOOPBACK
    const BUFFER_SILENT: u32 = 0x1; // AUDCLNT_BUFFERFLAGS_SILENT

    /// WAVEFORMATEX (solo los campos que usamos; el layout completo son 18 B).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct WaveFmt {
        tag: u16,
        channels: u16,
        rate: u32,
        avg_bytes: u32,
        block_align: u16,
        bits: u16,
        extra: u16,
    }

    // ---- FFI ----
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: isize, flags: u32) -> HResult;
        fn CoCreateInstance(
            clsid: *const Guid,
            outer: isize,
            ctx: u32,
            iid: *const Guid,
            out: *mut *mut std::ffi::c_void,
        ) -> HResult;
        fn CoTaskMemFree(p: *mut std::ffi::c_void);
        fn CoUninitialize();
    }

    // ---- vtables (orden MIDL verificado) ----
    type Vfn = unsafe extern "system" fn() -> i32;
    #[repr(C)]
    struct IUnknownVt {
        query_interface: Vfn,
        add_ref: Vfn,
        release: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> u32,
    }
    /// IMMDeviceEnumerator: EnumAudioEndpoints, GetDefaultAudioEndpoint, …
    #[repr(C)]
    struct EnumVt {
        unk: IUnknownVt,
        enum_audio_endpoints: Vfn,
        get_default_endpoint: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            flow: u32,
            role: u32,
            out: *mut *mut std::ffi::c_void,
        ) -> HResult,
        get_device: Vfn,
        register_cb: Vfn,
        unregister_cb: Vfn,
    }
    /// IMMDevice: Activate, OpenPropertyStore, GetId, GetState.
    #[repr(C)]
    struct DeviceVt {
        unk: IUnknownVt,
        activate: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            iid: *const Guid,
            ctx: u32,
            params: *mut std::ffi::c_void,
            out: *mut *mut std::ffi::c_void,
        ) -> HResult,
        open_property_store: Vfn,
        get_id: Vfn,
        get_state: Vfn,
    }
    /// IAudioClient: Initialize, GetBufferSize, GetStreamLatency,
    /// GetCurrentPadding, IsFormatSupported, GetMixFormat, GetDevicePeriod,
    /// Start, Stop, Reset, SetEventHandle, GetService.
    #[repr(C)]
    struct AudioClientVt {
        unk: IUnknownVt,
        initialize: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            share: u32,
            flags: u32,
            dur_100ns: i64,
            periodicity: i64,
            fmt: *const WaveFmt,
            session: *const Guid,
        ) -> HResult,
        get_buffer_size: Vfn,
        get_stream_latency: Vfn,
        get_current_padding: Vfn,
        is_format_supported: Vfn,
        get_mix_format: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            out: *mut *mut WaveFmt,
        ) -> HResult,
        get_device_period: Vfn,
        start: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> HResult,
        stop: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> HResult,
        reset: Vfn,
        set_event_handle: Vfn,
        get_service: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            iid: *const Guid,
            out: *mut *mut std::ffi::c_void,
        ) -> HResult,
    }
    /// IAudioCaptureClient: GetBuffer, ReleaseBuffer, GetNextPacketSize.
    #[repr(C)]
    struct CaptureVt {
        unk: IUnknownVt,
        get_buffer: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            out_data: *mut *mut u8,
            out_frames: *mut u32,
            out_flags: *mut u32,
            dev_pos: *mut u64,
            qpc_pos: *mut u64,
        ) -> HResult,
        release_buffer:
            unsafe extern "system" fn(this: *mut std::ffi::c_void, frames: u32) -> HResult,
        get_next_packet_size:
            unsafe extern "system" fn(this: *mut std::ffi::c_void, out_frames: *mut u32) -> HResult,
    }

    unsafe fn vtable<T>(ptr: *mut std::ffi::c_void) -> *const T {
        *(ptr as *const *const T)
    }

    /// Arranca el hilo de loopback WASAPI. Devuelve la frecuencia real del
    /// mezclador (normalmente 44,1/48 kHz) que el codificador remuestrea.
    pub(super) fn spawn_loopback(
        tx: std::sync::mpsc::SyncSender<f32>,
        stop: Arc<AtomicBool>,
    ) -> anyhow::Result<u32> {
        let probe = Probe::run()?;
        let rate = probe.rate;
        let _ = std::thread::Builder::new()
            .name("desk-loopback".into())
            .stack_size(384 * 1024)
            .spawn(move || run_loopback(tx, stop));
        Ok(rate)
    }

    /// Sondeo breve del formato del mezclador (sin iniciar la captura).
    /// Inicializa COM en el hilo llamador y lo deshace antes de volver.
    pub(super) struct Probe {
        rate: u32,
        channels: u16,
        bits: u16,
        tag: u16,
    }

    impl Probe {
        pub(super) fn run() -> anyhow::Result<Self> {
            let com = unsafe { CoInitializeEx(0, COINIT_MULTITHREADED) };
            let r = Self::probe();
            if com == S_OK {
                unsafe { CoUninitialize() };
            }
            r
        }

        fn probe() -> anyhow::Result<Self> {
            let mut enum_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let hr = unsafe {
                CoCreateInstance(
                    &CLSID_MMDEV_ENUM,
                    0,
                    CLSCTX_INPROC,
                    &IID_IMMDEV_ENUM,
                    &mut enum_ptr,
                )
            };
            if hr != S_OK || enum_ptr.is_null() {
                anyhow::bail!("WASAPI: no pude crear el enumerador (hr={hr:#x})");
            }
            let vt = unsafe { vtable::<EnumVt>(enum_ptr) };
            let mut dev: *mut std::ffi::c_void = std::ptr::null_mut();
            let hr =
                unsafe { ((*vt).get_default_endpoint)(enum_ptr, E_RENDER, E_CONSOLE, &mut dev) };
            if hr != S_OK || dev.is_null() {
                unsafe { ((*vt).unk.release)(enum_ptr) };
                anyhow::bail!("WASAPI: sin dispositivo de salida (hr={hr:#x})");
            }
            let dvt = unsafe { vtable::<DeviceVt>(dev) };
            let mut client: *mut std::ffi::c_void = std::ptr::null_mut();
            let hr = unsafe {
                ((*dvt).activate)(dev, &IID_AUDIO_CLIENT, 1, std::ptr::null_mut(), &mut client)
            };
            if hr != S_OK || client.is_null() {
                unsafe {
                    ((*vt).unk.release)(enum_ptr);
                    ((*dvt).unk.release)(dev);
                };
                anyhow::bail!("WASAPI: IAudioClient no disponible (hr={hr:#x})");
            }
            let cvt = unsafe { vtable::<AudioClientVt>(client) };
            let mut fmt: *mut WaveFmt = std::ptr::null_mut();
            let hr = unsafe { ((*cvt).get_mix_format)(client, &mut fmt) };
            let (rate, channels, bits, tag) = if hr == S_OK && !fmt.is_null() {
                let f = unsafe { *fmt };
                let r = (f.rate, f.channels, f.bits, f.tag);
                unsafe { CoTaskMemFree(fmt as *mut std::ffi::c_void) };
                r
            } else {
                (RATE as u32, 2, 32, 3)
            };
            unsafe {
                ((*cvt).unk.release)(client);
                ((*dvt).unk.release)(dev);
                ((*vt).unk.release)(enum_ptr);
            }
            Ok(Probe {
                rate,
                channels,
                bits,
                tag,
            })
        }
    }

    fn run_loopback(tx: std::sync::mpsc::SyncSender<f32>, stop: Arc<AtomicBool>) {
        let _com = unsafe { CoInitializeEx(0, COINIT_MULTITHREADED) };
        let mut enum_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_MMDEV_ENUM,
                0,
                CLSCTX_INPROC,
                &IID_IMMDEV_ENUM,
                &mut enum_ptr,
            )
        };
        if hr != S_OK {
            log::error(&format!("escritorio: CoCreateInstance hr={hr:#x}"));
            return;
        }
        let vt = unsafe { vtable::<EnumVt>(enum_ptr) };
        let mut dev: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = unsafe { ((*vt).get_default_endpoint)(enum_ptr, E_RENDER, E_CONSOLE, &mut dev) };
        if hr != S_OK {
            log::error(&format!("escritorio: sin salida (hr={hr:#x})"));
            unsafe { ((*vt).unk.release)(enum_ptr) };
            return;
        }
        let dvt = unsafe { vtable::<DeviceVt>(dev) };
        let mut client: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = unsafe {
            ((*dvt).activate)(dev, &IID_AUDIO_CLIENT, 1, std::ptr::null_mut(), &mut client)
        };
        if hr != S_OK {
            log::error(&format!("escritorio: Activate hr={hr:#x}"));
            unsafe {
                ((*vt).unk.release)(enum_ptr);
                ((*dvt).unk.release)(dev);
            }
            return;
        }
        let cvt = unsafe { vtable::<AudioClientVt>(client) };
        let mut fmt: *mut WaveFmt = std::ptr::null_mut();
        if unsafe { ((*cvt).get_mix_format)(client, &mut fmt) } != S_OK || fmt.is_null() {
            log::error("escritorio: sin formato de mezcla");
            unsafe { ((*cvt).unk.release)(client) };
            unsafe {
                ((*vt).unk.release)(enum_ptr);
                ((*dvt).unk.release)(dev);
            }
            return;
        }
        let fmt_copy = unsafe { *fmt };
        // loopback en modo COMPARTIDO con el formato del mezclador
        let hr = unsafe {
            ((*cvt).initialize)(
                client,
                SHAREMODE_SHARED,
                LOOPBACK_FLAG,
                2_000_000, // 200 ms de búfer (100 ns/unidad)
                0,
                fmt,
                std::ptr::null(),
            )
        };
        unsafe { CoTaskMemFree(fmt as *mut std::ffi::c_void) };
        if hr != S_OK {
            log::error(&format!("escritorio: Initialize hr={hr:#x}"));
            unsafe { ((*cvt).unk.release)(client) };
            unsafe {
                ((*vt).unk.release)(enum_ptr);
                ((*dvt).unk.release)(dev);
            }
            return;
        }
        let mut capture: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = unsafe { ((*cvt).get_service)(client, &IID_AUDIO_CAPTURE, &mut capture) };
        if hr != S_OK || capture.is_null() {
            log::error(&format!("escritorio: GetService hr={hr:#x}"));
            unsafe { ((*cvt).unk.release)(client) };
            unsafe {
                ((*vt).unk.release)(enum_ptr);
                ((*dvt).unk.release)(dev);
            }
            return;
        }
        let cap_vt = unsafe { vtable::<CaptureVt>(capture) };
        if unsafe { ((*cvt).start)(client) } != S_OK {
            log::error("escritorio: Start falló");
            unsafe {
                ((*cap_vt).unk.release)(capture);
                ((*cvt).unk.release)(client);
                ((*vt).unk.release)(enum_ptr);
                ((*dvt).unk.release)(dev);
            }
            return;
        }
        let channels = fmt_copy.channels.max(1) as usize;
        let bits = fmt_copy.bits as usize;
        let tag = fmt_copy.tag;
        let rate_hz = fmt_copy.rate;
        log::info(&format!(
            "escritorio: loopback {rate_hz} Hz, {channels} canales, {bits} bits (tag {tag:#x})"
        ));
        crate::diag::event(&format!(
            "WASAPI loopback: {} Hz {channels}ch {bits}b",
            fmt_copy.rate
        ));
        // bucle de captura
        loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let mut frames_next: u32 = 0;
            let hr = unsafe { ((*cap_vt).get_next_packet_size)(capture, &mut frames_next) };
            if hr != S_OK || frames_next == 0 {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut n: u32 = 0;
            let mut flags: u32 = 0;
            let hr = unsafe {
                ((*cap_vt).get_buffer)(
                    capture,
                    &mut data,
                    &mut n,
                    &mut flags,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if hr != S_OK || n == 0 {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            if flags & BUFFER_SILENT == 0 && !data.is_null() {
                // f32 (tag 3/0xFFFE+float) o i16: mezcla a mono
                let bytes = (n as usize) * channels * (bits / 8);
                if bits == 32 {
                    let s = unsafe { std::slice::from_raw_parts(data as *const f32, bytes / 4) };
                    push_mono(s, channels, |v| {
                        let _ = tx.try_send(v);
                    });
                } else if bits == 16 {
                    let s = unsafe { std::slice::from_raw_parts(data as *const i16, bytes / 2) };
                    push_mono(s, channels, |v| {
                        let _ = tx.try_send(v / 32768.0);
                    });
                }
            } else {
                // silencio: mantener el caudal para que el jitter no reseque
                for _ in 0..(n as usize) {
                    let _ = tx.try_send(0.0);
                }
            }
            unsafe { ((*cap_vt).release_buffer)(capture, n) };
        }
        // limpieza correcta de TODO (§arquitectura: parar libera)
        unsafe {
            ((*cvt).stop)(client);
            ((*cap_vt).unk.release)(capture);
            ((*cvt).unk.release)(client);
            ((*vt).unk.release)(enum_ptr);
            ((*dvt).unk.release)(dev);
        }
        log::info("escritorio: loopback detenido y liberado");
    }

    /// Mezcla N canales a mono sin alocar (f32 o i16 por genéricos).
    #[inline]
    fn push_mono<T: Copy + Into<f32>>(s: &[T], channels: usize, mut push: impl FnMut(f32)) {
        let ch = channels.max(1);
        let inv = 1.0 / ch as f32;
        for frame in s.chunks(ch) {
            let mut sum = 0.0f32;
            for &x in frame {
                sum += x.into();
            }
            push(sum * inv);
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub(super) fn spawn_loopback(
        _tx: std::sync::mpsc::SyncSender<f32>,
        _stop: Arc<AtomicBool>,
    ) -> anyhow::Result<u32> {
        anyhow::bail!("audio de escritorio: solo disponible en Windows (WASAPI loopback)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn loopback_probe_reporta_formato_o_error_claro() {
        // En CI de Windows debe funcionar; en máquinas sin salida da error
        // legible — ambos casos son válidos, lo que no vale es un pánico.
        let _ = crate::loopback::platform::Probe::run();
    }

    #[test]
    fn desk_ctl_stop_marca_inactivo() {
        // sin arrancar nada real: el control es una envoltura atómica
        let ctl = DeskCtl {
            stop: Arc::new(AtomicBool::new(false)),
        };
        ctl.stop();
        assert!(ctl.stop.load(Ordering::Relaxed));
    }

    // ---- Fase 6 · integración sin red ----

    #[test]
    fn desk_audio_ida_y_vuelta_con_jitter_propio() {
        // El paquete de escritorio (kind 8) por el camino EXACTO de la red:
        // `encode_desk_into` → `decode_desk` → jitter APARTE del de voz (§5).
        let mut enc =
            rusty_opus::OpusEncoder::new(48_000, 1, rusty_opus::Application::Voip).unwrap();
        let mut desk = crate::jitter::Jitter::default();
        let voz = crate::jitter::Jitter::default();
        let pcm = [0.05f32; 480];
        let mut opus = [0u8; 1275];
        let mut pkt = [0u8; crate::protocol::AUDIO_PACKET_MAX];
        for seq in 0..120u32 {
            let n = enc.encode(&pcm, 480, &mut opus).unwrap();
            let len = crate::protocol::encode_desk_into(&mut pkt, seq, &opus[..n]);
            let (s, o) = crate::protocol::decode_desk(&pkt[..len]).expect("desk");
            assert_eq!(s, seq);
            desk.push(s, o);
            // búfer independiente: el de voz no se entera
            assert_eq!(voz.buffered_frames_pub(), 0);
        }
        assert!(
            desk.buffered_frames_pub() > 0,
            "el jitter de escritorio se llena"
        );
        // despedida de la fuente y drenado sin pánico
        desk.mark_end(119);
        let mut total = 0f64;
        for _ in 0..48_000 {
            total += desk.pop() as f64;
        }
        assert!(total != 0.0, "debe salir sonido del escritorio (tono 0.05)");
    }
}
