//! Sistema integrado de diagnóstico (WalkieRust Beta 0.11 — Modo Debug).
//! Apagado por defecto: 0 timers, 0 buffers históricos y 0 hilos extra cuando
//! está desactivado. Activación en caliente desde Ajustes → Avanzado → Diagnóstico
//! o arrancando con `WALKIERUST_DEBUG=1`.

use crate::audio::Ctl;
use crate::debug_metrics::{
    alloc_events_total, format_debug_report, reset_alloc_events, sanitize_report_line,
    CallQualitySummary, DebugRing, DebugSample, DebugUiSnapshot, PeerDebugInfo, SysSampler,
    VideoDebugInfo, RING_CAP,
};
use crate::friends::downloads_dir;
use crate::log;
use crate::net;
use crate::state::{get_f32, Peers, Recon};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_DIAG_BYTES: u64 = 4 * 1024 * 1024;
const MAX_EVENTS: usize = 64;
const MAX_ERRORS: usize = 32;

static DIAG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static DIAG_ENABLED: AtomicBool = AtomicBool::new(false);
static DIAG_ENV_CHECKED: AtomicBool = AtomicBool::new(false);
static SAMPLER_RUNNING: AtomicBool = AtomicBool::new(false);
static UI_TICKS: AtomicU32 = AtomicU32::new(0);
static RECONNECTS: AtomicU32 = AtomicU32::new(0);
static START_INSTANT: OnceLock<Instant> = OnceLock::new();
static LAST_CALL_DURATION_SEC: AtomicU64 = AtomicU64::new(0);

struct DiagState {
    ring: DebugRing,
    events: VecDeque<String>,
    errors: VecDeque<String>,
    video: VideoDebugInfo,
    last_cpu_pct: f32,
    last_threads: u32,
    last_ui_hz: f32,
    last_tx_bytes: u64,
    last_rx_bytes: u64,
    last_tx_kbps: f32,
    last_rx_kbps: f32,
    last_summary: Option<CallQualitySummary>,
}

impl DiagState {
    fn new() -> Self {
        Self {
            ring: DebugRing::new(RING_CAP),
            events: VecDeque::with_capacity(MAX_EVENTS),
            errors: VecDeque::with_capacity(MAX_ERRORS),
            video: VideoDebugInfo::default(),
            last_cpu_pct: 0.0,
            last_threads: 0,
            last_ui_hz: 0.0,
            last_tx_bytes: 0,
            last_rx_bytes: 0,
            last_tx_kbps: 0.0,
            last_rx_kbps: 0.0,
            last_summary: None,
        }
    }
}

static STATE: OnceLock<Mutex<Option<DiagState>>> = OnceLock::new();

fn state_lock() -> &'static Mutex<Option<DiagState>> {
    STATE.get_or_init(|| Mutex::new(None))
}

fn file_lock() -> &'static Mutex<()> {
    DIAG_LOCK.get_or_init(|| Mutex::new(()))
}

fn uptime_sec() -> u64 {
    START_INSTANT.get_or_init(Instant::now).elapsed().as_secs()
}

fn init_from_env_once() {
    if !DIAG_ENV_CHECKED.swap(true, Ordering::AcqRel) {
        let on = std::env::var("WALKIERUST_DEBUG")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if on {
            DIAG_ENABLED.store(true, Ordering::Relaxed);
        }
    }
}

#[inline]
pub fn enabled() -> bool {
    init_from_env_once();
    DIAG_ENABLED.load(Ordering::Relaxed)
}

