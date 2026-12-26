//! WalkieRust Beta 0.11 — Fase 1: Debug Mode Foundation.
//! Buffer circular acotado, métricas del proceso, sparklines SVG, resumen de
//! calidad y exportación saneada (nunca filtra claves, tokens, tickets ni IPs).
//! Coste 0 cuando el modo Debug está apagado.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

/// Capacidad máxima del histórico en memoria (180 s = 3 minutos a 1 Hz).
pub const RING_CAP: usize = 180;

/// Contador ligero opcional de asignaciones/rebuilds críticos instrumentados.
static ALLOC_EVENTS: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn record_alloc_event(count: u64) {
    ALLOC_EVENTS.fetch_add(count, Ordering::Relaxed);
}

#[inline]
pub fn alloc_events_total() -> u64 {
    ALLOC_EVENTS.load(Ordering::Relaxed)
}

pub fn reset_alloc_events() {
    ALLOC_EVENTS.store(0, Ordering::Relaxed);
}

#[derive(Clone, Debug, Default)]
pub struct DebugSample {
    pub timestamp_sec: u64,
    pub cpu_pct: f32,
    pub mem_ws_mb: f32,
    pub mem_priv_mb: f32,
    pub threads: u32,
    pub ui_hz: f32,
    pub rtt_ms: f32,
    pub jitter_ms: f32,
    pub loss_pct: f32,
    pub tx_kbps: f32,
    pub rx_kbps: f32,
    pub opus_enc_us: u32,
    pub opus_dec_us: u32,
    pub aec_us: u32,
    pub ns_us: u32,
    pub sidetone_us: u32,
    pub underruns_total: u32,
    pub overruns_total: u32,
    pub video_fps: f32,
    pub video_kbps: f32,
    pub video_drops: u32,
}

pub struct DebugRing {
    cap: usize,
    items: VecDeque<DebugSample>,
}

impl DebugRing {
    pub fn new(cap: usize) -> Self {
        let cap = cap.max(1);
        Self {
            cap,
            items: VecDeque::with_capacity(cap.min(RING_CAP)),
        }
    }

