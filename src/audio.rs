//! Motor de audio (Alfa 1):
//! - **48 kHz mono en tramas de 10 ms** (cero remuestreo en PCs estándar).
//! - **Opus en Rust puro (`rusty-opus`)**: ~48 kbps, complejidad 5, FEC + DTX.
//! - **Cancelación de eco opcional (`sonora` AEC3 en Rust puro)**: apagada por
//!   defecto (se crea de forma perezosa y se libera al apagarla -> 0 CPU y 0 RAM
//!   extra para quien usa auriculares).
//! - Los callbacks de cpal solo tocan buffers circulares SPSC: sin bloqueos ni heap.
//! - El micrófono SOLO se abre en llamada o en prueba de micro.
//! - La salida funciona de forma independiente aunque falle o falte el micro.

use crate::jitter::{boost_thread, soft_clip, Resampler, TimerResGuard, RATE};
use crate::log;
use crate::protocol::{
    encode_audio_end, encode_opus_into, AUDIO_END_BYTES, AUDIO_FRAME_SAMPLES, AUDIO_PACKET_MAX,
};
use crate::sounds::Snd;
use crate::spsc::Spsc;
use crate::state::{get_f32, set_f32, Peers};
use anyhow::{bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use rusty_opus::{Application, OpusEncoder};
use sonora::config::{EchoCanceller, HighPassFilter, NoiseSuppression, NoiseSuppressionLevel};
use sonora::{AudioProcessing, Config, StreamConfig};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::Sender as StdSender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const CHUNK: usize = AUDIO_FRAME_SAMPLES; // 480 muestras = 10 ms a 48 kHz

const RING_IN_CAP: usize = 1 << 13; // 32 KB (~170 ms mono @ 48 kHz; -75 % RAM)
const RING_OUT_CAP: usize = 1 << 11; // 8 KB (~42 ms mezcla máx.; -75 % RAM)
const TEST_CAP: usize = 1 << 13; // 32 KB
const AEC_REF_CAP: usize = 1 << 13; // 32 KB referencia AEC3 (~170 ms)
const OUT_HIGH: usize = 480; // mantener <= 10 ms de mezcla por delante (ultra-baja latencia)

/// Paquete fijo de voz sin reserva en heap.
#[allow(clippy::large_enum_variant)] // deliberado: búfer inline fijo, 0 allocs por trama en el camino de voz
pub enum AudioPkt {
    Frame {
        buf: [u8; AUDIO_PACKET_MAX],
        len: usize,
    },
    End([u8; AUDIO_END_BYTES]),
}

/// cpal::Stream no es Send en todos los hosts; se guarda tras este envoltorio
/// (el stream se apaga antes de moverse de hilo).
struct SendStream(#[allow(dead_code)] cpal::Stream);
unsafe impl Send for SendStream {}
unsafe impl Sync for SendStream {}

/// Controles en caliente, compartidos entre hilos (todo atómico).
pub struct Ctl {
    pub mic_level: AtomicU32, // bits de f32: RMS del micro (sin puertas)
    pub mic_peak: AtomicU32,  // TEMP-TEST: pico del micro (0..1+)
    pub mic_muted: AtomicBool,
    pub deafened: AtomicBool,
    pub ptt: AtomicBool,
    pub ptt_by_key: AtomicBool, // el PTT lo abrió el atajo físico (no el botón en pantalla)
    pub auto_level: AtomicBool, // Beta 5 QoL: igualar volúmenes entre personas (suave)
    pub hold: AtomicBool,       // Beta 6 QoL: llamada en espera (ni oyes ni transmites, sin colgar)
    pub test: AtomicBool,
    pub in_call: AtomicBool,
    pub ringing: AtomicBool,
    pub aec: AtomicBool,       // cancelación de eco (altavoces)
    pub ns_level: AtomicU8,    // supresión de ruido: 0=off, 1=suave, 2=media, 3=alta
    pub ns_mix: AtomicU32,     // bits de f32: mezcla wet/dry 0..1
    pub mic_gain: AtomicU32,   // bits de f32: ganancia de micro 0..2
    pub master_vol: AtomicU32, // bits de f32: volumen general de la llamada 0..2
    pub dnd: AtomicBool,       // modo "No molestar"
    pub join_leave_sounds: AtomicBool,
    pub overlay_enabled: AtomicBool,
    pub mute_notes_in_call: AtomicBool,
    pub prevent_sleep: AtomicBool, // evitar suspensión de Windows durante llamada
    pub tone_seq: AtomicU32,       // contador de tono de prueba de salida
    pub ptt_tail_ms: AtomicU16,    // cola al soltar PTT (0..400 ms)
    pub test_loss_pct: AtomicU8,   // 0, 5 o 15 % pérdida simulada en prueba de micro
    pub mode: AtomicU8,
    pub threshold: AtomicU32,          // bits de f32: amplitud
    pub sounds: AtomicU32,             // bits de f32: 0..1
    pub in_rate: AtomicU32,            // frecuencia real del dispositivo de entrada
    pub out_rate: AtomicU32,           // frecuencia real del dispositivo de salida
    pub tx_frames: AtomicU32,          // tramas Opus enviadas (para comprobar "te reciben")
    pub tx_net_ok: AtomicU32,          // TEMP-TEST: datagramas enviados OK
    pub tx_net_err: AtomicU32,         // TEMP-TEST: datagramas fallidos al enviar
    pub rx_audio_bad: AtomicU32,       // TEMP-TEST: datagramas AUDIO malformados
    pub ring_in_drops: AtomicU32,      // TEMP-TEST: muestras descartadas en captura
    pub ring_out_underruns: AtomicU32, // TEMP-TEST: muestras vacías en callback salida
    pub opus_enc_us: AtomicU32,        // TEMP-TEST: coste codificación Opus (µs)
    pub aec_us: AtomicU32,             // TEMP-TEST: coste AEC3 (µs)
    // Beta 0.11 · Modo Debug: acumulados de decodificación (µs y nº de tramas)
    // para calcular el coste medio por trama en el panel de diagnóstico.
    pub opus_dec_us: AtomicU64,
    pub opus_dec_n: AtomicU32,
    // Beta 0.11 · Sidetone (monitorización de micro): copia local del micro
    // directo a la salida, sin pasar por la red. Volumen propio e independiente.
    pub side: AtomicBool,
    pub side_call_only: AtomicBool, // activa solo en llamada (no en prueba de micro)
    pub side_vol: AtomicU32,        // bits de f32: volumen propio 0..2
    // Beta 0.11 · Fase 5: volumen del audio de escritorio RECIBIDO (0..2) y
    // silencio exclusivo del escritorio (no afecta a la voz, §1.5).
    pub desk_vol: AtomicU32,
    pub desk_muted: AtomicBool,
    pub rebuild_in: AtomicBool,
    pub rebuild_out: AtomicBool,
    wake: (Mutex<bool>, Condvar),
}

impl Ctl {
    pub fn new(mode: u8, threshold: f32, sounds: f32) -> Self {
        Self {
            mic_level: AtomicU32::new(0),
            mic_peak: AtomicU32::new(0),
            mic_muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            ptt: AtomicBool::new(false),
            ptt_by_key: AtomicBool::new(false),
            auto_level: AtomicBool::new(true),
            hold: AtomicBool::new(false),
            test: AtomicBool::new(false),
            in_call: AtomicBool::new(false),
            ringing: AtomicBool::new(false),
            aec: AtomicBool::new(false),
            ns_level: AtomicU8::new(0),
            ns_mix: AtomicU32::new(1.0f32.to_bits()),
            mic_gain: AtomicU32::new(1.0f32.to_bits()),
            master_vol: AtomicU32::new(1.0f32.to_bits()),
            dnd: AtomicBool::new(false),
            join_leave_sounds: AtomicBool::new(true),
            overlay_enabled: AtomicBool::new(false),
            mute_notes_in_call: AtomicBool::new(false),
            prevent_sleep: AtomicBool::new(true),
            tone_seq: AtomicU32::new(0),
            ptt_tail_ms: AtomicU16::new(150),
            test_loss_pct: AtomicU8::new(0),
            mode: AtomicU8::new(mode),
            threshold: AtomicU32::new(threshold.to_bits()),
            sounds: AtomicU32::new(sounds.to_bits()),
            in_rate: AtomicU32::new(RATE as u32),
            out_rate: AtomicU32::new(RATE as u32),
            tx_frames: AtomicU32::new(0),
            tx_net_ok: AtomicU32::new(0),
            tx_net_err: AtomicU32::new(0),
            rx_audio_bad: AtomicU32::new(0),
            ring_in_drops: AtomicU32::new(0),
            ring_out_underruns: AtomicU32::new(0),
            opus_enc_us: AtomicU32::new(0),
            aec_us: AtomicU32::new(0),
            opus_dec_us: AtomicU64::new(0),
            opus_dec_n: AtomicU32::new(0),
            side: AtomicBool::new(false),
            side_call_only: AtomicBool::new(true),
            side_vol: AtomicU32::new(1.0f32.to_bits()),
            desk_vol: AtomicU32::new(1.0f32.to_bits()),
            desk_muted: AtomicBool::new(false),
            rebuild_in: AtomicBool::new(false),
            rebuild_out: AtomicBool::new(false),
            wake: (Mutex::new(false), Condvar::new()),
        }
    }

    pub fn mic_level(&self) -> f32 {
        get_f32(&self.mic_level)
    }

    pub fn wake_ctl(&self) {
        let (lock, cv) = &self.wake;
        if let Ok(mut flag) = lock.lock() {
            *flag = true;
            cv.notify_all();
        }
    }

    fn wait_ctl(&self, timeout: Duration) {
        let (lock, cv) = &self.wake;
        if let Ok(guard) = lock.lock() {
            if *guard {
                let mut g = guard;
                *g = false;
                return;
            }
            if let Ok((mut g, _)) = cv.wait_timeout(guard, timeout) {
                *g = false;
            }
        }
    }
}

pub struct Engine {
    pub ctl: Arc<Ctl>,
    peers: Peers,
    snd: Arc<Snd>,
    to_net: StdSender<AudioPkt>,
    errs: StdSender<String>,
    ring_in: Arc<Spsc>,
    ring_out: Arc<Spsc>,
    side_ring: Arc<Spsc>, // Beta 0.11 · Sidetone: copia local del micro a la mezcla
    test_ring: Arc<Spsc>,
    aec_ref_ring: Arc<Spsc>,
    input: Mutex<Option<String>>, // None = predeterminado (preferencia del usuario)
    output: Mutex<Option<String>>,
    fallback_in: AtomicBool, // true si el micro preferido se desconectó (usa predeterminado temporalmente)
    fallback_out: AtomicBool,
    in_stream: Mutex<Option<SendStream>>,
    out_stream: Mutex<Option<SendStream>>,
    sender_thread: Mutex<Option<std::thread::Thread>>,
}

impl Engine {
    pub fn new(
        peers: Peers,
        snd: Arc<Snd>,
        to_net: StdSender<AudioPkt>,
        errs: StdSender<String>,
    ) -> Arc<Self> {
        Arc::new(Self {
            ctl: Arc::new(Ctl::new(0, 0.0, 0.6)),
            peers,
            snd,
            to_net,
            errs,
            ring_in: Arc::new(Spsc::new(RING_IN_CAP)),
            ring_out: Arc::new(Spsc::new(RING_OUT_CAP)),
            side_ring: Arc::new(Spsc::new(RING_OUT_CAP)),
            test_ring: Arc::new(Spsc::new(TEST_CAP)),
            aec_ref_ring: Arc::new(Spsc::new(AEC_REF_CAP)),
            input: Mutex::new(None),
            output: Mutex::new(None),
            fallback_in: AtomicBool::new(false),
            fallback_out: AtomicBool::new(false),
            in_stream: Mutex::new(None),
            out_stream: Mutex::new(None),
            sender_thread: Mutex::new(None),
        })
    }

    /// Arranca los hilos de audio con stacks ajustados. Los streams se abren según demanda.
    pub fn start(self: &Arc<Self>) {
        let e = self.clone();
        let h_sender = std::thread::Builder::new()
            .name("audio-envio".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                sender(
                    e.ctl.clone(),
                    e.ring_in.clone(),
                    e.test_ring.clone(),
                    e.aec_ref_ring.clone(),
                    e.side_ring.clone(),
                    e.to_net.clone(),
                )
            })
            .unwrap();
        *self.sender_thread.lock().unwrap() = Some(h_sender.thread().clone());
        let e = self.clone();
        std::thread::Builder::new()
            .name("audio-mezcla".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                mixer(
                    e.ctl.clone(),
                    e.peers.clone(),
                    e.snd.clone(),
                    e.test_ring.clone(),
                    e.aec_ref_ring.clone(),
                    e.side_ring.clone(),
                    e.ring_out.clone(),
                )
            })
            .unwrap();
        let e = self.clone();
        std::thread::Builder::new()
            .name("audio-ctl".into())
            .stack_size(256 * 1024)
            .spawn(move || control(e))
            .unwrap();
    }

    pub fn list_inputs() -> Vec<String> {
        cpal::default_host()
            .input_devices()
            .map(|d| d.filter_map(|dev| dev.name().ok()).collect())
            .unwrap_or_default()
    }

    pub fn list_outputs() -> Vec<String> {
        cpal::default_host()
            .output_devices()
            .map(|d| d.filter_map(|dev| dev.name().ok()).collect())
            .unwrap_or_default()
    }

    /// Cambia micro o salida (`None` = predeterminado) y reconstruye solo lo que cambió.
    pub fn set_devices(self: &Arc<Self>, input: Option<String>, output: Option<String>) {
        let in_changed = {
            let mut g = self.input.lock().unwrap();
            let ch = *g != input;
            *g = input;
            ch
        };
        let out_changed = {
            let mut g = self.output.lock().unwrap();
            let ch = *g != output;
            *g = output;
            ch
        };
        if in_changed {
            self.fallback_in.store(false, Ordering::Relaxed);
            self.ctl.rebuild_in.store(true, Ordering::Relaxed);
        }
        if out_changed {
            self.fallback_out.store(false, Ordering::Relaxed);
            self.ctl.rebuild_out.store(true, Ordering::Relaxed);
        }
        self.ctl.wake_ctl();
    }

    pub fn mute_cue(&self, muted: bool) {
        self.snd.mute_cue(muted);
    }

    /// Tono de ensordecer para la bandeja (Beta 6 QoL).
    pub fn deafen_cue(&self, deafened: bool) {
        self.snd.deafen_cue(deafened);
    }

    pub fn current_input(&self) -> Option<String> {
        self.input.lock().unwrap().clone()
    }

    pub fn current_output(&self) -> Option<String> {
        self.output.lock().unwrap().clone()
    }

    /// Devuelve el nombre real del dispositivo predeterminado actual en Windows.
    pub fn default_input_name() -> Option<String> {
        cpal::default_host()
            .default_input_device()
            .and_then(|d| d.name().ok())
    }

    pub fn default_output_name() -> Option<String> {
        cpal::default_host()
            .default_output_device()
            .and_then(|d| d.name().ok())
    }
}

