//! WALKIERUST · MODO DEBUG (Beta 0.11 · Fase 1 — Debug Mode Foundation).
//!
//! El antiguo registro temporal (WALKIERUST_DEBUG=1) promociona a **sistema de
//! diagnóstico integrado**, activable desde Ajustes → Avanzado → Diagnóstico
//! → Modo Debug (la variable de entorno `WALKIERUST_DEBUG=1` sigue activándolo
//! al arranque, para desarrollo).
//!
//! Contrato de coste (especificación §3.1): **apagado por defecto**. Cuando
//! está desactivado no queda ningún timer, consulta, buffer histórico, hilo
//! extra ni escritura de disco: `event()` es una lectura atómica y nada más.
//!
//! Cuando está activo:
//! - un hilo «diag-muestras» toma muestras cada 500 ms (proceso, audio, red),
//! - buffers circulares acotados (~5 min de historia, unos KB de RAM, se
//!   liberan al desactivar o cerrar la sesión; §3.6: solo lo reciente),
//! - un panel en vivo (ventana propia, `DebugWin` en `ui/app.slint`),
//! - exportación de informe `.txt` saneado (sin conversaciones, claves, IPs
//!   ni secretos de invitación, igual que el resto de registros del proyecto),
//! - Call Quality Summary al terminar cada llamada (§3.8).
//!
//! La lógica no conoce Slint: `panel_snapshot()` devuelve datos planos y la
//! interfaz los pinta.

use crate::audio::Ctl;
use crate::friends::downloads_dir;
use crate::log;
use crate::state::{Peers, Recon};
use iroh::EndpointId;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver as StdReceiver, Sender as StdSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Intervalo de muestreo del Modo Debug.
const SAMPLE_MS: u64 = 500;
/// Historial por serie: 600 muestras = 5 min a 500 ms (§3.6).
const RING_CAP: usize = 600;
/// Eventos recordados en la sesión.
const EVENTS_CAP: usize = 40;
/// Tope del archivo de registro de depuración.
const MAX_DIAG_BYTES: u64 = 4 * 1024 * 1024;
/// Tamaño fijo de las gráficas del panel (px) — coincide con `SparkChart`.
const CHART_W: f32 = 378.0;
const CHART_H: f32 = 38.0;

// ---------------------------------------------------------------------------
// estado global
// ---------------------------------------------------------------------------

static ENABLED: AtomicBool = AtomicBool::new(false);

struct Core {
    peers: Peers,
    recon: Recon,
    ctl: Arc<Ctl>,
    boot: Instant,
    /// Estado del modo debug; `None` = apagado (0 buffers, 0 historia).
    state: Mutex<Option<DiagState>>,
    /// Canal para detener el hilo muestreador de inmediato al desactivar.
    stop: Mutex<Option<StdSender<()>>>,
}

static CORE: OnceLock<Core> = OnceLock::new();

/// Registra los manejadores compartidos del proceso (una sola vez, en `main`).
/// Guarda también el instante de arranque real para el uptime.
pub fn register(peers: Peers, recon: Recon, ctl: Arc<Ctl>) {
    let core = Core {
        peers,
        recon,
        ctl,
        boot: Instant::now(),
        state: Mutex::new(None),
        stop: Mutex::new(None),
    };
    if CORE.set(core).is_ok() && enabled() {
        start_sampler(); // se activó antes de registrar (p. ej. env var)
    }
}

#[inline]
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Activa o desactiva el Modo Debug desde Ajustes (o `WALKIERUST_DEBUG=1`).
pub fn set_enabled(on: bool) {
    if on == enabled() {
        return;
    }
    ENABLED.store(on, Ordering::Relaxed);
    let Some(core) = CORE.get() else { return };
    if on {
        {
            let mut st = lock_state(core);
            *st = Some(DiagState::new());
        }
        init_session();
        event("modo debug activado");
        start_sampler();
    } else {
        // apagado: se libera TODO el estado y se para el hilo YA (sin esperas).
        if let Some(tx) = core.stop.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(());
        }
        {
            let mut st = lock_state(core);
            *st = None;
        }
        write_raw(&format!(
            "[{}][EV] modo debug desactivado (0 hilos, 0 buffers)\n",
            log::stamp_now()
        ));
    }
}

/// Arranque: si el entorno pide debug (desarrollo), se activa al iniciar.
pub fn init_from_env() {
    let wants = std::env::var("WALKIERUST_DEBUG")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    if wants {
        set_enabled(true);
    }
}

fn lock_state(core: &Core) -> std::sync::MutexGuard<'_, Option<DiagState>> {
    core.state.lock().unwrap_or_else(|e| e.into_inner())
}

fn start_sampler() {
    let Some(core) = CORE.get() else { return };
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    *core.stop.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    let peers = core.peers.clone();
    let recon = core.recon.clone();
    let ctl = core.ctl.clone();
    std::thread::Builder::new()
        .name("diag-muestras".into())
        .stack_size(128 * 1024)
        .spawn(move || sampler_loop(peers, recon, ctl, rx))
        .ok();
}