    pub fn push(&mut self, sample: DebugSample) {
        if self.items.len() >= self.cap {
            self.items.pop_front();
        }
        self.items.push_back(sample);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn snapshot(&self) -> Vec<DebugSample> {
        self.items.iter().cloned().collect()
    }

    pub fn sparkline_path(&self, width: f32, height: f32, f: fn(&DebugSample) -> f32) -> String {
        if self.items.is_empty() {
            return String::new();
        }
        let mut max_v = 1.0f32;
        for s in &self.items {
            let v = f(s);
            if v.is_finite() && v > max_v {
                max_v = v;
            }
        }
        let n = self.items.len();
        let w = width.max(10.0);
        let h = height.max(10.0);
        let pad = 2.0f32;
        let usable_h = (h - pad * 2.0).max(2.0);
        let step = if n > 1 { w / (n - 1) as f32 } else { 0.0 };
        let mut path = String::with_capacity(n * 18);
        for (i, s) in self.items.iter().enumerate() {
            let val = f(s).max(0.0).min(max_v);
            let x = if n > 1 { i as f32 * step } else { w * 0.5 };
            let y = pad + usable_h * (1.0 - val / max_v);
            if i == 0 {
                path.push_str(&format!("M {x:.1} {y:.1}"));
            } else {
                path.push_str(&format!(" L {x:.1} {y:.1}"));
            }
        }
        if n == 1 {
            path.push_str(&format!(" L {w:.1} {:.1}", h * 0.5));
        }
        path
    }
}

#[derive(Clone, Debug, Default)]
pub struct PeerDebugInfo {
    pub short_id: String,
    pub name: String,
    pub route: String,
    pub rtt_ms: f32,
    pub jitter_ms: f32,
    pub loss_pct: f32,
    pub late_drops: u32,
    pub cuts: u32,
    pub plc_frames: u32,
    pub fec_frames: u32,
    pub buf_ms: u32,
    pub rx_frames: u32,
    pub remote_rx_frames: u32,
    pub tx_kbps: f32,
    pub rx_kbps: f32,
    pub state: String,
    pub reconnects: u32,
    pub leveler_active: bool,
    pub opus_dec_us: u32,
}

#[derive(Clone, Debug, Default)]
pub struct VideoDebugInfo {
    pub active_source: String,
    pub capture_device: String,
    pub configured_res: String,
    pub effective_res: String,
    pub configured_fps: u32,
    pub actual_fps: f32,
    pub configured_kbps: u32,
    pub actual_kbps: f32,
    pub frames_captured: u64,
    pub frames_dropped: u64,
    pub capture_us: u32,
    pub encode_us: u32,
    pub decode_us: u32,
    pub render_us: u32,
    pub encoder_name: String,
    pub is_hardware: bool,
    pub share_state: String,
    pub cam_state: String,
    pub desktop_audio_state: String,
    pub active_sources: u32,
    pub hw_available: String,
}

#[derive(Clone, Debug, Default)]
pub struct DebugUiSnapshot {
    pub uptime_sec: u64,
    pub cpu_pct: f32,
    pub mem_ws_mb: f32,
    pub mem_priv_mb: f32,
    pub threads: u32,
    pub ui_hz: f32,
    pub alloc_events: u64,
    pub in_level: f32,
    pub out_level: f32,
    pub in_rate: u32,
    pub out_rate: u32,
    pub overruns: u32,
    pub underruns: u32,
    pub dropped_frames: u32,
    pub plc_total: u32,
    pub fec_total: u32,
    pub jitter_ms: f32,
    pub opus_enc_us: u32,
    pub opus_dec_us: u32,
    pub aec_us: u32,
    pub ns_us: u32,
    pub leveler_on: bool,
    pub sidetone_state: String,
    pub sidetone_us: u32,
    pub rtt_avg_ms: f32,
    pub loss_pct: f32,
    pub tx_kbps: f32,
    pub rx_kbps: f32,
    pub samples_count: usize,
    pub rtt_spark: String,
    pub cpu_spark: String,
    pub ram_spark: String,
    pub peers: Vec<PeerDebugInfo>,
    pub video: VideoDebugInfo,
}

#[derive(Clone, Debug, Default)]
pub struct CallQualitySummary {
    pub duration_sec: u64,
    pub remote_peers: String,
    pub mean_rtt_ms: f32,
    pub max_rtt_ms: f32,
    pub mean_jitter_ms: f32,
    pub loss_pct: f32,
    pub underruns: u32,
    pub overruns: u32,
    pub video_used: bool,
    pub video_avg_fps: f32,
    pub video_drops: u32,
}

impl CallQualitySummary {
    /// El RTT NUNCA se presenta como latencia boca-a-oído.
    pub fn from_ring(
        ring: &DebugRing,
        duration_sec: u64,
        remote_peers: String,
        fallback_rtt_ms: f32,
        fallback_loss_pct: f32,
        fallback_underruns: u32,
        fallback_overruns: u32,
    ) -> Self {
        if ring.is_empty() {
            return Self {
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
            };
        }
        let n = ring.len() as f32;
        let mut rtt_sum = 0.0f32;
        let mut rtt_max = 0.0f32;
        let mut jitter_sum = 0.0f32;
        let mut loss_sum = 0.0f32;
        let mut underruns = 0u32;
        let mut overruns = 0u32;
        let mut video_fps_sum = 0.0f32;
        let mut video_samples = 0u32;
        let mut video_drops = 0u32;
        for s in &ring.items {
            rtt_sum += s.rtt_ms;
            if s.rtt_ms > rtt_max {
                rtt_max = s.rtt_ms;
            }
            jitter_sum += s.jitter_ms;
            loss_sum += s.loss_pct;
            underruns = s.underruns_total.max(underruns);
            overruns = s.overruns_total.max(overruns);
            if s.video_fps > 0.0 {
                video_fps_sum += s.video_fps;
                video_samples += 1;
            }
            video_drops = s.video_drops.max(video_drops);
        }
        let video_used = video_samples > 0;
        Self {
            duration_sec,
            remote_peers,
            mean_rtt_ms: rtt_sum / n,
            max_rtt_ms: rtt_max,
            mean_jitter_ms: jitter_sum / n,
            loss_pct: loss_sum / n,
            underruns: underruns.max(fallback_underruns),
            overruns: overruns.max(fallback_overruns),
            video_used,
            video_avg_fps: if video_used {
                video_fps_sum / video_samples as f32
            } else {
                0.0
            },
            video_drops,
        }
    }
}

/// Comprueba si un token parece una dirección IPv4 (no se exporta en informes).
fn looks_like_ipv4(tok: &str) -> bool {
    let trimmed = tok
        .trim_matches(|c: char| !c.is_ascii_digit() && c != '.')
        .trim_end_matches('.');
    let mut parts = trimmed.split('.');
    let mut count = 0usize;
    for p in &mut parts {
        if p.is_empty() || p.len() > 3 || !p.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        if p.parse::<u16>().map(|n| n > 255).unwrap_or(true) {
            return false;
        }
        count += 1;
    }
    count == 4
}

/// Sanea una línea antes de escribirla en el informe exportado:
/// elimina enlaces `walkie://`, claves hex largas, pares clave/token/secreto,
/// IPs IPv4 y saltos de línea.
pub fn sanitize_report_line(raw: &str) -> String {
    let single = raw.replace(['\n', '\r'], " | ");
    let mut out = String::with_capacity(single.len());
    for token in single.split_whitespace() {
        let low = token.to_ascii_lowercase();
        if low.starts_with("walkie://") {
            out.push_str("walkie://[REDACTADO]");
        } else if token.len() >= 32 && token.chars().all(|c| c.is_ascii_hexdigit()) {
            out.push_str("[CLAVE-REDACTADA]");
        } else if low.starts_with("secret=")
            || low.starts_with("token=")
            || low.starts_with("key=")
            || low.starts_with("clave=")
            || low.starts_with("bearer=")
        {
            let k = token.split('=').next().unwrap_or("key");
            out.push_str(k);
            out.push_str("=[REDACTADO]");
        } else if looks_like_ipv4(token) {
            out.push_str("[IP-REDACTADA]");
        } else {
            out.push_str(token);
        }
        out.push(' ');
    }
    out.trim_end().to_string()
}

/// Genera el informe técnico saneado completo en texto plano `.txt`.
pub fn format_debug_report(
    version: &str,
    duration_sec: u64,
    snap: &DebugUiSnapshot,
    events: &[String],
    errors: &[String],
) -> String {
    let mut out = String::with_capacity(4096);
    out.push_str("=== WalkieRust — Informe de Diagnóstico (Saneado) ===\n");
    out.push_str(&format!("Versión: {version}\n"));
    out.push_str(&format!(
        "Sistema: {} ({})\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    out.push_str(&format!("Duración de llamada: {duration_sec} s\n"));
    out.push_str(&format!("Tiempo de proceso: {} s\n", snap.uptime_sec));
    out.push_str("\n[PRIVACIDAD]\n");
    out.push_str("Este informe NO incluye conversaciones, audio grabado, claves privadas, ");
    out.push_str("secretos de invitación ni direcciones IP.\n");

    out.push_str("\n[RENDIMIENTO GENERAL]\n");
    out.push_str(&format!(
        "CPU: {:.1}% | WS: {:.1} MB | Privada: {:.1} MB | Hilos: {} | UI: {:.1} Hz | Alloc: {}\n",
        snap.cpu_pct,
        snap.mem_ws_mb,
        snap.mem_priv_mb,
        snap.threads,
        snap.ui_hz,
        snap.alloc_events
    ));

    out.push_str("\n[RED POR PARTICIPANTE]\n");
    if snap.peers.is_empty() {
        out.push_str("(sin participantes activos)\n");
    } else {
        for p in &snap.peers {
            let line = format!(
                "peer={} ruta={} estado={} rtt={:.1}ms(NO boca-a-oído) jitter={:.1}ms  loss={:.2}% late={} cuts={} plc={} fec={} buf={}ms tx={:.1}kbps rx={:.1}kbps  recon={} leveler={} opus_dec={}us",
                p.short_id,
                p.route,
                p.state,
                p.rtt_ms,
                p.jitter_ms,
                p.loss_pct,
                p.late_drops,
                p.cuts,
                p.plc_frames,
                p.fec_frames,
                p.buf_ms,
                p.tx_kbps,
                p.rx_kbps,
                p.reconnects,
                p.leveler_active,
                p.opus_dec_us
            );
            out.push_str(&sanitize_report_line(&line));
            out.push('\n');
        }
    }

    out.push_str("\n[AUDIO]\n");
    out.push_str(&format!(
        "Entrada: {:.3} @ {} Hz | Salida: {:.3} @ {} Hz\n",
        snap.in_level, snap.in_rate, snap.out_level, snap.out_rate
    ));
    out.push_str(&format!(
        "Overruns: {} | Underruns: {} | Drops: {} | PLC: {} | FEC: {} | Jitter: {:.1} ms\n",
        snap.overruns,
        snap.underruns,
        snap.dropped_frames,
        snap.plc_total,
        snap.fec_total,
        snap.jitter_ms
    ));
    out.push_str(&format!(
        "Opus enc: {} us | dec: {} us | AEC: {} us | NS: {} us | Leveler: {} | Sidetone: {} ({} us)\n",
        snap.opus_enc_us,
        snap.opus_dec_us,
        snap.aec_us,
        snap.ns_us,
        if snap.leveler_on { "ON" } else { "OFF" },
        snap.sidetone_state,
        snap.sidetone_us
    ));

    out.push_str("\n[VÍDEO, CÁMARA Y AUDIO DEL ESCRITORIO]\n");
    let v = &snap.video;
    out.push_str(&format!(
        "Fuente: {} | Dispositivo: {} | Fuentes activas: {}\n",
        v.active_source,
        sanitize_report_line(&v.capture_device),
        v.active_sources
    ));
    out.push_str(&format!(
        "Res: {} -> {} | FPS: {} -> {:.1} | Bitrate: {} -> {:.0} kbps\n",
        v.configured_res,
        v.effective_res,
        v.configured_fps,
        v.actual_fps,
        v.configured_kbps,
        v.actual_kbps
    ));
    out.push_str(&format!(
        "Frames: cap={} drop={} | cap={}us enc={}us dec={}us ren={}us\n",
        v.frames_captured, v.frames_dropped, v.capture_us, v.encode_us, v.decode_us, v.render_us
    ));
    out.push_str(&format!(
        "Encoder: {} (HW={}) | HW disp: {} | Share: {} | Cam: {} | DeskAudio: {}\n",
        v.encoder_name,
        v.is_hardware,
        v.hw_available,
        v.share_state,
        v.cam_state,
        v.desktop_audio_state
    ));

    out.push_str("\n[EVENTOS RECIENTES]\n");
    if events.is_empty() {
        out.push_str("(sin eventos)\n");
    } else {
        for e in events {
            out.push_str(&sanitize_report_line(e));
            out.push('\n');
        }
    }

    out.push_str("\n[ERRORES]\n");
    if errors.is_empty() {
        out.push_str("(sin errores)\n");
    } else {
        for e in errors {
            out.push_str(&sanitize_report_line(e));
            out.push('\n');
        }
    }
    out
}

/// Lee uso de CPU del proceso (%) e hilos activos en Windows (no-op fuera).
#[cfg(windows)]
pub struct SysSampler {
    last_proc: u64,
    last_wall: u64,
}

#[cfg(windows)]
impl SysSampler {
    pub fn new() -> Self {
        Self {
            last_proc: 0,
            last_wall: 0,
        }
    }

    pub fn sample_cpu_and_threads(&mut self) -> (f32, u32) {
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct FileTime {
            low: u32,
            high: u32,
        }
        #[repr(C)]
        struct ThreadEntry32 {
            dw_size: u32,
            cnt_usage: u32,
            th32_thread_id: u32,
            th32_owner_process_id: u32,
            tp_base_pri: i32,
            tp_delta_pri: i32,
            dw_flags: u32,
        }
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn GetCurrentProcessId() -> u32;
            fn GetProcessTimes(
                h: isize,
                creation: *mut FileTime,
                exit: *mut FileTime,
                kernel: *mut FileTime,
                user: *mut FileTime,
            ) -> i32;
            fn GetSystemTimeAsFileTime(ft: *mut FileTime);
            fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
            fn Thread32First(snap: isize, entry: *mut ThreadEntry32) -> i32;
            fn Thread32Next(snap: isize, entry: *mut ThreadEntry32) -> i32;
            fn CloseHandle(h: isize) -> i32;
        }
        fn ft_u64(ft: FileTime) -> u64 {
            ((ft.high as u64) << 32) | ft.low as u64
        }
        let z = FileTime { low: 0, high: 0 };
        let (mut c, mut e, mut k, mut u, mut now) = (z, z, z, z, z);
        let cpu = unsafe {
            if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) != 0 {
                GetSystemTimeAsFileTime(&mut now);
                let proc_t = ft_u64(k).saturating_add(ft_u64(u));
                let wall_t = ft_u64(now);
                let pct = if self.last_wall > 0 && wall_t > self.last_wall {
                    let dp = proc_t.saturating_sub(self.last_proc) as f64;
                    let dw = wall_t.saturating_sub(self.last_wall) as f64;
                    let cores = std::thread::available_parallelism()
                        .map(|n| n.get())
                        .unwrap_or(1) as f64;
                    ((dp / (dw * cores)) * 100.0).clamp(0.0, 100.0) as f32
                } else {
                    0.0
                };
                self.last_proc = proc_t;
                self.last_wall = wall_t;
                pct
            } else {
                0.0
            }
        };
        let threads = unsafe {
            const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
            let pid = GetCurrentProcessId();
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snap == -1 || snap == 0 {
                0
            } else {
                let mut te = std::mem::zeroed::<ThreadEntry32>();
                te.dw_size = std::mem::size_of::<ThreadEntry32>() as u32;
                let mut count = 0u32;
                if Thread32First(snap, &mut te) != 0 {
                    loop {
                        if te.th32_owner_process_id == pid {
                            count += 1;
                        }
                        if Thread32Next(snap, &mut te) == 0 {
                            break;
                        }
                    }
                }
                CloseHandle(snap);
                count
            }
        };
        (cpu, threads)
    }
}

#[cfg(windows)]
impl Default for SysSampler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(windows))]
pub struct SysSampler;