#[cfg(windows)]
fn set_prevent_sleep(on: bool) {
    extern "system" {
        fn SetThreadExecutionState(es_flags: u32) -> u32;
    }
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe { SetThreadExecutionState(flags) };
}

#[cfg(not(windows))]
fn set_prevent_sleep(_on: bool) {}

/// Hilo de control: abre/cierra micro y salida según demanda, activa temporizador
/// de 1 ms solo durante audio activo, gestiona suspensión y tono de prueba.
fn control(e: Arc<Engine>) {
    let mut last_check = std::time::Instant::now();
    let mut in_retry_at = std::time::Instant::now();
    let mut out_retry_at = std::time::Instant::now();
    let mut in_err_shown = false;
    let mut out_err_shown = false;
    let mut opened_in_name: Option<String> = None;
    let mut opened_out_name: Option<String> = None;
    let mut timer_guard: Option<TimerResGuard> = None;
    let mut sleep_held = false;
    let mut seen_tone_seq = e.ctl.tone_seq.load(Ordering::Relaxed);
    let mut tone_until: Option<std::time::Instant> = None;
    loop {
        let now = std::time::Instant::now();
        let seq_now = e.ctl.tone_seq.load(Ordering::Relaxed);
        if seq_now != seen_tone_seq {
            seen_tone_seq = seq_now;
            e.snd.test_tone();
            tone_until = Some(now + Duration::from_millis(850));
            e.ctl.ringing.store(true, Ordering::Relaxed);
        }
        let tone_active = match tone_until {
            Some(until) if now < until => true,
            Some(_) => {
                tone_until = None;
                // Solo apagar ringing si no hay llamada entrante real.
                if !e.ctl.in_call.load(Ordering::Relaxed) {
                    e.ctl.ringing.store(false, Ordering::Relaxed);
                }
                false
            }
            None => false,
        };
        let in_call = e.ctl.in_call.load(Ordering::Relaxed);
        let test = e.ctl.test.load(Ordering::Relaxed);
        let ringing = e.ctl.ringing.load(Ordering::Relaxed);

        let want_in = in_call || test;
        let want_out = in_call || test || ringing || tone_active;

        // Temporizador de 1 ms en Windows SOLO con audio activo (0 impacto en reposo).
        if (want_in || want_out) && timer_guard.is_none() {
            timer_guard = Some(TimerResGuard::acquire());
        } else if !want_in && !want_out && timer_guard.is_some() {
            timer_guard = None;
        }
        // Evitar suspensión de Windows durante llamada (configurable).
        let want_awake = in_call && e.ctl.prevent_sleep.load(Ordering::Relaxed);
        if want_awake != sleep_held {
            sleep_held = want_awake;
            set_prevent_sleep(want_awake);
        }

        let has_in = e.in_stream.lock().unwrap().is_some();
        let has_out = e.out_stream.lock().unwrap().is_some();

        if !want_in {
            in_err_shown = false;
            in_retry_at = now;
            if has_in {
                *e.in_stream.lock().unwrap() = None;
                set_f32(&e.ctl.mic_level, 0.0);
                e.ctl.rebuild_in.store(false, Ordering::Relaxed);
                log::info("audio: micro cerrado (reposo)");
            }
        }
        if !want_out {
            out_err_shown = false;
            out_retry_at = now;
            if has_out {
                *e.out_stream.lock().unwrap() = None;
                e.ctl.rebuild_out.store(false, Ordering::Relaxed);
                log::info("audio: salida cerrada (reposo)");
            }
        }

        let force_in = e.ctl.rebuild_in.swap(false, Ordering::Relaxed);
        let need_in = want_in && (force_in || (!has_in && now >= in_retry_at));
        if need_in {
            if force_in {
                in_err_shown = false;
            }
            *e.in_stream.lock().unwrap() = None;
            match build_input(&e) {
                Ok((s, dev_name)) => {
                    *e.in_stream.lock().unwrap() = Some(s);
                    opened_in_name = Some(dev_name);
                    in_err_shown = false;
                }
                Err(err) => {
                    in_retry_at = now + Duration::from_secs(5);
                    let msg = format!("micro: {err:#}");
                    let aviso = audio_notice("Micrófono", &format!("{err:#}"));
                    if !in_err_shown {
                        in_err_shown = true;
                        log::error(&msg);
                        let _ = e.errs.send(aviso);
                    }
                }
            }
        }

        let force_out = e.ctl.rebuild_out.swap(false, Ordering::Relaxed);
        let need_out = want_out && (force_out || (!has_out && now >= out_retry_at));
        if need_out {
            if force_out {
                out_err_shown = false;
            }
            *e.out_stream.lock().unwrap() = None;
            match build_output(&e) {
                Ok((s, dev_name)) => {
                    *e.out_stream.lock().unwrap() = Some(s);
                    opened_out_name = Some(dev_name);
                    out_err_shown = false;
                }
                Err(err) => {
                    out_retry_at = now + Duration::from_secs(5);
                    let msg = format!("salida: {err:#}");
                    let aviso = audio_notice("Salida de audio", &format!("{err:#}"));
                    if !out_err_shown {
                        out_err_shown = true;
                        log::error(&msg);
                        let _ = e.errs.send(aviso);
                    }
                }
            }
        }

        // Revisar desconexiones, reconexión de auriculares y cambios de
        // dispositivo predeterminado cada 1,5 s solo con audio activo.
        if (want_in || want_out) && last_check.elapsed() >= Duration::from_millis(1500) {
            last_check = std::time::Instant::now();
            match e.current_input() {
                Some(want) => {
                    let present = Engine::list_inputs().iter().any(|n| n == &want);
                    let in_fb = e.fallback_in.load(Ordering::Relaxed);
                    if !present && !in_fb {
                        // NO borramos `e.input`: recordamos los auriculares
                        // preferidos para volver a ellos automáticamente al
                        // reconectarlos (fix 3.10).
                        e.fallback_in.store(true, Ordering::Relaxed);
                        let msg = format!(
                            "micrófono '{want}' desconectado: usando predeterminado hasta que vuelva"
                        );
                        log::warn(&msg);
                        crate::diag::event(&msg);
                        let _ = e.errs.send(msg);
                        if want_in {
                            e.ctl.rebuild_in.store(true, Ordering::Relaxed);
                        }
                    } else if present && in_fb {
                        e.fallback_in.store(false, Ordering::Relaxed);
                        let msg = format!("micrófono '{want}' reconectado");
                        log::info(&msg);
                        crate::diag::event(&msg);
                        let _ = e.errs.send(msg);
                        if want_in {
                            e.ctl.rebuild_in.store(true, Ordering::Relaxed);
                        }
                    } else if !present && in_fb && want_in {
                        let def_now = cpal::default_host()
                            .default_input_device()
                            .and_then(|d| d.name().ok());
                        if def_now.is_some() && def_now != opened_in_name {
                            e.ctl.rebuild_in.store(true, Ordering::Relaxed);
                        }
                    }
                }
                None if want_in => {
                    let def_now = cpal::default_host()
                        .default_input_device()
                        .and_then(|d| d.name().ok());
                    if def_now.is_some() && def_now != opened_in_name {
                        let msg = format!(
                            "audio: micro predeterminado cambió a '{}'",
                            def_now.as_deref().unwrap_or("?")
                        );
                        log::info(&msg);
                        crate::diag::event(&msg);
                        e.ctl.rebuild_in.store(true, Ordering::Relaxed);
                    }
                }
                None => {}
            }
            match e.current_output() {
                Some(want) => {
                    let present = Engine::list_outputs().iter().any(|n| n == &want);
                    let out_fb = e.fallback_out.load(Ordering::Relaxed);
                    if !present && !out_fb {
                        e.fallback_out.store(true, Ordering::Relaxed);
                        let msg = format!(
                            "salida '{want}' desconectada: usando predeterminada hasta que vuelva"
                        );
                        log::warn(&msg);
                        crate::diag::event(&msg);
                        let _ = e.errs.send(msg);
                        if want_out {
                            e.ctl.rebuild_out.store(true, Ordering::Relaxed);
                        }
                    } else if present && out_fb {
                        e.fallback_out.store(false, Ordering::Relaxed);
                        let msg = format!("salida '{want}' reconectada");
                        log::info(&msg);
                        crate::diag::event(&msg);
                        let _ = e.errs.send(msg);
                        if want_out {
                            e.ctl.rebuild_out.store(true, Ordering::Relaxed);
                        }
                    } else if !present && out_fb && want_out {
                        let def_now = cpal::default_host()
                            .default_output_device()
                            .and_then(|d| d.name().ok());
                        if def_now.is_some() && def_now != opened_out_name {
                            e.ctl.rebuild_out.store(true, Ordering::Relaxed);
                        }
                    }
                }
                None if want_out => {
                    let def_now = cpal::default_host()
                        .default_output_device()
                        .and_then(|d| d.name().ok());
                    if def_now.is_some() && def_now != opened_out_name {
                        let msg = format!(
                            "audio: salida predeterminada cambió a '{}'",
                            def_now.as_deref().unwrap_or("?")
                        );
                        log::info(&msg);
                        crate::diag::event(&msg);
                        e.ctl.rebuild_out.store(true, Ordering::Relaxed);
                    }
                }
                None => {}
            }
        }

        let wait = if want_in || want_out {
            Duration::from_millis(200)
        } else {
            Duration::from_secs(10) // en reposo real, prácticamente dormido
        };
        e.ctl.wait_ctl(wait);
    }
}