/// Hilo muestreador: vive SOLO mientras el modo está activo. La orden de
/// parada llega por el canal (salida inmediata, sin esperar el intervalo).
fn sampler_loop(peers: Peers, recon: Recon, ctl: Arc<Ctl>, rx: StdReceiver<()>) {
    loop {
        match rx.recv_timeout(Duration::from_millis(SAMPLE_MS)) {
            Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !enabled() {
            return;
        }
        let input = gather_tick(&peers, &recon, &ctl);
        let Some(core) = CORE.get() else { return };
        let mut st = lock_state(core);
        let Some(state) = st.as_mut() else { return };
        apply_tick(state, &input);
        // Registro de archivo mientras hay llamada o prueba de micro (el
        // mismo espíritu del registro temporal de la Beta 0.10, ahora bajo
        // el ajuste real).
        if state.last_in_call || state.last_test {
            if let Some(block) = state.last_file_block.take() {
                drop(st);
                write_raw(&block);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// entrada de un muestreo
// ---------------------------------------------------------------------------

/// Foto de un participante para el muestreador (valores leídos bajo un único
/// lock corto de `peers`).
#[derive(Clone)]
struct PeerSample {
    id: EndpointId,
    name: String,
    ping: f64,
    route: &'static str,
    buffered: usize,
    target_ms: usize,
    cuts: u32,
    plc: u32,
    fec: u32,
    late: u32,
    rx_frames: u32,
    remote_rx_recent: bool,
}

/// Datos de un muestreo (puro: `apply_tick` es probable con tests sin red).
#[derive(Clone)]
struct TickIn {
    in_call: bool,
    test: bool,
    /// Segundos de CPU acumulados del propio proceso (el % se calcula con el delta).
    cpu_secs: f64,
    ws_mb: f32,
    priv_mb: f32,
    threads: u32,
    /// Período medido del bucle de refresco de la UI (0 = sin dato aún).
    ui_ms: f32,
    mic_rms: f32,
    tx_frames: u32,
    rx_audio_bad: u32,
    ring_in_drops: u32,
    ring_out_underruns: u32,
    dec_us: u64,
    dec_n: u32,
    peers: Vec<PeerSample>,
    recon_ids: Vec<EndpointId>,
    recon_open: usize,
}

fn sample_peers(peers: &Peers) -> Vec<PeerSample> {
    let g = peers.lock().unwrap_or_else(|e| e.into_inner());
    g.iter()
        .map(|(id, p)| PeerSample {
            id: *id,
            name: p.name.clone(),
            ping: p.ping,
            route: crate::net::peer_route(&p.conn),
            buffered: p.jitter.buffered_frames_pub(),
            target_ms: p.jitter.target * 10,
            cuts: p.jitter.cuts,
            plc: p.jitter.plc_frames,
            fec: p.jitter.fec_frames,
            late: p.jitter.late_drops,
            rx_frames: p.rx_frames,
            remote_rx_recent: p.remote_rx_at.elapsed() < Duration::from_secs(5),
        })
        .collect()
}

fn gather_tick(peers: &Peers, recon: &Recon, ctl: &Arc<Ctl>) -> TickIn {
    let peers_list = sample_peers(peers);
    let (recon_ids, recon_open) = {
        let g = recon.lock().unwrap_or_else(|e| e.into_inner());
        let ids: Vec<EndpointId> = g.keys().cloned().collect();
        (ids, g.len())
    };
    let (ws_mb, priv_mb) = log::process_mem_mb();
    TickIn {
        in_call: ctl.in_call.load(Ordering::Relaxed),
        test: ctl.test.load(Ordering::Relaxed),
        cpu_secs: log::process_cpu_secs(),
        ws_mb: ws_mb as f32,
        priv_mb: priv_mb as f32,
        threads: log::process_threads(),
        ui_ms: 0.0,
        mic_rms: ctl.mic_level(),
        tx_frames: ctl.tx_frames.load(Ordering::Relaxed),
        rx_audio_bad: ctl.rx_audio_bad.load(Ordering::Relaxed),
        ring_in_drops: ctl.ring_in_drops.load(Ordering::Relaxed),
        ring_out_underruns: ctl.ring_out_underruns.load(Ordering::Relaxed),
        dec_us: ctl.opus_dec_us.load(Ordering::Relaxed),
        dec_n: ctl.opus_dec_n.load(Ordering::Relaxed),
        peers: peers_list,
        recon_ids,
        recon_open,
    }
}

// ---------------------------------------------------------------------------
// estado de la sesión de diagnóstico
// ---------------------------------------------------------------------------

struct DiagState {
    started: Instant,
    samples: u64,
    // series (§3.6: solo lo reciente)
    cpu: Ring,
    ws: Ring,
    priv_mb: Ring,
    mic: Ring,
    ui_ms: Ring,
    min_rtt: Ring,
    // agregados de sesión
    cpu_agg: Agg,
    ws_agg: Agg,
    priv_agg: Agg,
    ui_agg: Agg,
    // valores previos para deltas
    last_cpu_secs: f64,
    last_tx: u32,
    last_rx_total: u32,
    last_dec_us: u64,
    last_dec_n: u32,
    // tasas actuales (por segundo)
    tx_rate: u32,
    rx_rate: u32,
    dec_us_frame: f32,
    // llamada en curso y último resumen (§3.8)
    call: Option<CallTrack>,
    last_summary: String,
    // eventos
    events: VecDeque<(String, String)>,
    // últimos valores del tick
    last_in_call: bool,
    last_test: bool,
    last_file_block: Option<String>,
    // huellas por participante
    peers: HashMap<EndpointId, PeerTrack>,
}

struct PeerTrack {
    rtt: Ring,
    last_rx: u32,
    in_recon: bool,
    recon_count: u32,
}

struct CallTrack {
    started: Instant,
    rtt_sum: f64,
    rtt_n: u64,
    rtt_max: f64,
    tx0: u32,
    und0: u32,
    drop0: u32,
    bad0: u32,
    peers: HashMap<EndpointId, PeerCallBase>,
}

struct PeerCallBase {
    name: String,
    rx0: u32,
    cuts0: u32,
    plc0: u32,
    fec0: u32,
}

impl DiagState {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            samples: 0,
            cpu: Ring::new(RING_CAP),
            ws: Ring::new(RING_CAP),
            priv_mb: Ring::new(RING_CAP),
            mic: Ring::new(RING_CAP),
            ui_ms: Ring::new(RING_CAP),
            min_rtt: Ring::new(RING_CAP),
            cpu_agg: Agg::new(),
            ws_agg: Agg::new(),
            priv_agg: Agg::new(),
            ui_agg: Agg::new(),
            last_cpu_secs: log::process_cpu_secs(),
            last_tx: 0,
            last_rx_total: 0,
            last_dec_us: 0,
            last_dec_n: 0,
            tx_rate: 0,
            rx_rate: 0,
            dec_us_frame: 0.0,
            call: None,
            last_summary: String::new(),
            events: VecDeque::new(),
            last_in_call: false,
            last_test: false,
            last_file_block: None,
            peers: HashMap::new(),
        }
    }
}

struct Agg {
    n: u64,
    sum: f64,
    max: f32,
}

impl Agg {
    fn new() -> Self {
        Self {
            n: 0,
            sum: 0.0,
            max: f32::NEG_INFINITY,
        }
    }
    fn push(&mut self, v: f32) {
        if v.is_finite() {
            self.n += 1;
            self.sum += v as f64;
            if v > self.max {
                self.max = v;
            }
        }
    }
    fn mean(&self) -> f32 {
        if self.n == 0 {
            0.0
        } else {
            (self.sum / self.n as f64) as f32
        }
    }
    fn max_or(&self, def: f32) -> f32 {
        if self.max.is_finite() {
            self.max
        } else {
            def
        }
    }
}

/// Núcleo puro de un muestreo: series, agregados, huellas por participante y
/// transiciones de llamada (Call Quality Summary). Sin efectos secundarios.
fn apply_tick(st: &mut DiagState, input: &TickIn) {
    st.samples += 1;

    // CPU % = delta de segundos de CPU / delta de muestreo (1 núcleo = 100 %).
    let cpu_delta = (input.cpu_secs - st.last_cpu_secs).max(0.0);
    let cpu_pct = (cpu_delta / (SAMPLE_MS as f64 / 1000.0) * 100.0) as f32;
    st.last_cpu_secs = input.cpu_secs;

    // tasas de audio (por segundo, sobre el tick de 500 ms)
    st.tx_rate = input.tx_frames.wrapping_sub(st.last_tx) * 2;
    st.last_tx = input.tx_frames;
    let rx_now: u32 = input.peers.iter().map(|p| p.rx_frames).sum();
    st.rx_rate = rx_now.wrapping_sub(st.last_rx_total) * 2;
    st.last_rx_total = rx_now;
    let dec_us = input.dec_us.wrapping_sub(st.last_dec_us) as f32;
    let dec_n = input.dec_n.wrapping_sub(st.last_dec_n);
    st.last_dec_us = input.dec_us;
    st.last_dec_n = input.dec_n;
    if dec_n > 0 {
        st.dec_us_frame = dec_us / dec_n as f32;
    }

    // series y agregados
    st.cpu.push(cpu_pct);
    st.cpu_agg.push(cpu_pct);
    st.ws.push(input.ws_mb);
    st.ws_agg.push(input.ws_mb);
    st.priv_mb.push(input.priv_mb);
    st.priv_agg.push(input.priv_mb);
    st.mic.push(input.mic_rms.clamp(0.0, 1.0));
    if input.ui_ms > 0.0 {
        st.ui_ms.push(input.ui_ms);
        st.ui_agg.push(input.ui_ms);
    }

    // huellas por participante: RTT (gráfica §3.3) + reconexiones
    let recon_set: HashSet<EndpointId> = input.recon_ids.iter().cloned().collect();
    let mut nuevos_eventos: Vec<String> = Vec::new();
    for p in &input.peers {
        let track = st.peers.entry(p.id).or_insert_with(|| PeerTrack {
            rtt: Ring::new(RING_CAP),
            last_rx: 0,
            in_recon: false,
            recon_count: 0,
        });
        track.rtt.push(p.ping as f32);
        track.last_rx = p.rx_frames;
        let in_recon = recon_set.contains(&p.id);
        if in_recon && !track.in_recon {
            track.recon_count += 1;
            nuevos_eventos.push(format!("reconexión en curso: {}", p.name));
        }
        track.in_recon = in_recon;
    }
    for ev in nuevos_eventos {
        push_event(st, &ev);
    }
    // limpiar huellas de quien ya no está (RAM acotada)
    st.peers
        .retain(|id, _| input.peers.iter().any(|p| &p.id == id));

    // RTT mínimo del tick para la gráfica global
    let min_rtt = input
        .peers
        .iter()
        .map(|p| p.ping)
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(f64::INFINITY, f64::min);
    if min_rtt.is_finite() {
        st.min_rtt.push(min_rtt as f32);
    }

    // transiciones de llamada → Call Quality Summary (§3.8)
    if input.in_call {
        if st.call.is_none() {
            st.call = Some(CallTrack {
                started: Instant::now(),
                rtt_sum: 0.0,
                rtt_n: 0,
                rtt_max: 0.0,
                tx0: input.tx_frames,
                und0: input.ring_out_underruns,
                drop0: input.ring_in_drops,
                bad0: input.rx_audio_bad,
                peers: input
                    .peers
                    .iter()
                    .map(|p| {
                        (
                            p.id,
                            PeerCallBase {
                                name: p.name.clone(),
                                rx0: p.rx_frames,
                                cuts0: p.cuts,
                                plc0: p.plc,
                                fec0: p.fec,
                            },
                        )
                    })
                    .collect(),
            });
            push_event(st, "llamada iniciada");
        }
        if let Some(call) = st.call.as_mut() {
            for p in &input.peers {
                if p.ping.is_finite() && p.ping > 0.0 {
                    call.rtt_sum += p.ping;
                    call.rtt_n += 1;
                    if p.ping > call.rtt_max {
                        call.rtt_max = p.ping;
                    }
                }
                call.peers
                    .entry(p.id)
                    .or_insert_with(|| PeerCallBase {
                        name: p.name.clone(),
                        rx0: p.rx_frames,
                        cuts0: p.cuts,
                        plc0: p.plc,
                        fec0: p.fec,
                    })
                    .name = p.name.clone(); // renombrados al vuelo
            }
        }
    } else if st.call.is_some() {
        let call = st.call.take().unwrap();
        st.last_summary = build_summary(&call, input);
        push_event(st, "llamada finalizada");
    }

    st.last_in_call = input.in_call;
    st.last_test = input.test;
    st.last_file_block = if input.in_call || input.test {
        Some(build_file_block(input, st))
    } else {
        None
    };
}

// ---------------------------------------------------------------------------
// resumen de calidad de llamada (§3.8)
// ---------------------------------------------------------------------------

fn build_summary(call: &CallTrack, input: &TickIn) -> String {
    let dur = call.started.elapsed().as_secs();
    let mut s = String::new();
    s.push_str(&format!(
        "Duración {} · {} participante{}\n",
        fmt_dur(dur),
        call.peers.len(),
        if call.peers.len() == 1 { "" } else { "s" }
    ));
    let rtt_mean = if call.rtt_n > 0 {
        call.rtt_sum / call.rtt_n as f64
    } else {
        0.0
    };
    s.push_str(&format!(
        "RTT medio {} (máx {}) · underruns {} · descartadas {} · RX mal {}\n",
        fmt_ms(rtt_mean),
        fmt_ms(call.rtt_max),
        input.ring_out_underruns.wrapping_sub(call.und0),
        input.ring_in_drops.wrapping_sub(call.drop0),
        input.rx_audio_bad.wrapping_sub(call.bad0),
    ));
    let mut names: Vec<(&EndpointId, &PeerCallBase)> = call.peers.iter().collect();
    names.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    for (id, base) in &names {
        let now = input.peers.iter().find(|p| &p.id == *id);
        let rx = now.map(|p| p.rx_frames).unwrap_or(base.rx0);
        let cuts = now.map(|p| p.cuts).unwrap_or(base.cuts0);
        let plc = now.map(|p| p.plc).unwrap_or(base.plc0);
        let fec = now.map(|p| p.fec).unwrap_or(base.fec0);
        s.push_str(&format!(
            "{}: {} · cortes {} · PLC {} · FEC {}\n",
            base.name,
            fmt_thousands(rx.wrapping_sub(base.rx0)),
            cuts.wrapping_sub(base.cuts0),
            plc.wrapping_sub(base.plc0),
            fec.wrapping_sub(base.fec0),
        ));
    }
    s.push_str(&format!(
        "TX {} tramas\n",
        fmt_thousands(input.tx_frames.wrapping_sub(call.tx0))
    ));
    // Nota honesta exigida por la especificación §3.8.
    s.push_str("(RTT = ida y vuelta de red; no es latencia boca-a-oído.)");
    s
}

// ---------------------------------------------------------------------------
// helpers de formato
// ---------------------------------------------------------------------------

fn fmt_dur(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn fmt_ms(v: f64) -> String {
    if v.is_finite() && v > 0.0 {
        format!("{v:.0} ms")
    } else {
        "—".into()
    }
}

fn fmt_thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    let len = s.len();
    for (i, c) in s.chars().enumerate() {
        out.push(c);
        let rem = len - 1 - i;
        if rem > 0 && rem.is_multiple_of(3) {
            out.push('.');
        }
    }
    out
}

fn hhmmss_now() -> String {
    let (h, m, s) = log::local_hhmmss();
    format!("{h:02}:{m:02}:{s:02}")
}

fn push_event(st: &mut DiagState, text: &str) {
    st.events.push_back((hhmmss_now(), text.to_string()));
    while st.events.len() > EVENTS_CAP {
        st.events.pop_front();
    }
}

// ---------------------------------------------------------------------------
// evento público + registro en archivo
// ---------------------------------------------------------------------------

/// Registra un evento del Modo Debug (anillo en memoria + archivo si activo).
/// Coste cuando está apagado: una lectura atómica.
pub fn event(msg: &str) {
    if !enabled() {
        return;
    }
    let clean: String = msg.replace('\n', " | ");
    write_raw(&format!("[{}][EV] {clean}\n", log::stamp_now()));
    if let Some(core) = CORE.get() {
        let mut st = lock_state(core);
        if let Some(state) = st.as_mut() {
            push_event(state, &clean);
        }
    }
}

/// Cabecera de sesión en el archivo de depuración (solo si está activo).
pub fn init_session() {
    if !enabled() {
        return;
    }
    write_raw(&format!(
        "\n===== MODO DEBUG WalkieRust {} ({}/{}) =====\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
}

fn diag_path() -> PathBuf {
    downloads_dir().join("WalkieRust_debug.log")
}

fn write_raw(s: &str) {
    if s.is_empty() || !enabled() {
        return;
    }
    static DIAG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _g = DIAG_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let path = diag_path();
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_DIAG_BYTES {
            let bak = path.with_file_name("WalkieRust_debug.log.old");
            let _ = fs::remove_file(&bak);
            let _ = fs::rename(&path, &bak);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(s.as_bytes());
    }
}

/// Bloque de registro por muestreo (mismo espíritu que el de la Beta 0.10).
fn build_file_block(input: &TickIn, st: &DiagState) -> String {
    let mut out = format!(
        "[{}][STAT] cpu={:.1}% mem={:.1}/{:.1}MB hilos={} mic={:.3} tx={}/s rx={}/s und={} drops={} bad={} dec={:.0}us recon={}\n",
        log::stamp_now(),
        st.cpu.last().unwrap_or(0.0),
        input.ws_mb,
        input.priv_mb,
        input.threads,
        input.mic_rms,
        st.tx_rate,
        st.rx_rate,
        input.ring_out_underruns,
        input.ring_in_drops,
        input.rx_audio_bad,
        st.dec_us_frame,
        input.recon_open,
    );
    for p in &input.peers {
        let short: String = p.id.to_string().chars().take(8).collect();
        out.push_str(&format!(
            "[{}][PEER] {short} {} ping={:.0}ms buf={}ms({}) cortes={} plc={} fec={} late={} rx={} eco={}\n",
            log::stamp_now(),
            p.name,
            p.ping,
            p.target_ms,
            p.buffered,
            p.cuts,
            p.plc,
            p.fec,
            p.late,
            p.rx_frames,
            if p.remote_rx_recent { "si" } else { "no" },
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// snapshot para el panel (lo pide la interfaz)
// ---------------------------------------------------------------------------

pub struct PeerSnap {
    pub name: String,
    pub rtt: String,
    pub route: String,
    pub buf: String,
    pub loss: String,
    pub rx: String,
    pub back: String,
}

pub struct EventSnap {
    pub time: String,
    pub text: String,
}

pub struct PanelSnap {
    pub version: String,
    pub os: String,
    pub uptime_txt: String,
    // general
    pub cpu_txt: String,
    pub cpu_chart: String,
    pub ram_txt: String,
    pub ram_chart: String,
    pub priv_threads_txt: String,
    pub ui_refresh_txt: String,
    pub alloc_txt: String,
    // red
    pub net_global_txt: String,
    pub recon_txt: String,
    pub rtt_chart: String,
    pub peers: Vec<PeerSnap>,
    // audio
    pub in_out_txt: String,
    pub mic_level: f32,
    pub peak_txt: String,
    pub tx_rx_txt: String,
    pub under_txt: String,
    pub opus_txt: String,
    pub dsp_txt: String,
    pub jbuf_txt: String,
    pub side_txt: String,
    // vídeo
    pub video_txt: String,
    // resumen y eventos
    pub summary: String,
    pub events: Vec<EventSnap>,
}

/// Datos listos para pintar el panel. `None` si el modo está apagado
/// (la interfaz no debería pedirlo entonces: cero trabajo).
pub fn panel_snapshot() -> Option<PanelSnap> {
    if !enabled() {
        return None;
    }
    let core = CORE.get()?;
    let ctl = &core.ctl;
    let st = lock_state(core);
    let state = st.as_ref()?;
    let peer_samples = sample_peers(&core.peers);

    let mut peers_snap: Vec<PeerSnap> = Vec::new();
    for p in &peer_samples {
        let jit = state
            .peers
            .get(&p.id)
            .map(|t| t.rtt.jitter_abs_mean())
            .unwrap_or(0.0);
        let rtt = if p.ping.is_finite() && p.ping > 0.0 {
            if jit > 0.05 {
                format!("{} (±{:.0})", fmt_ms(p.ping), jit)
            } else {
                fmt_ms(p.ping)
            }
        } else {
            "—".into()
        };
        peers_snap.push(PeerSnap {
            name: p.name.clone(),
            rtt,
            route: p.route.to_string(),
            buf: format!("{} ms · {}", p.target_ms, p.buffered),
            loss: format!(
                "cortes {} · PLC {} · FEC {} · late {}",
                p.cuts, p.plc, p.fec, p.late
            ),
            rx: format!("{} tr", fmt_thousands(p.rx_frames)),
            back: if p.remote_rx_recent {
                "te reciben".into()
            } else {
                "sin eco".to_string()
            },
        });
    }

    let dsp_on = ctl.aec.load(Ordering::Relaxed);
    let ns_txt = match ctl.ns_level.load(Ordering::Relaxed) {
        0 => "NS off".to_string(),
        1 => "NS suave".to_string(),
        2 => "NS media".to_string(),
        _ => "NS alta".to_string(),
    };
    let auto_level = ctl.auto_level.load(Ordering::Relaxed);
    let targets: Vec<usize> = peer_samples.iter().map(|p| p.target_ms).collect();
    let jbuf_txt = if targets.is_empty() {
        "— (sin llamada)".to_string()
    } else {
        let tmin = targets.iter().min().unwrap();
        let tmax = targets.iter().max().unwrap();
        if tmin == tmax {
            format!("objetivo {} ms · igualador {}", tmin, on_txt(auto_level))
        } else {
            format!(
                "objetivo {}–{} ms · igualador {}",
                tmin,
                tmax,
                on_txt(auto_level)
            )
        }
    };
    let recon_now = state.peers.values().filter(|t| t.in_recon).count();
    let recon_total: u32 = state.peers.values().map(|t| t.recon_count).sum();

    Some(PanelSnap {
        version: env!("CARGO_PKG_VERSION").into(),
        os: format!("{} · {}", std::env::consts::OS, std::env::consts::ARCH),
        uptime_txt: format!(
            "arrancó hace {} · {} muestras",
            fmt_dur(core.boot.elapsed().as_secs()),
            state.samples
        ),
        cpu_txt: format!(
            "ahora {:.1} % · media {:.1} % · máx {:.1} % (1 núcleo = 100 %)",
            state.cpu.last().unwrap_or(0.0),
            state.cpu_agg.mean(),
            state.cpu_agg.max_or(0.0),
        ),
        cpu_chart: spark(&state.cpu, CHART_W, CHART_H, 0.0, 100.0),
        ram_txt: format!(
            "WS ahora {:.1} MB · media {:.1} MB · máx {:.1} MB",
            state.ws.last().unwrap_or(0.0),
            state.ws_agg.mean(),
            state.ws_agg.max_or(0.0),
        ),
        ram_chart: spark_auto(&state.ws, CHART_W, CHART_H),
        priv_threads_txt: format!(
            "privada {:.1} MB · hilos {}",
            state.priv_mb.last().unwrap_or(0.0),
            log::process_threads(),
        ),
        ui_refresh_txt: format!(
            "período {} · jitter máx {}",
            opt_ms(state.ui_ms.last()),
            opt_ms_f(state.ui_agg.max_or(0.0)),
        ),
        alloc_txt: "no instrumentado (requiere el asignador global)".into(),
        net_global_txt: format!(
            "TX {} tr/s · datagramas err {} · RX mal {}",
            state.tx_rate,
            ctl.tx_net_err.load(Ordering::Relaxed),
            ctl.rx_audio_bad.load(Ordering::Relaxed),
        ),
        recon_txt: format!("{recon_now} en ventana ahora · {recon_total} totales de sesión"),
        rtt_chart: spark_auto(&state.min_rtt, CHART_W, CHART_H),
        peers: peers_snap,
        in_out_txt: format!(
            "entrada {} Hz · salida {} Hz",
            ctl.in_rate.load(Ordering::Relaxed),
            ctl.out_rate.load(Ordering::Relaxed),
        ),
        mic_level: state.mic.last().unwrap_or(0.0).clamp(0.0, 1.0),
        peak_txt: format!("pico {:.2}", crate::state::get_f32(&ctl.mic_peak)),
        tx_rx_txt: format!("TX {} tr/s · RX {} tr/s", state.tx_rate, state.rx_rate),
        under_txt: format!(
            "underruns {} · descartadas {} · RX mal {}",
            ctl.ring_out_underruns.load(Ordering::Relaxed),
            ctl.ring_in_drops.load(Ordering::Relaxed),
            ctl.rx_audio_bad.load(Ordering::Relaxed),
        ),
        opus_txt: format!(
            "codificación {} µs/trama · decodificación {:.0} µs/trama",
            ctl.opus_enc_us.load(Ordering::Relaxed),
            state.dec_us_frame,
        ),
        dsp_txt: format!(
            "AEC {} · {} µs/trama · {}",
            on_txt(dsp_on),
            ctl.aec_us.load(Ordering::Relaxed),
            ns_txt,
        ),
        jbuf_txt,
        side_txt: format!(
            "{} · vol {} % · {}",
            on_txt(ctl.side.load(Ordering::Relaxed)),
            (crate::state::get_f32(&ctl.side_vol) * 100.0).round() as i32,
            if ctl.side_call_only.load(Ordering::Relaxed) {
                "solo en llamadas"
            } else {
                "también en prueba"
            },
        ),
        video_txt: {
            let v = &crate::video::STATS;
            let enc_n = v.enc_n.load(Ordering::Relaxed);
            let dec_n = v.dec_n.load(Ordering::Relaxed);
            let enc_avg = if enc_n > 0 {
                v.enc_us.load(Ordering::Relaxed) / enc_n as u64
            } else {
                0
            };
            let dec_avg = if dec_n > 0 {
                v.dec_us.load(Ordering::Relaxed) / dec_n as u64
            } else {
                0
            };
            let src_s = v
                .src_screen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let src_c = v
                .src_camera
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            format!(
                "pantalla {} ({} fps) · cámara {} ({} fps) · RX {} fps · enc {} µs/frame · dec {} µs · frags TX {} (err {}) · RX {} (incompletos {} · oversize {}) · escritorio {}",
                if v.active_screen.load(Ordering::Relaxed) {
                    format!("SÍ · {src_s}")
                } else {
                    "no".into()
                },
                v.tx_fps_screen.load(Ordering::Relaxed),
                if v.active_camera.load(Ordering::Relaxed) {
                    format!("SÍ · {src_c}")
                } else {
                    "no".into()
                },
                v.tx_fps_camera.load(Ordering::Relaxed),
                v.rx_fps.load(Ordering::Relaxed),
                enc_avg,
                dec_avg,
                v.tx_frags.load(Ordering::Relaxed),
                v.tx_err.load(Ordering::Relaxed),
                v.rx_frags.load(Ordering::Relaxed),
                v.rx_incomplete.load(Ordering::Relaxed),
                v.rx_oversize.load(Ordering::Relaxed),
                on_txt(crate::loopback::STATS.active.load(Ordering::Relaxed)),
            )
        },
        summary: if state.last_summary.is_empty() {
            if let Some(call) = state.call.as_ref() {
                format!(
                    "En llamada desde {} — el resumen aparece al colgar.",
                    fmt_dur(call.started.elapsed().as_secs())
                )
            } else {
                "Sin llamadas desde que se activó el Modo Debug.".into()
            }
        } else {
            state.last_summary.clone()
        },
        events: state
            .events
            .iter()
            .rev()
            .map(|(t, x)| EventSnap {
                time: t.clone(),
                text: x.clone(),
            })
            .collect(),
    })
}

fn on_txt(on: bool) -> &'static str {
    if on {
        "ON"
    } else {
        "OFF"
    }
}

fn opt_ms(v: Option<f32>) -> String {
    match v {
        Some(v) if v > 0.0 => format!("{v:.0} ms"),
        _ => "—".into(),
    }
}

fn opt_ms_f(v: f32) -> String {
    if v > 0.0 {
        format!("{v:.0} ms")
    } else {
        "—".into()
    }
}

// ---------------------------------------------------------------------------
// reinicio de estadísticas + exportación de informe (§3.7)
// ---------------------------------------------------------------------------

/// Reinicia SOLO las estadísticas de la sesión de diagnóstico (series,
/// eventos y agregados). Los contadores compartidos de audio no se tocan
/// (los usan «te reciben» y otras lógicas en marcha).
pub fn reset_stats() {
    let Some(core) = CORE.get() else { return };
    if !enabled() {
        return;
    }
    {
        let mut st = lock_state(core);
        if st.is_some() {
            *st = Some(DiagState::new());
        }
    }
    event("estadísticas de la sesión reiniciadas");
}

/// Genera el informe `.txt` saneado en la carpeta Descargas.
/// Sin conversaciones, grabaciones, claves, secretos de invitación ni IPs.
pub fn export_report() -> std::io::Result<PathBuf> {
    let mut r = String::new();
    r.push_str(&format!(
        "WALKIERUST {} · INFORME DEBUG\n",
        env!("CARGO_PKG_VERSION")
    ));
    r.push_str(&format!(
        "Fecha: {} (UTC) · SO: {} · {}\n",
        log::stamp_now(),
        std::env::consts::OS,
        std::env::consts::ARCH,
    ));

    let snap = panel_snapshot();
    if let Some(s) = &snap {
        // duración real de la sesión de debug (no del proceso completo)
        let sesion_txt = CORE
            .get()
            .map(|core| {
                let st = lock_state(core);
                st.as_ref()
                    .map(|state| fmt_dur(state.started.elapsed().as_secs()))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        r.push_str(&format!(
            "Sesión debug activa desde hace {sesion_txt} · muestra cada {} s\n",
            SAMPLE_MS as f64 / 1000.0,
        ));
        r.push_str("\n== GENERAL ==\n");
        r.push_str(&format!("CPU del proceso: {}\n", s.cpu_txt));
        r.push_str(&format!("RAM working set: {}\n", s.ram_txt));
        r.push_str(&format!("RAM privada y hilos: {}\n", s.priv_threads_txt));
        r.push_str(&format!("Refresco UI: {}\n", s.ui_refresh_txt));
        r.push_str(&format!("Asignaciones: {}\n", s.alloc_txt));

        r.push_str("\n== RED (por participante) ==\n");
        r.push_str(&format!("{}\n", s.recon_txt));
        r.push_str(&format!("{}\n", s.net_global_txt));

        r.push_str("\n== AUDIO ==\n");
        r.push_str(&format!("{}\n", s.in_out_txt));
        r.push_str(&format!(
            "Nivel micro: RMS {:.3} · {}\n",
            s.mic_level, s.peak_txt
        ));
        r.push_str(&format!("{}\n", s.tx_rx_txt));
        r.push_str(&format!("{}\n", s.under_txt));
        r.push_str(&format!("{}\n", s.opus_txt));
        r.push_str(&format!("{}\n", s.dsp_txt));
        r.push_str(&format!("Jitter buffer: {}\n", s.jbuf_txt));
        r.push_str(&format!("Sidetone: {}\n", s.side_txt));

        r.push_str("\n== VÍDEO Y CÁMARA ==\n");
        r.push_str(&format!("{}\n", s.video_txt));

        r.push_str("\n== RESUMEN DE LA ÚLTIMA LLAMADA ==\n");
        r.push_str(&format!("{}\n", s.summary));
    } else {
        r.push_str("(modo debug apagado: sin métricas)\n");
    }

    // participantes actuales en detalle
    if let Some(core) = CORE.get() {
        for p in sample_peers(&core.peers) {
            let short: String = p.id.to_string().chars().take(8).collect();
            r.push_str(&format!(
                "  {} ({}): {} · {} · buffer {} ms ({} tr) · {}\n",
                p.name,
                short,
                fmt_ms(p.ping),
                p.route,
                p.target_ms,
                p.buffered,
                if p.remote_rx_recent {
                    "te reciben"
                } else {
                    "sin eco"
                },
            ));
        }
    }

    // eventos recientes
    r.push_str("\n== EVENTOS RECIENTES ==\n");
    if let Some(core) = CORE.get() {
        let st = lock_state(core);
        if let Some(state) = st.as_ref() {
            if state.events.is_empty() {
                r.push_str("(sin eventos)\n");
            }
            for (t, x) in &state.events {
                r.push_str(&format!("[{t}] {x}\n"));
            }
        } else {
            r.push_str("(modo debug apagado)\n");
        }
    }

    // últimas líneas del registro general (mismo saneado que el informe Beta)
    r.push_str("\n== ÚLTIMAS LÍNEAS DEL REGISTRO GENERAL (sin claves ni IPs) ==\n");
    r.push_str(&log::tail(40));

    let path = downloads_dir().join(format!(
        "WalkieRust_debug_{}.txt",
        log::ymd_hms(log::now_secs())
    ));
    fs::create_dir_all(downloads_dir())?;
    fs::write(&path, &r)?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// métrica de refresco de interfaz (la llama el hilo «refresco-ui»)
// ---------------------------------------------------------------------------

/// Período medido del bucle de refresco de la interfaz (solo si debug activo).
pub fn note_ui_tick(period_ms: f32) {
    if !enabled() {
        return;
    }
    let Some(core) = CORE.get() else { return };
    let mut st = lock_state(core);
    if let Some(state) = st.as_mut() {
        state.ui_ms.push(period_ms);
        state.ui_agg.push(period_ms);
    }
}

// ---------------------------------------------------------------------------
// anillo de métricas + gráfica de chispa
// ---------------------------------------------------------------------------

/// Anillo de f32 de capacidad fija: 0 asignaciones por `push`.
struct Ring {
    data: Box<[f32]>,
    pos: usize,
    len: usize,
}

impl Ring {
    fn new(cap: usize) -> Self {
        Self {
            data: vec![0.0; cap].into_boxed_slice(),
            pos: 0,
            len: 0,
        }
    }
    fn push(&mut self, v: f32) {
        if self.data.is_empty() {
            return;
        }
        self.data[self.pos] = v;
        self.pos = (self.pos + 1) % self.data.len();
        if self.len < self.data.len() {
            self.len += 1;
        }
    }
    fn len(&self) -> usize {
        self.len
    }
    fn last(&self) -> Option<f32> {
        if self.len == 0 {
            None
        } else {
            Some(self.data[(self.pos + self.data.len() - 1) % self.data.len()])
        }
    }
    /// Itera de la más antigua a la más reciente.
    fn iter(&self) -> impl Iterator<Item = f32> + '_ {
        let start = (self.pos + self.data.len() - self.len) % self.data.len();
        let cap = self.data.len();
        (0..self.len).map(move |i| self.data[(start + i) % cap])
    }
    /// Media de |Δ| entre muestras consecutivas (variación tipo jitter RTT).
    fn jitter_abs_mean(&self) -> f32 {
        let mut prev: Option<f32> = None;
        let mut acc = 0.0f32;
        let mut n = 0u32;
        for v in self.iter() {
            if let Some(p) = prev {
                acc += (v - p).abs();
                n += 1;
            }
            prev = Some(v);
        }
        if n == 0 {
            0.0
        } else {
            acc / n as f32
        }
    }
}

/// Comandos SVG de una chispa escalada a `w×h` con rango fijo [lo..hi].
fn spark(r: &Ring, w: f32, h: f32, lo: f32, hi: f32) -> String {
    let n = r.len();
    if n < 2 {
        return String::new();
    }
    let span = (hi - lo).max(1e-6);
    // submuestreo: como máximo un punto cada 3 px
    let max_pts = ((w / 3.0).max(1.0)) as usize;
    let step = n.div_ceil(max_pts).max(1);
    let count = n.div_ceil(step);
    let dx = if count > 1 {
        w / (count - 1) as f32
    } else {
        0.0
    };
    let mut cmds = String::with_capacity(count * 12);
    let mut first = true;
    let mut x = 0.0f32;
    for (i, v) in r.iter().enumerate() {
        if i % step != 0 && i != n - 1 {
            continue;
        }
        let frac = ((v - lo) / span).clamp(0.0, 1.0);
        let y = 2.0 + (h - 4.0) * (1.0 - frac);
        if first {
            cmds.push_str(&format!("M {x:.1} {y:.1}"));
            first = false;
        } else {
            cmds.push_str(&format!(" L {x:.1} {y:.1}"));
        }
        x += dx;
    }
    cmds
}

/// Chispa con rango automático (mín/máx de la propia serie, con margen).
fn spark_auto(r: &Ring, w: f32, h: f32) -> String {
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for v in r.iter() {
        if v.is_finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if !lo.is_finite() || hi < lo {
        return String::new();
    }
    if hi - lo < 1e-3 {
        hi = lo + 1.0;
    }
    let mid = (lo + hi) / 2.0;
    let half = (hi - lo) * 0.65;
    spark(r, w, h, mid - half, mid + half)
}

// ---------------------------------------------------------------------------
// tests (puros: sin hilos, sin red, sin estado global)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn ring_with(vals: &[f32]) -> Ring {
        let mut r = Ring::new(8);
        for v in vals {
            r.push(*v);
        }
        r
    }

    #[test]
    fn anillo_conserva_solo_lo_reciente() {
        let mut r = Ring::new(4);
        for v in 1..=6 {
            r.push(v as f32);
        }
        assert_eq!(r.len(), 4, "capacidad fija");
        assert_eq!(r.last(), Some(6.0), "la última es la más reciente");
        let vals: Vec<f32> = r.iter().collect();
        assert_eq!(
            vals,
            vec![3.0, 4.0, 5.0, 6.0],
            "las 4 más recientes en orden"
        );
    }

    #[test]
    fn jitter_abs_mean_es_cero_siempre_constante() {
        let r = ring_with(&[5.0, 5.0, 5.0, 5.0]);
        assert_eq!(r.jitter_abs_mean(), 0.0);
        let r2 = ring_with(&[10.0, 20.0, 10.0, 20.0]);
        assert!((r2.jitter_abs_mean() - 10.0).abs() < 1e-3);
    }

    #[test]
    fn chispa_queda_dentro_del_lienzo() {
        let r = ring_with(&[0.0, 50.0, 100.0, 25.0, 75.0]);
        let cmds = spark(&r, 378.0, 38.0, 0.0, 100.0);
        assert!(cmds.starts_with("M "), "empieza en M: {cmds}");
        assert!(cmds.contains(" L "), "traza segmentos: {cmds}");
        for seg in cmds.split(" L ").skip(1) {
            let y: f32 = seg.split(' ').nth(1).unwrap().parse().unwrap();
            assert!((0.0..=38.0).contains(&y), "y={y} fuera del lienzo");
        }
        // menos de 2 puntos: chispa vacía
        assert_eq!(spark(&Ring::new(4), 100.0, 10.0, 0.0, 1.0), "");
    }

    #[test]
    fn chispa_auto_constante_no_pania() {
        let r = ring_with(&[7.0, 7.0, 7.0]);
        let cmds = spark_auto(&r, 100.0, 10.0);
        assert!(!cmds.is_empty(), "serie constante pinta línea plana");
    }

    fn tick_prueba(id: &EndpointId, in_call: bool, tx: u32, und: u32) -> TickIn {
        TickIn {
            in_call,
            test: false,
            cpu_secs: 0.0,
            ws_mb: 30.0,
            priv_mb: 9.0,
            threads: 10,
            ui_ms: 0.0,
            mic_rms: 0.03,
            tx_frames: tx,
            rx_audio_bad: 1,
            ring_in_drops: 0,
            ring_out_underruns: und,
            dec_us: 50_000,
            dec_n: 1000,
            peers: vec![PeerSample {
                id: *id,
                name: "Alejandro".into(),
                ping: 23.0,
                route: "directo",
                buffered: 3,
                target_ms: 30,
                cuts: 1,
                plc: 3,
                fec: 2,
                late: 0,
                rx_frames: 900,
                remote_rx_recent: true,
            }],
            recon_ids: vec![],
            recon_open: 0,
        }
    }

    #[test]
    fn resumen_de_llamada_contiene_lo_exigido() {
        let key = iroh::SecretKey::generate();
        let id = key.public();
        let mut st = DiagState::new();
        apply_tick(&mut st, &tick_prueba(&id, true, 1000, 2));
        // fin de llamada: mismas métricas + tramas y underruns que subieron
        let fin = tick_prueba(&id, false, 1200, 3);
        apply_tick(&mut st, &fin);
        let summary = st.last_summary.clone();
        assert!(summary.contains("Duración"), "dice la duración: {summary}");
        assert!(summary.contains("1 participante"), "nº de participantes");
        assert!(summary.contains("Alejandro"), "nombra participantes");
        assert!(summary.contains("RTT medio 23 ms"), "RTT medio: {summary}");
        assert!(
            summary.contains("boca-a-oído"),
            "aclara que el RTT no es latencia boca-a-oído"
        );
        assert!(summary.contains("TX 200"), "TX de la llamada: {summary}");
        assert!(
            summary.contains("underruns 1"),
            "delta de underruns: {summary}"
        );
    }

    #[test]
    fn activar_y_desactivar_solo_mueve_la_bandera() {
        // Sin register(): el toggle solo cambia la bandera; sin hilos ni estado.
        set_enabled(true);
        assert!(enabled());
        set_enabled(false);
        assert!(!enabled());
        // event() apagado no debe tocar nada (ni entrar en pánico)
        event("no debe registrarse");
    }

    /// Humo de integración del muestreador (correrlo a demanda, solo):
    /// `cargo test -- --ignored diag_smoke` — valida register → activación →
    /// muestras reales (/proc en Linux, FFI en Windows) → snapshot → informe.
    /// Ignorado por defecto porque toca el estado global y el sistema de archivos.
    #[test]
    #[ignore = "smoke manual: cargo test -- --ignored"]
    fn diag_smoke_pipeline_completo() {
        use crate::audio::Ctl;
        let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
        let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
        let ctl = Arc::new(Ctl::new(0, 0.1, 0.6));
        // APPDATA → temporal para que el informe no ensucie el repositorio.
        let tmp = std::env::temp_dir().join(format!("wr-dbg-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        std::env::set_var("APPDATA", &tmp);
        register(peers, recon, ctl);
        set_enabled(true);
        // deja que el muestreador tome ~6 muestras
        std::thread::sleep(Duration::from_millis(3200));
        let snap = panel_snapshot().expect("snapshot con el modo activo");
        assert!(
            !snap.cpu_txt.is_empty(),
            "cpu_txt relleno: {}",
            snap.cpu_txt
        );
        assert!(snap.ram_txt.contains("WS"), "ram_txt: {}", snap.ram_txt);
        assert!(
            snap.events
                .iter()
                .any(|e| e.text.contains("modo debug activado")),
            "el evento de activación quedó en el anillo"
        );
        let path = export_report().expect("informe exportado");
        let txt = fs::read_to_string(&path).unwrap();
        assert!(txt.contains("INFORME DEBUG"), "cabecera: {path:?}");
        assert!(txt.contains("== GENERAL =="), "secciones presentes");
        set_enabled(false);
        assert!(panel_snapshot().is_none(), "apagado no hay snapshot");
        // coste cero apagado: el estado queda en None
        if let Some(core) = CORE.get() {
            assert!(lock_state(core).is_none(), "sin buffers apagado");
        }
        let _ = fs::remove_dir_all(&tmp);
    }
}