#[cfg(not(windows))]
impl SysSampler {
    pub fn new() -> Self {
        Self
    }

    pub fn sample_cpu_and_threads(&mut self) -> (f32, u32) {
        (0.0, 0)
    }
}

#[cfg(not(windows))]
impl Default for SysSampler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_acota_capacidad_y_summary_promedia() {
        let mut ring = DebugRing::new(2);
        ring.push(DebugSample {
            rtt_ms: 10.0,
            loss_pct: 0.0,
            underruns_total: 1,
            video_fps: 30.0,
            ..Default::default()
        });
        ring.push(DebugSample {
            rtt_ms: 20.0,
            loss_pct: 1.0,
            underruns_total: 3,
            video_fps: 60.0,
            ..Default::default()
        });
        ring.push(DebugSample {
            rtt_ms: 30.0,
            loss_pct: 2.0,
            underruns_total: 5,
            video_fps: 60.0,
            ..Default::default()
        });
        assert_eq!(ring.len(), 2);
        let s = CallQualitySummary::from_ring(&ring, 60, "Lucía".into(), 0.0, 0.0, 0, 0);
        assert!((s.mean_rtt_ms - 25.0).abs() < 0.01);
        assert_eq!(s.underruns, 5);
        assert!(s.video_used);
        assert!((s.video_avg_fps - 60.0).abs() < 0.01);
    }

    #[test]
    fn sanea_claves_tickets_e_ips() {
        let linea = "join walkie://abc123def clave 0123456789abcdef0123456789abcdef  secret=XYZ ip 192.168.1.42";
        let limpia = sanitize_report_line(linea);
        assert!(!limpia.contains("abc123def"));
        assert!(!limpia.contains("0123456789abcdef"));
        assert!(!limpia.contains("XYZ"));
        assert!(!limpia.contains("192.168.1.42"));
        assert!(limpia.contains("walkie://[REDACTADO]"));
        assert!(limpia.contains("[CLAVE-REDACTADA]"));
        assert!(limpia.contains("[IP-REDACTADA]"));
    }

    #[test]
    fn sparkline_genera_path_svg_valido() {
        let mut ring = DebugRing::new(4);
        assert!(ring.sparkline_path(120.0, 40.0, |s| s.rtt_ms).is_empty());
        ring.push(DebugSample {
            rtt_ms: 20.0,
            ..Default::default()
        });
        ring.push(DebugSample {
            rtt_ms: 40.0,
            ..Default::default()
        });
        let p = ring.sparkline_path(120.0, 40.0, |s| s.rtt_ms);
        assert!(p.starts_with("M "));
        assert!(p.contains(" L "));
    }

    #[test]
    fn informe_incluye_aviso_privacidad_y_rtt_no_boca_a_oido() {
        let snap = DebugUiSnapshot {
            peers: vec![PeerDebugInfo {
                short_id: "abcd1234".into(),
                route: "directo".into(),
                rtt_ms: 28.5,
                state: "conectado".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let txt = format_debug_report(
            "0.11.0",
            95,
            &snap,
            &["call join secret=supersecret".into()],
            &[],
        );
        assert!(txt.contains("NO boca-a-oído"));
        assert!(txt.contains("NO incluye conversaciones"));
        assert!(!txt.contains("supersecret"));
    }
}