#[inline]
pub fn note_ui_tick() {
    if DIAG_ENABLED.load(Ordering::Relaxed) {
        UI_TICKS.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn record_reconnect() {
    RECONNECTS.fetch_add(1, Ordering::Relaxed);
}

pub fn set_enabled(on: bool, peers: Peers, recon: Recon, ctl: Arc<Ctl>) {
    DIAG_ENV_CHECKED.store(true, Ordering::Release);
    if on {
        let _ = START_INSTANT.get_or_init(Instant::now);
        {
            let mut g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            if g.is_none() {
                *g = Some(DiagState::new());
            }
        }
        DIAG_ENABLED.store(true, Ordering::Release);
        init_session();
        spawn_sampler(peers, recon, ctl);
    } else {
        DIAG_ENABLED.store(false, Ordering::Release);
        UI_TICKS.store(0, Ordering::Relaxed);
        // Liberar completamente el buffer circular y los historiales (0 RAM en reposo).
        let mut g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        *g = None;
    }
}

pub fn reset_stats() {
    RECONNECTS.store(0, Ordering::Relaxed);
    UI_TICKS.store(0, Ordering::Relaxed);
    reset_alloc_events();
    let mut g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(st) = g.as_mut() {
        st.ring.clear();
        st.events.clear();
        st.errors.clear();
        st.last_tx_bytes = 0;
        st.last_rx_bytes = 0;
        st.last_tx_kbps = 0.0;
        st.last_rx_kbps = 0.0;
    }
}

pub fn update_video_info(info: VideoDebugInfo) {
    if !DIAG_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let mut g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(st) = g.as_mut() {
        st.video = info;
    }
}

pub fn diag_path() -> PathBuf {
    downloads_dir().join("WalkieRust_test_debug.log")
}

pub fn init_session() {
    let _ = START_INSTANT.get_or_init(Instant::now);
    if !enabled() {
        return;
    }
    {
        let mut g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            *g = Some(DiagState::new());
        }
    }
    let line = format!(
        "\n===== NUEVA SESION WalkieRust {} ({}/{}) =====\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    write_raw(&line);
    let (ws, priv_mb) = log::process_mem_mb();
    event(&format!(
        "inicio | mem_ws={ws:.1}MB mem_priv={priv_mb:.1}MB"
    ));
}

pub fn event(msg: &str) {
    if !DIAG_ENABLED.load(Ordering::Relaxed) {
        init_from_env_once();
        if !DIAG_ENABLED.load(Ordering::Relaxed) {
            return;
        }
    }
    let clean = sanitize_report_line(msg);
    {
        let mut g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(st) = g.as_mut() {
            if st.events.len() >= MAX_EVENTS {
                st.events.pop_front();
            }
            st.events.push_back(format!("[{}] {clean}", log::stamp_now()));
        }
    }
    let line = format!("[{}][EV] {clean}\n", log::stamp_now());
    write_raw(&line);
}

pub fn record_error(msg: &str) {
    if !DIAG_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let clean = sanitize_report_line(msg);
    let mut g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(st) = g.as_mut() {
        if st.errors.len() >= MAX_ERRORS {
            st.errors.pop_front();
        }
        st.errors.push_back(format!("[{}] {clean}", log::stamp_now()));
    }
}

fn write_raw(s: &str) {
    let _g = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    let path = diag_path();
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_DIAG_BYTES {
            let bak = path.with_file_name("WalkieRust_test_debug.log.old");
            let _ = fs::remove_file(&bak);
            let _ = fs::rename(&path, &bak);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(s.as_bytes());
    }
}

/// Construye el estado instantáneo para el panel Laboratorio Debug.
pub fn snapshot_ui(peers: &Peers, recon: &Recon, ctl: &Ctl) -> DebugUiSnapshot {
    let (ws, priv_mb) = log::process_mem_mb();
    let in_rate = ctl.in_rate.load(Ordering::Relaxed);
    let out_rate = ctl.out_rate.load(Ordering::Relaxed);
    let opus_enc_us = ctl.opus_enc_us.load(Ordering::Relaxed);
    let aec_us = ctl.aec_us.load(Ordering::Relaxed);
    let ns_us = ctl.ns_us.load(Ordering::Relaxed);
    let overruns = ctl.ring_in_drops.load(Ordering::Relaxed);
    let underruns = ctl.ring_out_underruns.load(Ordering::Relaxed);
    let in_level = ctl.mic_level();
    let out_level = get_f32(&ctl.out_level);
    let leveler_on = ctl.auto_level.load(Ordering::Relaxed);
    let sidetone_on = ctl.sidetone.enabled.load(Ordering::Relaxed);
    let sidetone_test = ctl.sidetone.testing.load(Ordering::Relaxed);
    let sidetone_us = ctl.sidetone.active_us.load(Ordering::Relaxed);
    let recon_n = recon.lock().map(|r| r.len() as u32).unwrap_or(0);

    let mut peer_infos = Vec::new();
    let mut rtt_sum = 0.0f32;
    let mut jitter_sum = 0.0f32;
    let mut plc_total = 0u32;
    let mut fec_total = 0u32;
    let mut dropped_frames = 0u32;
    let mut max_dec_us = 0u32;
    let mut loss_sum = 0.0f32;
    {
        let g = peers.lock().unwrap();
        for (id, p) in g.iter() {
            let short: String = id.to_string().chars().take(8).collect();
            let route = net::peer_route(&p.conn).to_string();
            let total_est = p.rx_frames.saturating_add(p.jitter.cuts).max(1);
            let loss_pct = (p.jitter.cuts as f32 / total_est as f32) * 100.0;
            let buf_ms = (p.jitter.target * 10) as u32;
            let dec_us = p.jitter.last_dec_us;
            let jitter_ms = (p.jitter.target.saturating_sub(1) * 10) as f32;
            rtt_sum += p.ping as f32;
            jitter_sum += jitter_ms;
            loss_sum += loss_pct;
            plc_total = plc_total.saturating_add(p.jitter.plc_frames);
            fec_total = fec_total.saturating_add(p.jitter.fec_frames);
            dropped_frames = dropped_frames.saturating_add(p.jitter.late_drops);
            max_dec_us = max_dec_us.max(dec_us);
            peer_infos.push(PeerDebugInfo {
                short_id: short,
                name: p.name.clone(),
                route,
                rtt_ms: p.ping as f32,
                jitter_ms,
                loss_pct,
                late_drops: p.jitter.late_drops,
                cuts: p.jitter.cuts,
                plc_frames: p.jitter.plc_frames,
                fec_frames: p.jitter.fec_frames,
                buf_ms,
                rx_frames: p.rx_frames,
                remote_rx_frames: p.remote_rx_frames,
                tx_kbps: 0.0,
                rx_kbps: 0.0,
                state: "conectado".into(),
                reconnects: RECONNECTS.load(Ordering::Relaxed) + recon_n,
                leveler_active: leveler_on,
                opus_dec_us: dec_us,
            });
        }
    }
    let pn = peer_infos.len().max(1) as f32;
    let rtt_avg_ms = if peer_infos.is_empty() {
        0.0
    } else {
        rtt_sum / pn
    };
    let jitter_ms = if peer_infos.is_empty() {
        0.0
    } else {
        jitter_sum / pn
    };
    let loss_pct = if peer_infos.is_empty() {
        0.0
    } else {
        loss_sum / pn
    };

    let (cpu_pct, threads, ui_hz, tx_kbps, rx_kbps, samples_count, rtt_spark, cpu_spark, ram_spark, video) = {
        let g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(st) = g.as_ref() {
            (
                st.last_cpu_pct,
                st.last_threads,
                st.last_ui_hz,
                st.last_tx_kbps,
                st.last_rx_kbps,
                st.ring.len(),
                st.ring.sparkline_path(220.0, 44.0, |s| s.rtt_ms),
                st.ring.sparkline_path(220.0, 44.0, |s| s.cpu_pct),
                st.ring.sparkline_path(220.0, 44.0, |s| s.mem_priv_mb),
                st.video.clone(),
            )
        } else {
            (
                0.0,
                0,
                0.0,
                0.0,
                0.0,
                0,
                String::new(),
                String::new(),
                String::new(),
                VideoDebugInfo::default(),
            )
        }
    };

    for p in &mut peer_infos {
        p.tx_kbps = tx_kbps / pn;
        p.rx_kbps = rx_kbps / pn;
    }

    let sidetone_state = if sidetone_test {
        "probando".to_string()
    } else if sidetone_on {
        "activo".to_string()
    } else {
        "apagado".to_string()
    };

    DebugUiSnapshot {
        uptime_sec: uptime_sec(),
        cpu_pct,
        mem_ws_mb: ws as f32,
        mem_priv_mb: priv_mb as f32,
        threads,
        ui_hz,
        alloc_events: alloc_events_total(),
        in_level,
        out_level,
        in_rate,
        out_rate,
        overruns,
        underruns,
        dropped_frames,
        plc_total,
        fec_total,
        jitter_ms,
        opus_enc_us,
        opus_dec_us: max_dec_us,
        aec_us,
        ns_us,
        leveler_on,
        sidetone_state,
        sidetone_us,
        rtt_avg_ms,
        loss_pct,
        tx_kbps,
        rx_kbps,
        samples_count,
        rtt_spark,
        cpu_spark,
        ram_spark,
        peers: peer_infos,
        video,
    }
}

/// Construye y guarda el resumen de calidad al finalizar la llamada.
pub fn finish_call_summary(
    duration_sec: u64,
    remote_peers: String,
    fallback_rtt_ms: f32,
    fallback_loss_pct: f32,
    fallback_underruns: u32,
    fallback_overruns: u32,
) -> CallQualitySummary {
    LAST_CALL_DURATION_SEC.store(duration_sec, Ordering::Relaxed);
    let mut g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
    let summary = if let Some(st) = g.as_ref() {
        CallQualitySummary::from_ring(
            &st.ring,
            duration_sec,
            remote_peers,
            fallback_rtt_ms,
            fallback_loss_pct,
            fallback_underruns,
            fallback_overruns,
        )
    } else {
        CallQualitySummary {
            duration_sec,
            remote_peers,
            mean_rtt_ms: fallback_rtt_ms,
            max_rtt_ms: fallback_rtt_ms,
            mean_jitter_ms: 0.0,
            loss_pct: fallback_loss_pct,
            underruns: fallback_underruns,
            overruns: fallback_overruns,
            video_used: false,
            video_avg_fps: 0.0,
            video_drops: 0,
        }
    };
    if let Some(st) = g.as_mut() {
        st.last_summary = Some(summary.clone());
    }
    summary
}

pub fn last_summary() -> Option<CallQualitySummary> {
    state_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|s| s.last_summary.clone())
}

/// Exporta un informe `.txt` saneado a `Descargas\WalkieRust_debug_YYYYMMDD_HHMMSS.txt`.
pub fn export_report(peers: &Peers, recon: &Recon, ctl: &Ctl) -> anyhow::Result<PathBuf> {
    let snap = snapshot_ui(peers, recon, ctl);
    let (events, errors): (Vec<String>, Vec<String>) = {
        let g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(st) = g.as_ref() {
            (
                st.events.iter().cloned().collect(),
                st.errors.iter().cloned().collect(),
            )
        } else {
            (Vec::new(), Vec::new())
        }
    };
    let duration = LAST_CALL_DURATION_SEC.load(Ordering::Relaxed);
    let text = format_debug_report(env!("CARGO_PKG_VERSION"), duration, &snap, &events, &errors);
    let stamp = log::ymd_hms(log::now_secs());
    let path = downloads_dir().join(format!("WalkieRust_debug_{stamp}.txt"));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, text)?;
    Ok(path)
}