fn build_input(e: &Arc<Engine>) -> Result<(SendStream, String)> {
    let host = cpal::default_host();
    let want_in = if e.fallback_in.load(Ordering::Relaxed) {
        None
    } else {
        e.current_input()
    };
    let mic = match &want_in {
        Some(name) => host
            .input_devices()
            .ok()
            .and_then(|mut ds| ds.find(|d| d.name().ok().as_deref() == Some(name.as_str()))),
        None => host.default_input_device(),
    };
    let mic = mic.or_else(|| {
        if want_in.is_some() {
            e.fallback_in.store(true, Ordering::Relaxed);
            host.default_input_device()
        } else {
            None
        }
    });
    let mic = mic.context("no hay micrófono")?;
    let dev_name = mic.name().unwrap_or_else(|_| "desconocido".into());
    let in_cfg = mic.default_input_config()?;
    let rate = in_cfg.sample_rate().0;
    let fmt = in_cfg.sample_format();
    let channels = in_cfg.channels() as usize;
    let default_config = in_cfg.config();
    // Intentar baja latencia fija (~5-10 ms) en Windows WASAPI; fallback limpio al default.
    let low_config = {
        let mut c = default_config.clone();
        if let Ok(mut ranges) = mic.supported_input_configs() {
            if let Some(r) = ranges.find(|r| {
                r.sample_format() == fmt
                    && r.channels() == in_cfg.channels()
                    && r.min_sample_rate().0 <= RATE as u32
                    && r.max_sample_rate().0 >= RATE as u32
            }) {
                let target_buf = match r.buffer_size() {
                    cpal::SupportedBufferSize::Range { min, max } => {
                        (*min).clamp(240, 480).min(*max)
                    }
                    cpal::SupportedBufferSize::Unknown => 480,
                };
                c.sample_rate = cpal::SampleRate(RATE as u32);
                c.buffer_size = cpal::BufferSize::Fixed(target_buf);
            }
        }
        c
    };
    let effective_rate = low_config.sample_rate.0;
    let msg = format!(
        "audio: abriendo micro '{dev_name}' ({effective_rate} Hz, {channels} ch, {fmt:?}, buf={:?})",
        low_config.buffer_size
    );
    log::info(&msg);
    crate::diag::event(&msg);

    let sender_t = e.sender_thread.lock().unwrap().clone();
    let try_open = |cfg: &cpal::StreamConfig| -> Result<cpal::Stream> {
        let st = sender_t.clone();
        match fmt {
            SampleFormat::F32 => {
                make_in_stream::<f32>(&mic, cfg, channels, e.ring_in.clone(), e.ctl.clone(), st)
            }
            SampleFormat::I16 => {
                make_in_stream::<i16>(&mic, cfg, channels, e.ring_in.clone(), e.ctl.clone(), st)
            }
            SampleFormat::U16 => {
                make_in_stream::<u16>(&mic, cfg, channels, e.ring_in.clone(), e.ctl.clone(), st)
            }
            SampleFormat::I32 => {
                make_in_stream::<i32>(&mic, cfg, channels, e.ring_in.clone(), e.ctl.clone(), st)
            }
            SampleFormat::F64 => {
                make_in_stream::<f64>(&mic, cfg, channels, e.ring_in.clone(), e.ctl.clone(), st)
            }
            other => bail!("formato de micrófono no soportado ({other:?})"),
        }
    };
    let (stream, used_rate) = match try_open(&low_config) {
        Ok(s) => (s, effective_rate),
        Err(err) => {
            log::warn(&format!(
                "audio: micro baja latencia falló ({err:#}), usando default"
            ));
            (try_open(&default_config)?, rate)
        }
    };
    stream.play()?;
    e.ctl.in_rate.store(used_rate, Ordering::Relaxed);
    Ok((SendStream(stream), dev_name))
}

