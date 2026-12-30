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
    let rate = Arc::new(std::sync::atomic::AtomicU32::new(RATE as u32));
    let init_rate = platform::spawn_loopback(cap_tx, stop.clone(), rate.clone())?;
    rate.store(init_rate, Ordering::Relaxed);
    STATS.active.store(true, Ordering::Relaxed);
    let stop2 = stop.clone();
    let _ = std::thread::Builder::new()
        .name("desk-enc".into())
        .stack_size(384 * 1024)
        .spawn(move || {
            encode_loop(peers, cap_rx, rate, stop2);
        });
    log::info(&format!(
        "escritorio: compartiendo audio (loopback {init_rate} Hz)"
    ));
    crate::diag::event(&format!("audio de escritorio activo ({init_rate} Hz)"));
    Ok(DeskCtl { stop })
}

/// Hilo codificador: búfer propio, Opus 96 kbps perfil Audio, tramas de 10 ms.
fn encode_loop(
    peers: Peers,
    rx: std::sync::mpsc::Receiver<f32>,
    in_rate: Arc<std::sync::atomic::AtomicU32>,
    stop: Arc<AtomicBool>,
) {
    crate::jitter::boost_net_thread();
    let mut enc: Option<OpusEncoder> = None;
    let mut cur_rate = in_rate.load(Ordering::Relaxed);
    let mut res = Resampler::new(if cur_rate > 0 {
        cur_rate as f64 / RATE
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
        let r_now = in_rate.load(Ordering::Relaxed);
        if r_now > 0 && r_now != cur_rate {
            cur_rate = r_now;
            res.step = cur_rate as f64 / RATE;
        }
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
    use std::sync::Mutex;

    // ---- GUIDs verificados (MIDL / cabeceras oficiales) ----
    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Eq)]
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
    const IID_IUNKNOWN: Guid = Guid(
        0x00000000,
        0x0000,
        0x0000,
        [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    );
    const IID_IAGILE_OBJECT: Guid = Guid(
        0x94EA2B94,
        0xE9CC,
        0x49E0,
        [0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90],
    );
    const IID_ACTIVATE_HANDLER: Guid = Guid(
        0x41D949AB,
        0x9862,
        0x444A,
        [0x80, 0xF6, 0xC2, 0x61, 0x33, 0x4D, 0xA5, 0xEB],
    );

    // ---- tipos ----
    type HResult = i32;
    const S_OK: HResult = 0;
    const E_NOINTERFACE: HResult = 0x8000_4002u32 as i32;
    const AUDCLNT_E_DEVICE_INVALIDATED: HResult = 0x8889_0004u32 as i32;
    const CLSCTX_INPROC: u32 = 1;
    const COINIT_MULTITHREADED: u32 = 0;
    const E_RENDER: u32 = 0; // eDataFlow::eRender
    const E_CONSOLE: u32 = 0; // eRole::eConsole
    const SHAREMODE_SHARED: u32 = 0;
    const LOOPBACK_FLAG: u32 = 0x0002_0000; // AUDCLNT_STREAMFLAGS_LOOPBACK
    const AUTOCONVERT_FLAG: u32 = 0x8000_0000; // AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
    const SRC_DEFAULT_QUALITY: u32 = 0x0800_0000; // AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
    const BUFFER_SILENT: u32 = 0x2; // AUDCLNT_BUFFERFLAGS_SILENT (0x1 = DATA_DISCONTINUITY)
    const VT_BLOB: u16 = 65;
    const ACTIVATION_TYPE_PROCESS_LOOPBACK: u32 = 1;
    const PROCESS_LOOPBACK_EXCLUDE_TREE: u32 = 1;

    /// AUDIOCLIENT_ACTIVATION_PARAMS para excluir el propio proceso WalkieRust
    /// del loopback (Win10 20348+ / Win11): los demás ya NO se oyen a sí mismos.
    #[repr(C)]
    pub(super) struct AudioClientActivationParams {
        activation_type: u32,
        target_pid: u32,
        loopback_mode: u32,
    }

    #[repr(C)]
    pub(super) struct PropVariantBlob {
        vt: u16,
        reserved: [u16; 3],
        cb_size: u32,
        _pad: u32,
        blob_data: *mut u8,
    }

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
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    // ---- vtables (orden MIDL verificado) ----
    type Vfn = unsafe extern "system" fn() -> i32;
    #[repr(C)]
    struct IUnknownVt {
        query_interface: Vfn,
        add_ref: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> u32,
        release: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> u32,
    }
    #[repr(C)]
    struct AsyncOpVt {
        unk: IUnknownVt,
        get_activate_result: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            activate_hr: *mut HResult,
            out_unk: *mut *mut std::ffi::c_void,
        ) -> HResult,
    }
    #[repr(C)]
    struct HandlerVt {
        query_interface: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            iid: *const Guid,
            out: *mut *mut std::ffi::c_void,
        ) -> HResult,
        add_ref: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> u32,
        release: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> u32,
        activate_completed: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            op: *mut std::ffi::c_void,
        ) -> HResult,
    }
    #[repr(C)]
    struct CompletionHandler {
        vt: *const HandlerVt,
        refs: std::sync::atomic::AtomicU32,
        tx: Mutex<Option<std::sync::mpsc::SyncSender<Result<usize, HResult>>>>,
    }
    unsafe extern "system" fn ch_qi(
        this: *mut std::ffi::c_void,
        iid: *const Guid,
        out: *mut *mut std::ffi::c_void,
    ) -> HResult {
        let g = *iid;
        if g == IID_IUNKNOWN || g == IID_IAGILE_OBJECT || g == IID_ACTIVATE_HANDLER {
            *out = this;
            ch_addref(this);
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
    unsafe extern "system" fn ch_addref(this: *mut std::ffi::c_void) -> u32 {
        let me = &*(this as *const CompletionHandler);
        me.refs.fetch_add(1, Ordering::Relaxed) + 1
    }
    unsafe extern "system" fn ch_release(this: *mut std::ffi::c_void) -> u32 {
        let me = this as *mut CompletionHandler;
        let prev = (*me).refs.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            drop(Box::from_raw(me));
        }
        prev - 1
    }
    unsafe extern "system" fn ch_completed(
        this: *mut std::ffi::c_void,
        op: *mut std::ffi::c_void,
    ) -> HResult {
        let me = &*(this as *const CompletionHandler);
        let res = if op.is_null() {
            Err(-1)
        } else {
            let ovt = vtable::<AsyncOpVt>(op);
            let mut hr_act: HResult = -1;
            let mut unk: *mut std::ffi::c_void = std::ptr::null_mut();
            let hr = ((*ovt).get_activate_result)(op, &mut hr_act, &mut unk);
            if hr == S_OK && hr_act == S_OK && !unk.is_null() {
                Ok(unk as usize)
            } else {
                Err(if hr_act != S_OK { hr_act } else { hr })
            }
        };
        if let Some(tx) = me.tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(res);
        }
        S_OK
    }
    static HANDLER_VT: HandlerVt = HandlerVt {
        query_interface: ch_qi,
        add_ref: ch_addref,
        release: ch_release,
        activate_completed: ch_completed,
    };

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
        get_id: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            out_id: *mut *mut u16,
        ) -> HResult,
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
        rate_out: Arc<std::sync::atomic::AtomicU32>,
    ) -> anyhow::Result<u32> {
        let probe = Probe::run()?;
        let rate = probe.rate;
        let _ = std::thread::Builder::new()
            .name("desk-loopback".into())
            .stack_size(384 * 1024)
            .spawn(move || run_loopback(tx, stop, rate_out));
        Ok(rate)
    }

    /// Sondeo breve del formato del mezclador (sin iniciar la captura).
    /// Inicializa COM en el hilo llamador y lo deshace antes de volver.
    pub(super) struct Probe {
        rate: u32,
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
            let rate = if hr == S_OK && !fmt.is_null() {
                let r = unsafe { (*fmt).rate };
                unsafe { CoTaskMemFree(fmt as *mut std::ffi::c_void) };
                r
            } else {
                RATE as u32
            };
            unsafe {
                ((*cvt).unk.release)(client);
                ((*dvt).unk.release)(dev);
                ((*vt).unk.release)(enum_ptr);
            }
            Ok(Probe { rate })
        }
    }

    /// Intenta activar el loopback por proceso EXCLUYENDO el propio proceso
    /// de WalkieRust (Win10 20348+ / Win11). Evita eco de las voces de la
    /// llamada y sigue automáticamente el cambio de salida en Windows.
    fn try_open_process_loopback() -> Option<(*mut std::ffi::c_void, *mut std::ffi::c_void, WaveFmt)>
    {
        type ActivateAsync = unsafe extern "system" fn(
            device_path: *const u16,
            iid: *const Guid,
            params: *const PropVariantBlob,
            handler: *mut std::ffi::c_void,
            op: *mut *mut std::ffi::c_void,
        ) -> HResult;
        let func_ptr = unsafe {
            crate::camera_mf::sym("mmdevapi.dll", b"ActivateAudioInterfaceAsync\0").ok()?
        };
        let activate_async: ActivateAsync = unsafe { std::mem::transmute(func_ptr) };

        let mut act_params = AudioClientActivationParams {
            activation_type: ACTIVATION_TYPE_PROCESS_LOOPBACK,
            target_pid: unsafe { GetCurrentProcessId() },
            loopback_mode: PROCESS_LOOPBACK_EXCLUDE_TREE,
        };
        let pv = PropVariantBlob {
            vt: VT_BLOB,
            reserved: [0; 3],
            cb_size: std::mem::size_of::<AudioClientActivationParams>() as u32,
            _pad: 0,
            blob_data: &mut act_params as *mut _ as *mut u8,
        };
        let (tx, rx) = std::sync::mpsc::sync_channel::<Result<usize, HResult>>(1);
        let handler = Box::into_raw(Box::new(CompletionHandler {
            vt: &HANDLER_VT,
            refs: std::sync::atomic::AtomicU32::new(1),
            tx: Mutex::new(Some(tx)),
        }));
        let path: Vec<u16> = "VAD\\Process_Loopback\0".encode_utf16().collect();
        let mut op: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = unsafe {
            activate_async(
                path.as_ptr(),
                &IID_AUDIO_CLIENT,
                &pv,
                handler as *mut std::ffi::c_void,
                &mut op,
            )
        };
        if hr != S_OK {
            unsafe { ch_release(handler as *mut std::ffi::c_void) };
            log::warn(&format!(
                "escritorio: process loopback no disponible (hr={hr:#x})"
            ));
            return None;
        }
        let client_res = rx.recv_timeout(Duration::from_secs(3));
        // Liberar después de recibir el resultado (evita use-after-free si una
        // implementación no incrementa el contador antes de devolver S_OK).
        unsafe { ch_release(handler as *mut std::ffi::c_void) };
        if !op.is_null() {
            let ovt = unsafe { vtable::<AsyncOpVt>(op) };
            unsafe { ((*ovt).unk.release)(op) };
        }
        let client = match client_res {
            Ok(Ok(ptr)) => ptr as *mut std::ffi::c_void,
            Ok(Err(e)) => {
                log::warn(&format!(
                    "escritorio: process loopback rechazado (hr={e:#x})"
                ));
                return None;
            }
            Err(_) => {
                log::warn("escritorio: process loopback agotó tiempo de espera");
                return None;
            }
        };
        let fmt = WaveFmt {
            tag: 3, // WAVE_FORMAT_IEEE_FLOAT
            channels: 2,
            rate: RATE as u32,
            avg_bytes: (RATE as u32) * 2 * 4,
            block_align: 8,
            bits: 32,
            extra: 0,
        };
        let cvt = unsafe { vtable::<AudioClientVt>(client) };
        let hr = unsafe {
            ((*cvt).initialize)(
                client,
                SHAREMODE_SHARED,
                LOOPBACK_FLAG | AUTOCONVERT_FLAG | SRC_DEFAULT_QUALITY,
                2_000_000,
                0,
                &fmt,
                std::ptr::null(),
            )
        };
        if hr != S_OK {
            log::warn(&format!(
                "escritorio: process loopback Initialize hr={hr:#x}"
            ));
            unsafe { ((*cvt).unk.release)(client) };
            return None;
        }
        let mut capture: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = unsafe { ((*cvt).get_service)(client, &IID_AUDIO_CAPTURE, &mut capture) };
        if hr != S_OK || capture.is_null() {
            log::warn(&format!(
                "escritorio: process loopback GetService hr={hr:#x}"
            ));
            unsafe { ((*cvt).unk.release)(client) };
            return None;
        }
        if unsafe { ((*cvt).start)(client) } != S_OK {
            let cap_vt = unsafe { vtable::<CaptureVt>(capture) };
            unsafe {
                ((*cap_vt).unk.release)(capture);
                ((*cvt).unk.release)(client);
            }
            return None;
        }
        Some((client, capture, fmt))
    }

    unsafe fn default_render_id(
        enum_ptr: *mut std::ffi::c_void,
    ) -> Option<(String, *mut std::ffi::c_void)> {
        let vt = vtable::<EnumVt>(enum_ptr);
        let mut dev: *mut std::ffi::c_void = std::ptr::null_mut();
        if ((*vt).get_default_endpoint)(enum_ptr, E_RENDER, E_CONSOLE, &mut dev) != S_OK
            || dev.is_null()
        {
            return None;
        }
        let dvt = vtable::<DeviceVt>(dev);
        let mut id_ptr: *mut u16 = std::ptr::null_mut();
        let id = if ((*dvt).get_id)(dev, &mut id_ptr) == S_OK && !id_ptr.is_null() {
            let mut len = 0usize;
            while *id_ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(id_ptr, len));
            CoTaskMemFree(id_ptr as *mut std::ffi::c_void);
            s
        } else {
            String::new()
        };
        Some((id, dev))
    }

    unsafe fn open_device_loopback(
        dev: *mut std::ffi::c_void,
    ) -> Option<(*mut std::ffi::c_void, *mut std::ffi::c_void, WaveFmt)> {
        let dvt = vtable::<DeviceVt>(dev);
        let mut client: *mut std::ffi::c_void = std::ptr::null_mut();
        if ((*dvt).activate)(dev, &IID_AUDIO_CLIENT, 1, std::ptr::null_mut(), &mut client) != S_OK
            || client.is_null()
        {
            return None;
        }
        let cvt = vtable::<AudioClientVt>(client);
        let mut fmt: *mut WaveFmt = std::ptr::null_mut();
        if ((*cvt).get_mix_format)(client, &mut fmt) != S_OK || fmt.is_null() {
            ((*cvt).unk.release)(client);
            return None;
        }
        let fmt_copy = *fmt;
        let hr = ((*cvt).initialize)(
            client,
            SHAREMODE_SHARED,
            LOOPBACK_FLAG,
            2_000_000,
            0,
            fmt,
            std::ptr::null(),
        );
        CoTaskMemFree(fmt as *mut std::ffi::c_void);
        if hr != S_OK {
            ((*cvt).unk.release)(client);
            return None;
        }
        let mut capture: *mut std::ffi::c_void = std::ptr::null_mut();
        if ((*cvt).get_service)(client, &IID_AUDIO_CAPTURE, &mut capture) != S_OK
            || capture.is_null()
        {
            ((*cvt).unk.release)(client);
            return None;
        }
        if ((*cvt).start)(client) != S_OK {
            let cap_vt = vtable::<CaptureVt>(capture);
            ((*cap_vt).unk.release)(capture);
            ((*cvt).unk.release)(client);
            return None;
        }
        Some((client, capture, fmt_copy))
    }

    fn run_loopback(
        tx: std::sync::mpsc::SyncSender<f32>,
        stop: Arc<AtomicBool>,
        rate_out: Arc<std::sync::atomic::AtomicU32>,
    ) {
        let _com = unsafe { CoInitializeEx(0, COINIT_MULTITHREADED) };
        // 1) Camino preferido (Win10 20348+ / Win11): loopback de proceso
        //    excluyendo WalkieRust → CERO eco de la llamada y sigue cambios de
        //    salida automáticamente (fixes 6.8 y 6.9).
        if let Some((client, capture, fmt)) = try_open_process_loopback() {
            rate_out.store(fmt.rate, Ordering::Relaxed);
            log::info(&format!(
                "escritorio: loopback SIN ECO de la llamada ({} Hz, {} ch, {} b)",
                fmt.rate, fmt.channels, fmt.bits
            ));
            crate::diag::event("WASAPI process loopback (excluye WalkieRust)");
            pump_capture(client, capture, fmt, None, &tx, &stop);
            unsafe {
                let cvt = vtable::<AudioClientVt>(client);
                let cap_vt = vtable::<CaptureVt>(capture);
                ((*cvt).stop)(client);
                ((*cap_vt).unk.release)(capture);
                ((*cvt).unk.release)(client);
            }
            log::info("escritorio: loopback detenido y liberado");
            return;
        }

        // 2) Respaldo (Windows más antiguo): loopback de dispositivo con
        //    seguimiento automático si el usuario cambia la salida (fix 6.9).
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
            log::error(&format!("escritorio: CoCreateInstance hr={hr:#x}"));
            return;
        }
        while !stop.load(Ordering::Relaxed) {
            let Some((dev_id, dev)) = (unsafe { default_render_id(enum_ptr) }) else {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            };
            let opened = unsafe { open_device_loopback(dev) };
            unsafe {
                let dvt = vtable::<DeviceVt>(dev);
                ((*dvt).unk.release)(dev);
            }
            let Some((client, capture, fmt)) = opened else {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            };
            rate_out.store(fmt.rate, Ordering::Relaxed);
            log::info(&format!(
                "escritorio: loopback {} Hz, {} canales, {} bits (tag {:#x})",
                fmt.rate, fmt.channels, fmt.bits, fmt.tag
            ));
            crate::diag::event(&format!(
                "WASAPI loopback: {} Hz {}ch {}b",
                fmt.rate, fmt.channels, fmt.bits
            ));
            let switch = pump_capture(client, capture, fmt, Some((enum_ptr, &dev_id)), &tx, &stop);
            unsafe {
                let cvt = vtable::<AudioClientVt>(client);
                let cap_vt = vtable::<CaptureVt>(capture);
                ((*cvt).stop)(client);
                ((*cap_vt).unk.release)(capture);
                ((*cvt).unk.release)(client);
            }
            if !switch {
                break;
            }
            log::info("escritorio: salida cambiada, reabriendo loopback…");
        }
        unsafe {
            let vt = vtable::<EnumVt>(enum_ptr);
            ((*vt).unk.release)(enum_ptr);
        }
        log::info("escritorio: loopback detenido y liberado");
    }

    /// Lee paquetes del cliente de captura hasta `stop` o cambio de salida.
    /// Devuelve `true` si debe reabrirse en la nueva salida predeterminada.
    fn pump_capture(
        _client: *mut std::ffi::c_void,
        capture: *mut std::ffi::c_void,
        fmt_copy: WaveFmt,
        watch: Option<(*mut std::ffi::c_void, &str)>,
        tx: &std::sync::mpsc::SyncSender<f32>,
        stop: &Arc<AtomicBool>,
    ) -> bool {
        let cap_vt = unsafe { vtable::<CaptureVt>(capture) };
        let channels = fmt_copy.channels.max(1) as usize;
        let bits = fmt_copy.bits as usize;
        let mut last_dev_check = std::time::Instant::now();
        loop {
            if stop.load(Ordering::Relaxed) {
                return false;
            }
            if let Some((enum_ptr, cur_id)) = watch {
                if last_dev_check.elapsed() >= Duration::from_millis(1500) {
                    last_dev_check = std::time::Instant::now();
                    if let Some((new_id, dev)) = unsafe { default_render_id(enum_ptr) } {
                        unsafe {
                            let dvt = vtable::<DeviceVt>(dev);
                            ((*dvt).unk.release)(dev);
                        }
                        if !new_id.is_empty() && new_id != cur_id {
                            return true;
                        }
                    }
                }
            }
            let mut frames_next: u32 = 0;
            let hr = unsafe { ((*cap_vt).get_next_packet_size)(capture, &mut frames_next) };
            if hr == AUDCLNT_E_DEVICE_INVALIDATED {
                return watch.is_some();
            }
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
            if hr == AUDCLNT_E_DEVICE_INVALIDATED {
                return watch.is_some();
            }
            if hr != S_OK || n == 0 {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            if flags & BUFFER_SILENT == 0 && !data.is_null() {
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
                for _ in 0..(n as usize) {
                    let _ = tx.try_send(0.0);
                }
            }
            unsafe { ((*cap_vt).release_buffer)(capture, n) };
        }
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
        _rate_out: Arc<std::sync::atomic::AtomicU32>,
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

    #[cfg(windows)]
    #[test]
    fn loopback_struct_layouts_match_win32_x64() {
        // PropVariantBlob debe medir 24 B en x64 y ActivationParams 12 B.
        if cfg!(target_pointer_width = "64") {
            assert_eq!(
                std::mem::size_of::<crate::loopback::platform::PropVariantBlob>(),
                24
            );
        }
        assert_eq!(
            std::mem::size_of::<crate::loopback::platform::AudioClientActivationParams>(),
            12
        );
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