/// Muestra un volcado cada 1 s SOLO mientras Debug esté activo.
/// Al desactivar Debug, el hilo termina inmediatamente y libera sus recursos.
pub fn spawn_sampler(peers: Peers, recon: Recon, ctl: Arc<Ctl>) {
    if !enabled() {
        return;
    }
    if SAMPLER_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("debug-sampler".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut sys = SysSampler::new();
            let mut prev_tx_b = ctl.tx_bytes.load(Ordering::Relaxed);
            let mut prev_rx_b = ctl.rx_bytes.load(Ordering::Relaxed);
            while DIAG_ENABLED.load(Ordering::Acquire) {
                let (cpu_pct, threads) = sys.sample_cpu_and_threads();
                let (ws, priv_mb) = log::process_mem_mb();
                let ui_ticks = UI_TICKS.swap(0, Ordering::Relaxed);
                let tx_b = ctl.tx_bytes.load(Ordering::Relaxed);
                let rx_b = ctl.rx_bytes.load(Ordering::Relaxed);
                let tx_kbps = (tx_b.saturating_sub(prev_tx_b) * 8) as f32 / 1000.0;
                let rx_kbps = (rx_b.saturating_sub(prev_rx_b) * 8) as f32 / 1000.0;
                prev_tx_b = tx_b;
                prev_rx_b = rx_b;

                let (rtt_ms, jitter_ms, loss_pct, max_dec) = {
                    let g = peers.lock().unwrap();
                    if g.is_empty() {
                        (0.0f32, 0.0f32, 0.0f32, 0u32)
                    } else {
                        let mut r = 0.0f32;
                        let mut j = 0.0f32;
                        let mut l = 0.0f32;
                        let mut md = 0u32;
                        for p in g.values() {
                            r += p.ping as f32;
                            j += (p.jitter.target.saturating_sub(1) * 10) as f32;
                            let tot = p.rx_frames.saturating_add(p.jitter.cuts).max(1);
                            l += (p.jitter.cuts as f32 / tot as f32) * 100.0;
                            md = md.max(p.jitter.last_dec_us);
                        }
                        let n = g.len() as f32;
                        (r / n, j / n, l / n, md)
                    }
                };

                let enc_us = ctl.opus_enc_us.load(Ordering::Relaxed);
                let aec_us = ctl.aec_us.load(Ordering::Relaxed);
                let ns_us = ctl.ns_us.load(Ordering::Relaxed);
                let st_us = ctl.sidetone.active_us.load(Ordering::Relaxed);
                let under = ctl.ring_out_underruns.load(Ordering::Relaxed);
                let over = ctl.ring_in_drops.load(Ordering::Relaxed);

                let (_video_fps, _video_kbps, _video_drops) = {
                    let mut g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(st) = g.as_mut() {
                        st.last_cpu_pct = cpu_pct;
                        st.last_threads = threads;
                        st.last_ui_hz = ui_ticks as f32;
                        st.last_tx_bytes = tx_b;
                        st.last_rx_bytes = rx_b;
                        st.last_tx_kbps = tx_kbps;
                        st.last_rx_kbps = rx_kbps;
                        let vf = st.video.actual_fps;
                        let vk = st.video.actual_kbps;
                        let vd = st.video.frames_dropped as u32;

                        st.ring.push(DebugSample {
                            timestamp_sec: uptime_sec(),
                            cpu_pct,
                            mem_ws_mb: ws as f32,
                            mem_priv_mb: priv_mb as f32,
                            threads,
                            ui_hz: ui_ticks as f32,
                            rtt_ms,
                            jitter_ms,
                            loss_pct,
                            tx_kbps,
                            rx_kbps,
                            opus_enc_us: enc_us,
                            opus_dec_us: max_dec,
                            aec_us,
                            ns_us,
                            sidetone_us: st_us,
                            underruns_total: under,
                            overruns_total: over,
                            video_fps: vf,
                            video_kbps: vk,
                            video_drops: vd,
                        });
                        (vf, vk, vd)
                    } else {
                        (0.0, 0.0, 0)
                    }
                };

                if ctl.in_call.load(Ordering::Relaxed) || ctl.test.load(Ordering::Relaxed) {
                    let line = format!(
                        "[{}][STAT] cpu={cpu_pct:.1}% mem={ws:.1}/{priv_mb:.1}MB thr={threads}  rtt={rtt_ms:.1}ms loss={loss_pct:.2}% enc={enc_us}us aec={aec_us}us  ns={ns_us}us st={st_us}us und={under} ovr={over}\n",
                        log::stamp_now()
                    );
                    write_raw(&line);
                }

                std::thread::sleep(Duration::from_secs(1));
            }
            SAMPLER_RUNNING.store(false, Ordering::Release);
        });
}