fn make_in_stream<T>(
    mic: &cpal::Device,
    config: &cpal::StreamConfig,
    ic: usize,
    ring: Arc<Spsc>,
    ctl: Arc<Ctl>,
    wake_thread: Option<std::thread::Thread>,
) -> Result<cpal::Stream>
where
    T: SizedSample + Sample,
    f32: FromSample<T>,
{
    let boosted = AtomicBool::new(false);
    let ctl_err = ctl.clone();
    let stream = mic.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            if !boosted.load(Ordering::Relaxed) {
                boosted.store(true, Ordering::Relaxed);
                boost_thread();
            }
            let inv = 1.0 / ic.max(1) as f32;
            for frame in data.chunks(ic.max(1)) {
                let mut sum = 0.0f32;
                for &sample in frame {
                    sum += f32::from_sample(sample);
                }
                if !ring.push(sum * inv) {
                    ctl.ring_in_drops.fetch_add(1, Ordering::Relaxed);
                }
            }
            if ring.len() >= CHUNK {
                if let Some(t) = &wake_thread {
                    t.unpark();
                }
            }
        },
        move |err| {
            log::error(&format!("micro callback: {err}"));
            ctl_err.rebuild_in.store(true, Ordering::Relaxed);
            ctl_err.wake_ctl();
        },
        None,
    )?;
    Ok(stream)
}

fn audio_notice(what: &str, detail: &str) -> String {
    if detail.contains("no longer available") {
        format!("{what}: desconectado. Elige otro en Ajustes.")
    } else {
        format!("{what}: no se pudo abrir. Revisa Windows y Ajustes.")
    }
}

fn build_output(e: &Arc<Engine>) -> Result<(SendStream, String)> {
    let host = cpal::default_host();
    let want_out = if e.fallback_out.load(Ordering::Relaxed) {
        None
    } else {
        e.current_output()
    };
    let speaker = match &want_out {
        Some(name) => host
            .output_devices()
            .ok()
            .and_then(|mut ds| ds.find(|d| d.name().ok().as_deref() == Some(name.as_str()))),
        None => host.default_output_device(),
    };
    let speaker = speaker.or_else(|| {
        if want_out.is_some() {
            e.fallback_out.store(true, Ordering::Relaxed);
            host.default_output_device()
        } else {
            None
        }
    });
    let speaker = speaker.context("no hay salida de audio")?;
    let dev_name = speaker.name().unwrap_or_else(|_| "desconocido".into());
    let out_cfg = speaker.default_output_config()?;
    let rate = out_cfg.sample_rate().0;
    let fmt = out_cfg.sample_format();
    let channels = out_cfg.channels() as usize;
    let default_config = out_cfg.config();
    let low_config = {
        let mut c = default_config.clone();
        if let Ok(mut ranges) = speaker.supported_output_configs() {
            if let Some(r) = ranges.find(|r| {
                r.sample_format() == fmt
                    && r.channels() == out_cfg.channels()
                    && r.min_sample_rate().0 <= RATE as u32
                    && r.max_sample_rate().0 >= RATE as u32
            }) {
                let target_buf = match r.buffer_size() {
                    cpal::SupportedBufferSize::Range { min, max } => {
                        (*min).clamp(240, 480).min(*max)
                    }
                    cpal::SupportedBufferSize::Unknown => 480,
                };
                c.sample_rate = cpal::SampleRate(RATE as u32);
                c.buffer_size = cpal::BufferSize::Fixed(target_buf);
            }
        }
        c
    };
    let effective_rate = low_config.sample_rate.0;
    let msg = format!(
        "audio: abriendo salida '{dev_name}' ({effective_rate} Hz, {channels} ch, {fmt:?}, buf={:?})",
        low_config.buffer_size
    );
    log::info(&msg);
    crate::diag::event(&msg);

    let try_open = |cfg: &cpal::StreamConfig, r: u32| -> Result<cpal::Stream> {
        match fmt {
            SampleFormat::F32 => make_out_stream::<f32>(
                &speaker,
                cfg,
                r,
                channels,
                e.ring_out.clone(),
                e.ctl.clone(),
            ),
            SampleFormat::I16 => make_out_stream::<i16>(
                &speaker,
                cfg,
                r,
                channels,
                e.ring_out.clone(),
                e.ctl.clone(),
            ),
            SampleFormat::U16 => make_out_stream::<u16>(
                &speaker,
                cfg,
                r,
                channels,
                e.ring_out.clone(),
                e.ctl.clone(),
            ),
            SampleFormat::I32 => make_out_stream::<i32>(
                &speaker,
                cfg,
                r,
                channels,
                e.ring_out.clone(),
                e.ctl.clone(),
            ),
            SampleFormat::F64 => make_out_stream::<f64>(
                &speaker,
                cfg,
                r,
                channels,
                e.ring_out.clone(),
                e.ctl.clone(),
            ),
            other => bail!("formato de salida no soportado ({other:?})"),
        }
    };
    let (stream, used_rate) = match try_open(&low_config, effective_rate) {
        Ok(s) => (s, effective_rate),
        Err(err) => {
            log::warn(&format!(
                "audio: salida baja latencia falló ({err:#}), usando default"
            ));
            (try_open(&default_config, rate)?, rate)
        }
    };
    stream.play()?;
    e.ctl.out_rate.store(used_rate, Ordering::Relaxed);
    Ok((SendStream(stream), dev_name))
}

fn make_out_stream<T>(
    speaker: &cpal::Device,
    config: &cpal::StreamConfig,
    rate: u32,
    oc: usize,
    ring_o: Arc<Spsc>,
    ctl: Arc<Ctl>,
) -> Result<cpal::Stream>
where
    T: SizedSample + Sample + FromSample<f32>,
{
    let boosted = AtomicBool::new(false);
    let native_48k = rate == RATE as u32;
    let mut up = Resampler::new(RATE / rate.max(1) as f64);
    let ctl_err = ctl.clone();
    let stream = speaker.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            if !boosted.load(Ordering::Relaxed) {
                boosted.store(true, Ordering::Relaxed);
                boost_thread();
            }
            if native_48k {
                // Camino rápido: 0 remuestreo en dispositivos estándar de 48 kHz.
                for frame in data.chunks_mut(oc.max(1)) {
                    let s = match ring_o.pop() {
                        Some(v) => v,
                        None => {
                            ctl.ring_out_underruns.fetch_add(1, Ordering::Relaxed);
                            0.0
                        }
                    };
                    frame.fill(T::from_sample(s));
                }
            } else {
                for frame in data.chunks_mut(oc.max(1)) {
                    let v = T::from_sample(up.pull(|| match ring_o.pop() {
                        Some(v) => v,
                        None => {
                            ctl.ring_out_underruns.fetch_add(1, Ordering::Relaxed);
                            0.0
                        }
                    }));
                    frame.fill(v);
                }
            }
        },
        move |err| {
            log::error(&format!("salida callback: {err}"));
            ctl_err.rebuild_out.store(true, Ordering::Relaxed);
            ctl_err.wake_ctl();
        },
        None,
    )?;
    Ok(stream)
}

fn dsp_config(use_aec: bool, ns_level: u8) -> Config {
    let noise_suppression = match ns_level {
        1 => Some(NoiseSuppression {
            level: NoiseSuppressionLevel::Low,
            analyze_linear_aec_output_when_available: use_aec,
        }),
        2 => Some(NoiseSuppression {
            level: NoiseSuppressionLevel::Moderate,
            analyze_linear_aec_output_when_available: use_aec,
        }),
        3 => Some(NoiseSuppression {
            level: NoiseSuppressionLevel::High,
            analyze_linear_aec_output_when_available: use_aec,
        }),
        _ => None,
    };
    Config {
        high_pass_filter: if use_aec || noise_suppression.is_some() {
            Some(HighPassFilter::default())
        } else {
            None
        },
        echo_canceller: if use_aec {
            Some(EchoCanceller::default())
        } else {
            None
        },
        noise_suppression,
        ..Default::default()
    }
}

fn new_dsp(use_aec: bool, ns_level: u8) -> AudioProcessing {
    let sc = StreamConfig::new(RATE as u32, 1);
    AudioProcessing::builder()
        .config(dsp_config(use_aec, ns_level))
        .capture_config(sc)
        .render_config(sc)
        .build()
}

/// Hilo emisor: captura a 48 kHz, AEC3 opcional (solo si está activo), puerta
/// (abierto / por voz / PTT con cola configurable) y codificación Opus 10 ms.
/// Beta 0.11: si el sidetone está activo, copia la trama PROCESADA (post-DSP y
/// post-ganancia) al anillo local — lo que oyes es exactamente lo que se envía.
fn sender(
    ctl: Arc<Ctl>,
    ring_in: Arc<Spsc>,
    test_ring: Arc<Spsc>,
    aec_ref_ring: Arc<Spsc>,
    side_ring: Arc<Spsc>,
    to_net: StdSender<AudioPkt>,
) {
    boost_thread();
    let mut encoder: Option<OpusEncoder> = None;
    let mut test_decoder: Option<crate::jitter::Jitter> = None;
    let mut apm: Option<(AudioProcessing, bool, u8)> = None; // (instancia, aec, ns_level)
    let mut res = Resampler::new(1.0);
    let mut chunk = [0f32; CHUNK];
    let mut dsp_out = [0f32; CHUNK];
    let mut ref_buf = [0f32; CHUNK];
    let mut ref_tmp = [0f32; CHUNK];
    let mut ref_have = 0usize;
    let mut have = 0usize;
    let mut seq = 0u32;
    let mut hold: i64 = 0;
    let mut ptt_hold: i64 = 0;
    let mut was_sending = false;
    let mut was_active = false;
    let mut pkt_buf = [0u8; AUDIO_PACKET_MAX];

    loop {
        let in_call = ctl.in_call.load(Ordering::Relaxed);
        let test = ctl.test.load(Ordering::Relaxed);
        let active = in_call || test;
        if !active {
            if was_active {
                if was_sending {
                    let _ = to_net.send(AudioPkt::End(encode_audio_end(seq.wrapping_sub(1))));
                    was_sending = false;
                }
                ring_in.clear();
                aec_ref_ring.clear();
                side_ring.clear();
                have = 0;
                ref_have = 0;
                hold = 0;
                ptt_hold = 0;
                res.reset();
                // Liberar AEC3 y codificador al salir de llamada para devolver RAM al sistema.
                apm = None;
                encoder = None;
                test_decoder = None;
                set_f32(&ctl.mic_level, 0.0);
                was_active = false;
            }
            std::thread::sleep(Duration::from_millis(120));
            continue;
        }
        was_active = true;

        let rate = ctl.in_rate.load(Ordering::Relaxed);
        let native_48k = rate == RATE as u32;
        if native_48k {
            while have < CHUNK {
                match ring_in.pop() {
                    Some(s) => {
                        chunk[have] = s;
                        have += 1;
                    }
                    None => break,
                }
            }
        } else {
            res.step = if rate > 0 { rate as f64 / RATE } else { 1.0 };
            while have < CHUNK {
                match ring_in.pop() {
                    Some(s) => res.push(s, |o| {
                        if have < CHUNK {
                            chunk[have] = o;
                            have += 1;
                        }
                    }),
                    None => break,
                }
            }
        }
        if have < CHUNK {
            std::thread::park_timeout(Duration::from_millis(2));
            continue;
        }
        have = 0;

        // DSP unificado y perezoso (`sonora`): AEC3 (altavoces) + supresión de ruido + filtro paso alto.
        // Si ambos están apagados, se libera por completo -> 0 RAM y 0 CPU extra.
        let use_aec = in_call && ctl.aec.load(Ordering::Relaxed);
        let ns_level = ctl.ns_level.load(Ordering::Relaxed).min(3);
        let need_dsp = use_aec || ns_level > 0;
        if need_dsp {
            let needs_rebuild = match &apm {
                Some((_, a, n)) => *a != use_aec || *n != ns_level,
                None => true,
            };
            if needs_rebuild {
                log::info(&format!(
                    "audio: DSP (sonora) configurado aec={use_aec} ns={ns_level}"
                ));
                apm = Some((new_dsp(use_aec, ns_level), use_aec, ns_level));
                ref_have = 0;
                while aec_ref_ring.pop().is_some() {}
            }
            let (processor, _, _) = apm.as_mut().unwrap();
            if use_aec {
                loop {
                    while ref_have < CHUNK {
                        match aec_ref_ring.pop() {
                            Some(s) => {
                                ref_buf[ref_have] = s;
                                ref_have += 1;
                            }
                            None => break,
                        }
                    }
                    if ref_have < CHUNK {
                        break;
                    }
                    ref_have = 0;
                    let _ = processor.process_render_f32(&[&ref_buf], &mut [&mut ref_tmp]);
                }
            } else {
                while aec_ref_ring.pop().is_some() {}
            }
            let t_dsp = std::time::Instant::now();
            if processor
                .process_capture_f32(&[&chunk], &mut [&mut dsp_out])
                .is_ok()
            {
                if ns_level > 0 && !use_aec {
                    // Mezcla wet/dry (0..1) solo para supresión de ruido (no se mezclan ecos).
                    let wet = get_f32(&ctl.ns_mix).clamp(0.0, 1.0);
                    let dry = 1.0 - wet;
                    for (c, &d) in chunk.iter_mut().zip(dsp_out.iter()) {
                        *c = *c * dry + d * wet;
                    }
                } else {
                    chunk.copy_from_slice(&dsp_out);
                }
            }
            ctl.aec_us
                .store(t_dsp.elapsed().as_micros() as u32, Ordering::Relaxed);
        } else if apm.is_some() {
            apm = None;
            ref_have = 0;
            ctl.aec_us.store(0, Ordering::Relaxed);
            while aec_ref_ring.pop().is_some() {}
            log::info("audio: DSP (sonora) desactivado y liberado");
        } else {
            while aec_ref_ring.pop().is_some() {}
        }

        // Ganancia de micrófono (0–200 %) con limitador suave para no clipear en digital.
        let gain = get_f32(&ctl.mic_gain).clamp(0.0, 2.0);
        if (gain - 1.0).abs() > 0.005 {
            for s in chunk.iter_mut() {
                *s = soft_clip(*s * gain);
            }
        }

        // Nivel del micro (sin puertas) para el medidor y el umbral de voz.
        let mut acc = 0.0f32;
        let mut peak = 0.0f32;
        for &s in &chunk {
            acc += s * s;
            let a = s.abs();
            if a > peak {
                peak = a;
            }
        }
        let rms = (acc / CHUNK as f32).sqrt();
        set_f32(&ctl.mic_level, rms);
        set_f32(&ctl.mic_peak, peak);

        // Beta 0.11 · Sidetone: copia LOCAL de la trama procesada hacia la
        // salida (§2). No pasa por la red, no altera lo que oyen los demás y
        // apagado su coste es una lectura atómica por trama (≈ 0). Silenciado
        // con el micro (coherencia: no se oye lo que no se transmite) y con
        // la llamada en espera. La mezcla se hace en el hilo `mixer`.
        let side_on = side_active(
            ctl.side.load(Ordering::Relaxed),
            in_call,
            test,
            ctl.side_call_only.load(Ordering::Relaxed),
            ctl.mic_muted.load(Ordering::Relaxed),
            ctl.hold.load(Ordering::Relaxed),
        );
        if side_on {
            side_ring.push_slice(&chunk);
        } else {
            while side_ring.pop().is_some() {}
        }

        // Prueba de micro por la cadena REAL (Opus 48 kHz + pérdida simulada + Jitter FEC/PLC)
        if test && !in_call {
            let loss_pct = ctl.test_loss_pct.load(Ordering::Relaxed);
            if loss_pct == 0 {
                test_ring.push_slice(&chunk);
            } else {
                let enc = encoder.get_or_insert_with(|| {
                    let mut e = OpusEncoder::new(RATE as i32, 1, Application::Voip)
                        .expect("opus encoder 48kHz mono");
                    e.bitrate_bps = 64_000;
                    e.complexity = 5;
                    e.use_inband_fec = true;
                    e.packet_loss_perc = loss_pct.max(5) as i32;
                    e.use_dtx = true;
                    e
                });
                enc.packet_loss_perc = loss_pct.max(5) as i32;
                let mut opus_out = [0u8; AUDIO_PACKET_MAX];
                if let Ok(n) = enc.encode(&chunk, CHUNK, &mut opus_out) {
                    let mut seed = seq.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    let drop_this = (seed % 100) < loss_pct as u32;
                    let cur_seq = seq;
                    seq = seq.wrapping_add(1);
                    let dec = test_decoder.get_or_insert_with(crate::jitter::Jitter::new);
                    if !drop_this {
                        dec.push(cur_seq, &opus_out[..n]);
                    }
                    let mut out_f = [0.0f32; CHUNK];
                    for s in out_f.iter_mut() {
                        *s = dec.pop();
                    }
                    test_ring.push_slice(&out_f);
                }
            }
        } else if test {
            test_ring.push_slice(&chunk);
        }

        if !in_call {
            if was_sending {
                let _ = to_net.send(AudioPkt::End(encode_audio_end(seq.wrapping_sub(1))));
                was_sending = false;
            }
            continue;
        }

        // Modo de micro: abierto / por voz / pulsar para hablar (con cola ajustable).
        let thr = get_f32(&ctl.threshold);
        if rms > thr {
            hold = 9_600; // 200 ms de cola por voz @ 48 kHz
        }
        if ctl.ptt.load(Ordering::Relaxed) {
            let tail_ms = ctl.ptt_tail_ms.load(Ordering::Relaxed).min(400) as i64;
            ptt_hold = (tail_ms * 48).max(CHUNK as i64);
        }
        let mode = ctl.mode.load(Ordering::Relaxed);
        let gate = match mode {
            1 => hold > 0,
            2 => ptt_hold > 0,
            _ => true,
        };
        if hold > 0 {
            hold -= CHUNK as i64;
        }
        if ptt_hold > 0 {
            ptt_hold -= CHUNK as i64;
        }

        let sending =
            gate && !ctl.mic_muted.load(Ordering::Relaxed) && !ctl.hold.load(Ordering::Relaxed);
        if sending {
            let enc = encoder.get_or_insert_with(|| {
                let mut e = OpusEncoder::new(RATE as i32, 1, Application::Voip)
                    .expect("opus encoder 48kHz mono");
                e.bitrate_bps = 64_000;
                e.complexity = 5; // excelente calidad de voz con muy bajo CPU
                e.use_inband_fec = true;
                e.packet_loss_perc = 5;
                e.use_dtx = true;
                e
            });
            let mut opus_out = [0u8; AUDIO_PACKET_MAX];
            let t_enc = std::time::Instant::now();
            if let Ok(n) = enc.encode(&chunk, CHUNK, &mut opus_out) {
                ctl.opus_enc_us
                    .store(t_enc.elapsed().as_micros() as u32, Ordering::Relaxed);
                let len = encode_opus_into(&mut pkt_buf, seq, &opus_out[..n]);
                seq = seq.wrapping_add(1);
                ctl.tx_frames.fetch_add(1, Ordering::Relaxed);
                if to_net.send(AudioPkt::Frame { buf: pkt_buf, len }).is_err() {
                    return; // la app se cierra
                }
                was_sending = true;
            }
        } else if was_sending {
            let _ = to_net.send(AudioPkt::End(encode_audio_end(seq.wrapping_sub(1))));
            was_sending = false;
        }
    }
}

/// Hilo mezclador: avisos, prueba de micro, voz Opus de cada amigo con su
/// volumen y limitador suave. Si AEC3 está activo, copia la mezcla como referencia.
/// Beta 0.11: mezcla también el sidetone (volumen propio) ANTES de ensordecer/hold
/// (silenciar la salida acalla también la monitorización) y antes de la
/// referencia AEC (el sidetone suena por el altavoz y el AEC debe conocerlo).
fn mixer(
    ctl: Arc<Ctl>,
    peers: Peers,
    snd: Arc<Snd>,
    test_ring: Arc<Spsc>,
    aec_ref_ring: Arc<Spsc>,
    side_ring: Arc<Spsc>,
    ring_out: Arc<Spsc>,
) {
    boost_thread();
    let mut mix = [0f32; CHUNK];
    loop {
        let in_call = ctl.in_call.load(Ordering::Relaxed);
        let test = ctl.test.load(Ordering::Relaxed);
        let ringing = ctl.ringing.load(Ordering::Relaxed);
        if !in_call && !test && !ringing {
            test_ring.clear();
            std::thread::sleep(Duration::from_millis(120));
            continue;
        }

        if ring_out.len() >= OUT_HIGH {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        mix.fill(0.0);

        if test {
            for s in mix.iter_mut() {
                if let Some(v) = test_ring.pop() {
                    *s += v;
                } else {
                    break;
                }
            }
        } else {
            while test_ring.pop().is_some() {}
        }

        snd.mix(get_f32(&ctl.sounds), &mut mix);

        if in_call {
            let master = get_f32(&ctl.master_vol).clamp(0.0, 2.0);
            let auto_level = ctl.auto_level.load(Ordering::Relaxed);
            let dv = if ctl.desk_muted.load(Ordering::Relaxed) {
                0.0
            } else {
                get_f32(&ctl.desk_vol).clamp(0.0, 2.0)
            };
            // Un solo lock de `peers` para voz + audio de escritorio (mitad de contención).
            let mut g = peers.lock().unwrap();
            // Beta 6 QoL: si alguien está en modo SOLO, el resto se agacha al 15 %.
            let solo_any = g.values().any(|p| p.solo);
            for p in g.values_mut() {
                // Primero se vacía el jitter y se mide el RMS crudo (con
                // puerta de voz), luego se aplica volumen + igualación.
                // (Modo Debug: cronómetro de decodificación SOLO si está activo.)
                let mut raw = [0f32; CHUNK];
                let t_dec = crate::diag::enabled().then(std::time::Instant::now);
                let mut acc_raw = 0.0f32;
                for r in raw.iter_mut() {
                    let s = p.jitter.pop();
                    acc_raw += s * s;
                    *r = s;
                }
                if let Some(t) = t_dec {
                    ctl.opus_dec_us
                        .fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
                    ctl.opus_dec_n.fetch_add(1, Ordering::Relaxed);
                }
                let raw_rms = (acc_raw / CHUNK as f32).sqrt();
                let g_eq = p.leveler.feed(raw_rms, auto_level);
                let v = mix_gain(p.volume, p.muted, p.solo, solo_any, master);
                let mut acc = 0.0f32;
                for (m, r) in mix.iter_mut().zip(raw.iter()) {
                    let s = r * v * g_eq;
                    *m += s;
                    acc += s * s;
                }
                p.level = (acc / CHUNK as f32).sqrt();

                // Audio de escritorio: carril independiente (§1.5). Solo itera
                // si realmente hay audio de escritorio en cola (0 coste en llamadas de solo voz).
                if !p.desk.is_idle() {
                    if dv > 0.0 {
                        for m in mix.iter_mut() {
                            *m += p.desk.pop() * dv;
                        }
                    } else {
                        for _ in 0..CHUNK {
                            let _ = p.desk.pop();
                        }
                    }
                }
            }
        }

        // Beta 0.11 · Sidetone: mezcla del anillo local (volumen propio 0..2).
        // Se hace ANTES del ensordecido/hold (quien silencia su salida tampoco
        // debe oírse a sí mismo) y antes de la referencia AEC y del limitador.
        if ctl.side.load(Ordering::Relaxed) {
            let sv = get_f32(&ctl.side_vol).clamp(0.0, 2.0);
            for s in mix.iter_mut() {
                if let Some(v) = side_ring.pop() {
                    *s += v * sv;
                } else {
                    break;
                }
            }
        } else {
            while side_ring.pop().is_some() {}
        }

        if ctl.deafened.load(Ordering::Relaxed) || ctl.hold.load(Ordering::Relaxed) {
            mix.fill(0.0);
        }

        for s in mix.iter_mut() {
            *s = soft_clip(*s);
        }

        if in_call && ctl.aec.load(Ordering::Relaxed) {
            aec_ref_ring.push_slice(&mix);
        }

        ring_out.push_slice(&mix);
    }
}

/// Ganancia efectiva por persona en la mezcla (Beta 6 QoL, función pura para
/// poder testearla): volumen propio × maestro; silenciado = 0; y si hay alguien
/// en modo SOLO, quien no es el elegido se agacha al 15 % (volumen temporal).
#[inline]
fn mix_gain(volume: f32, muted: bool, solo: bool, solo_any: bool, master: f32) -> f32 {
    if muted {
        return 0.0;
    }
    let duck = if solo_any && !solo { 0.15 } else { 1.0 };
    (volume * master * duck).clamp(0.0, 4.0)
}

/// ¿Está activa la monitorización de micro en ESTA trama? (función pura para
/// tests, §2 del spec 0.11).`side_call_only` restringe a llamadas (en prueba de
/// micro la trama ya suena por `test_ring`); silenciado o espera = sin sidetone.
#[inline]
fn side_active(
    side: bool,
    in_call: bool,
    test: bool,
    call_only: bool,
    muted: bool,
    hold: bool,
) -> bool {
    if !side || muted || hold {
        return false;
    }
    in_call || (test && !call_only)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidetone_active_solo_en_llamada_o_prueba_amplia() {
        // apagado nunca suena
        assert!(!side_active(false, true, false, false, false, false));
        // en llamada suena (con o sin la restricción)
        assert!(side_active(true, true, false, true, false, false));
        assert!(side_active(true, true, false, false, false, false));
        // solo durante llamadas: la prueba de micro NO lleva sidetone
        assert!(!side_active(true, false, true, true, false, false));
        // modo amplio: la prueba también
        assert!(side_active(true, false, true, false, false, false));
        // ni micro silenciado ni llamada en espera
        assert!(!side_active(true, true, false, false, true, false));
        assert!(!side_active(true, true, false, false, false, true));
        // fuera de llamada y sin prueba no suena (el micro ni siquiera abre)
        assert!(!side_active(true, false, false, false, false, false));
    }

    #[test]
    fn mix_gain_solo_ducks_the_rest_but_never_the_chosen_one() {
        // sin SOLO: cada uno a su volumen × maestro
        assert_eq!(mix_gain(1.0, false, false, false, 1.0), 1.0);
        assert_eq!(mix_gain(1.5, false, false, false, 1.0), 1.5);
        // silenciado siempre 0
        assert_eq!(mix_gain(2.0, true, false, true, 1.0), 0.0);
        // con un SOLO activo: el elegido se oye normal, el resto al 15 %
        assert_eq!(mix_gain(1.0, false, true, true, 1.0), 1.0);
        assert!((mix_gain(1.0, false, false, true, 1.0) - 0.15).abs() < 1e-6);
        // maestro respeta el agachado
        assert!((mix_gain(1.0, false, false, true, 0.5) - 0.075).abs() < 1e-6);
        // sin nadie en SOLO no se agacha nada
        assert_eq!(mix_gain(1.0, false, false, false, 1.0), 1.0);
    }

    #[test]
    fn sonora_aec3_processes_48k_10ms_frame() {
        let mut apm = new_dsp(true, 0);
        let mut render_in = [0.0f32; CHUNK];
        let mut render_out = [0.0f32; CHUNK];
        let mut cap_in = [0.0f32; CHUNK];
        let mut cap_out = [0.0f32; CHUNK];

        // Dar varias tramas de convergencia al filtro adaptativo AEC3 con eco simulado.
        let mut energy_in = 0.0f32;
        let mut energy_out = 0.0f32;
        for f in 0..80usize {
            for i in 0..CHUNK {
                let t = (f * CHUNK + i) as f32 / RATE as f32;
                let s = (t * 440.0 * std::f32::consts::TAU).sin() * 0.25
                    + (t * 970.0 * std::f32::consts::TAU).sin() * 0.15;
                render_in[i] = s;
                cap_in[i] = s * 0.6;
            }
            apm.process_render_f32(&[&render_in], &mut [&mut render_out])
                .expect("render aec");
            apm.process_capture_f32(&[&cap_in], &mut [&mut cap_out])
                .expect("capture aec");
            assert!(cap_out.iter().all(|v| v.is_finite()));
            if f >= 60 {
                energy_in += cap_in.iter().map(|v| v * v).sum::<f32>();
                energy_out += cap_out.iter().map(|v| v * v).sum::<f32>();
            }
        }
        assert!(
            energy_out < energy_in * 0.5,
            "AEC3 debe atenuar eco puro (in={energy_in:.3}, out={energy_out:.3})"
        );
    }

    #[test]
    fn sonora_ns_attenuates_background_noise() {
        let mut apm = new_dsp(false, 3);
        let mut cap_in = [0.0f32; CHUNK];
        let mut cap_out = [0.0f32; CHUNK];
        let mut seed = 0x1234_5678u32;
        let mut energy_in = 0.0f32;
        let mut energy_out = 0.0f32;

        for f in 0..80usize {
            for s in cap_in.iter_mut() {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                // Ruido estacionario blanco tipo ventilador/estática
                *s = ((seed as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.08;
            }
            apm.process_capture_f32(&[&cap_in], &mut [&mut cap_out])
                .expect("ns capture");
            assert!(cap_out.iter().all(|v| v.is_finite()));
            if f >= 50 {
                energy_in += cap_in.iter().map(|v| v * v).sum::<f32>();
                energy_out += cap_out.iter().map(|v| v * v).sum::<f32>();
            }
        }
        assert!(
            energy_out < energy_in * 0.35,
            "NS debe reducir ruido estacionario (in={energy_in:.3}, out={energy_out:.3})"
        );
    }
}
