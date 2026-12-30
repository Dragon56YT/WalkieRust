//! WALKIERUST · Beta 0.11 · Fase 4 — Transporte de vídeo.
//!
//! Flujo de emisión (hilo propio, NUNCA el de voz):
//! `captura → JPEG intra (MJPEG-style, `image` puro en Rust) → trocear en
//! datagramas QUIC → pacing por fragmento`.
//!
//! Flujo de recepción: reensamblado por carril y participante dentro de
//! `handle_datagram` (barato: memcpy), y el JPEG se decodifica en un hilo
//! aparte — **decodificar NUNCA ocurre en el hilo de red** (una imagen 720p
//! cuesta ~10 ms y la voz manda, §arquitectura).
//!
//! Línea roja «el vídeo jamás bloquea la voz»: canales, hilos y buffers
//! completamente separados; colas acotadas (2) tanto en captura como en
//! decodificación; el frame que llega tarde se TIRA (se cuenta) en lugar de
//! acumular retardo.
//!
//! Codec v1: JPEG intra-only (calidad 60/72/85). El hardware (NVENC/QSV/AMF)
//! queda como mejora anotada en PLAN.md; `image` ya estaba en el grafo de
//! dependencias (0 descargas nuevas).

use crate::capture::{self, CapFrame, ShareTarget};
use crate::log;
use crate::protocol::{
    decode_video_stop, encode_video_stop, write_video_frag, Lane, VIDEO_FRAG_HDR, VIDEO_FRAG_MAX,
    VIDEO_FRAG_PAYLOAD, VIDEO_FRAME_MAX,
};
use crate::state::{Peer, Peers};
use iroh::endpoint::Connection;
use iroh::EndpointId;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

// NOTA DE ARQUITECTURA: los frames decodificados se guardan como RGB crudo
// en `Peer` (state.rs) y NO como `slint::Image`: esa no es `Send`/`Sync` y
// meterla en `Peers` rompería todos los hilos que comparten el mapa (mezcla,
// envío, red…). La conversión a imagen de Slint ocurre SOLO en el hilo de UI
// (`video::pump` → `invoke_from_event_loop`), que es donde debe ser.

/// Semilla global de `frame_id`: cada nueva compartición salta hacia delante
/// para que el receptor no confunda la sesión nueva con frames antiguos.
static NEXT_FRAME_ID: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(1);

/// Fragmentos (~1 KB) que salen juntos antes de ceder 1 ms (keyframes el doble de rápidos).
const BURST: usize = 32;

/// Codificador del carril: H.264 por hardware → H.264 por software → JPEG.
struct Codec {
    quality: u8,
    #[cfg_attr(not(windows), allow(dead_code))]
    fps: u8,
    #[cfg(windows)]
    h264: Option<crate::h264_mf::Encoder>,
    /// 0 = probar hardware, 1 = software, 2 = JPEG
    #[cfg(windows)]
    level: u8,
}

impl Codec {
    fn new(quality: u8, fps: u8) -> Self {
        Self {
            quality,
            fps,
            #[cfg(windows)]
            h264: None,
            #[cfg(windows)]
            level: 0,
        }
    }

    fn jpeg(&self, frame: &CapFrame) -> Vec<Vec<u8>> {
        match encode_jpeg(frame, self.quality) {
            Ok(j) => vec![j],
            Err(_) => {
                STATS.enc_dropped.fetch_add(1, Ordering::Relaxed);
                Vec::new()
            }
        }
    }

    /// Fuerza un frame clave (SPS+PPS+IDR) en el siguiente envío (p. ej. cuando
    /// entra alguien nuevo a la llamada mientras ya estamos compartiendo).
    fn reset_for_keyframe(&mut self) {
        #[cfg(windows)]
        {
            self.h264 = None;
        }
    }

    #[cfg(not(windows))]
    fn encode(&mut self, frame: &CapFrame) -> Vec<Vec<u8>> {
        self.jpeg(frame)
    }

    #[cfg(windows)]
    fn encode(&mut self, frame: &CapFrame) -> Vec<Vec<u8>> {
        // múltiplos de 16: recorta como mucho 15 px y evita relleno
        let (w, h) = (frame.w & !15, frame.h & !15);
        if w < 64 || h < 64 {
            return self.jpeg(frame);
        }
        while self.level < 2 {
            if self.h264.as_ref().map_or(true, |e| (e.w, e.h) != (w, h)) {
                self.h264 = None;
                let fps = self.fps.max(1) as u32;
                // Bitrate nítido para texto y juegos (techo 12 Mbps, sin saturar LAN/fibra)
                let rate = (w as u64 * h as u64 * fps as u64 * self.quality.max(40) as u64 / 520)
                    .clamp(650_000, 12_000_000) as u32;
                match crate::h264_mf::Encoder::new(w, h, fps, rate, self.level == 0) {
                    Ok(e) => {
                        let kind = if e.hardware { "hardware" } else { "software" };
                        log::info(&format!("vídeo: H.264 por {kind} {w}×{h} {rate} b/s"));
                        self.h264 = Some(e);
                    }
                    Err(e) => {
                        log::info(&format!(
                            "vídeo: H.264 nivel {} no disponible: {e:#}",
                            self.level
                        ));
                        self.level += 1;
                        continue;
                    }
                }
            }
            let Some(enc) = self.h264.as_mut() else { break };
            match enc.encode(&frame.rgb, frame.w as usize, frame.t_us) {
                Ok(units) => return units,
                Err(e) => {
                    log::error(&format!("vídeo: fallo del codificador: {e:#}"));
                    self.h264 = None;
                    self.level += 1;
                }
            }
        }
        self.jpeg(frame)
    }
}

// ---------------------------------------------------------------------------
// estadísticas globales (Modo Debug · Fase 1 las lee para el panel)
// ---------------------------------------------------------------------------

pub struct VStats {
    pub active_screen: AtomicBool,
    pub active_camera: AtomicBool,
    /// Descripción de la fuente activa (para panel e informe).
    pub src_screen: Mutex<String>,
    pub src_camera: Mutex<String>,
    // codificación
    pub enc_us: AtomicU64,
    pub enc_n: AtomicU32,
    pub enc_bytes: AtomicU64,
    pub enc_dropped: AtomicU32,
    // decodificación
    pub dec_us: AtomicU64,
    pub dec_n: AtomicU32,
    pub dec_failed: AtomicU32,
    // red
    pub tx_frags: AtomicU64,
    pub tx_err: AtomicU32,
    pub rx_frags: AtomicU64,
    pub rx_frames: AtomicU64,
    pub rx_incomplete: AtomicU32,
    pub rx_oversize: AtomicU32,
    /// FPS medidos en los últimos 5 s (emisión pantalla/cámara y recepción).
    pub tx_fps_screen: AtomicU32,
    pub tx_fps_camera: AtomicU32,
    pub rx_fps: AtomicU32,
}

pub static STATS: VStats = VStats {
    active_screen: AtomicBool::new(false),
    active_camera: AtomicBool::new(false),
    src_screen: Mutex::new(String::new()),
    src_camera: Mutex::new(String::new()),
    enc_us: AtomicU64::new(0),
    enc_n: AtomicU32::new(0),
    enc_bytes: AtomicU64::new(0),
    enc_dropped: AtomicU32::new(0),
    dec_us: AtomicU64::new(0),
    dec_n: AtomicU32::new(0),
    dec_failed: AtomicU32::new(0),
    tx_frags: AtomicU64::new(0),
    tx_err: AtomicU32::new(0),
    rx_frags: AtomicU64::new(0),
    rx_frames: AtomicU64::new(0),
    rx_incomplete: AtomicU32::new(0),
    rx_oversize: AtomicU32::new(0),
    tx_fps_screen: AtomicU32::new(0),
    tx_fps_camera: AtomicU32::new(0),
    rx_fps: AtomicU32::new(0),
};

fn note_enc_frame(us: u64, bytes: u64) {
    STATS.enc_us.fetch_add(us, Ordering::Relaxed);
    STATS.enc_n.fetch_add(1, Ordering::Relaxed);
    STATS.enc_bytes.fetch_add(bytes, Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// codificación / decodificación JPEG (funciones puras para tests)
// ---------------------------------------------------------------------------

/// Codifica un frame RGB8 a JPEG intra con calidad `q` (1–100) sin clonar el RGB.
pub fn encode_jpeg(frame: &CapFrame, q: u8) -> anyhow::Result<Vec<u8>> {
    let need = (frame.w as usize)
        .checked_mul(frame.h as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| anyhow::anyhow!("dimensiones RGB inválidas"))?;
    anyhow::ensure!(
        frame.rgb.len() >= need,
        "frame RGB con tamaño inconsistente"
    );
    let mut out = Vec::with_capacity(64 * 1024);
    let t = Instant::now();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q);
    enc.encode(
        &frame.rgb[..need],
        frame.w,
        frame.h,
        image::ExtendedColorType::Rgb8,
    )?;
    note_enc_frame(t.elapsed().as_micros() as u64, out.len() as u64);
    Ok(out)
}

/// Decodifica JPEG a frame RGB8.
pub fn decode_jpeg(jpeg: &[u8]) -> anyhow::Result<CapFrame> {
    let t = Instant::now();
    let img = image::load_from_memory(jpeg)?;
    let rgb = img.to_rgb8();
    let (w, h) = (rgb.width(), rgb.height());
    let frame = CapFrame {
        w,
        h,
        rgb: rgb.into_raw(),
        t_us: 0,
    };
    STATS
        .dec_us
        .fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
    STATS.dec_n.fetch_add(1, Ordering::Relaxed);
    Ok(frame)
}

// ---------------------------------------------------------------------------
// troceado y reensamblado (funciones puras para tests)
// ---------------------------------------------------------------------------

/// Parte un frame JPEG en cargas de fragmento. Devuelve la lista de trozos.
pub fn fragment(jpeg: &[u8]) -> Vec<&[u8]> {
    let n = jpeg.len().div_ceil(VIDEO_FRAG_PAYLOAD);
    if n > VIDEO_FRAG_MAX {
        return Vec::new(); // oversize: el emisor lo tira antes
    }
    jpeg.chunks(VIDEO_FRAG_PAYLOAD).collect()
}

/// Estado de reensamblado de UN carril de UN participante (§1 receptor:
/// el frame que pierde un fragmento se descarta entero — sin recuperación
/// de errores que acumule retardo). Un único búfer plano reutilizado (0
/// reservas por fragmento, frente a los 100–500 `Vec` anteriores).
#[derive(Default)]
pub struct Asm {
    frame: u16,
    total: u16,
    have: u32,
    buf: Vec<u8>,
    lens: Vec<u16>,
    got: Vec<bool>,
    started: bool,
    last_at: Option<Instant>,
    /// frames descartados por quedarse a medias (diagnóstico por carril).
    pub dropped: u32,
}

impl Asm {
    /// Mete un fragmento. Devuelve el JPEG/H.264 completo cuando cierra el frame.
    pub fn push(&mut self, frame: u16, idx: u16, total: u16, payload: &[u8]) -> Option<Vec<u8>> {
        if total == 0
            || total > VIDEO_FRAG_MAX as u16
            || idx >= total
            || payload.len() > VIDEO_FRAG_PAYLOAD
        {
            return None;
        }
        let now = Instant::now();
        // Si pasó >1.2 s sin fragmentos, la sesión anterior acabó: aceptar
        // cualquier `frame` nuevo aunque sea menor que el último visto.
        let stale = self
            .last_at
            .is_some_and(|t| now.duration_since(t) > Duration::from_millis(1200));
        self.last_at = Some(now);
        if stale || !self.started {
            if self.started && self.have < self.total as u32 {
                self.dropped += 1;
                STATS.rx_incomplete.fetch_add(1, Ordering::Relaxed);
            }
            self.begin(frame, total);
        } else if frame != self.frame {
            if self.have < self.total as u32 {
                // frame anterior sin cerrar: se tira (retardo, no recuperación)
                self.dropped += 1;
                STATS.rx_incomplete.fetch_add(1, Ordering::Relaxed);
            }
            if seq_lt_u16(frame, self.frame) {
                // fragmento rezagado de un frame ya descartado: a la basura
                return None;
            }
            self.begin(frame, total);
        } else if total != self.total {
            return None; // cabecera mentirosa para el mismo frame
        }
        let i = idx as usize;
        if !self.got[i] {
            self.got[i] = true;
            self.have += 1;
        }
        let off = i * VIDEO_FRAG_PAYLOAD;
        self.buf[off..off + payload.len()].copy_from_slice(payload);
        self.lens[i] = payload.len() as u16;
        if self.have >= self.total as u32 {
            return Some(self.take());
        }
        None
    }

    pub fn reset(&mut self) {
        self.started = false;
        self.have = 0;
        self.total = 0;
        self.last_at = None;
        self.buf = Vec::new();
        self.lens = Vec::new();
        self.got = Vec::new();
    }

    /// Reinicia el ensamblador para un frame nuevo reutilizando la capacidad ya reservada.
    fn begin(&mut self, frame: u16, total: u16) {
        let t = total as usize;
        self.started = true;
        self.frame = frame;
        self.total = total;
        self.have = 0;
        let need = t * VIDEO_FRAG_PAYLOAD;
        if self.buf.len() < need {
            self.buf.resize(need, 0);
        }
        self.lens.clear();
        self.lens.resize(t, 0);
        self.got.clear();
        self.got.resize(t, false);
    }

    /// Extrae el frame montado y reinicia el estado.
    fn take(&mut self) -> Vec<u8> {
        let t = self.total as usize;
        let cap: usize = self.lens.iter().map(|&l| l as usize).sum();
        let mut out = Vec::with_capacity(cap);
        for (i, &len) in self.lens.iter().take(t).enumerate() {
            let off = i * VIDEO_FRAG_PAYLOAD;
            out.extend_from_slice(&self.buf[off..off + len as usize]);
        }
        self.have = 0;
        self.total = 0;
        self.started = false;
        out
    }
}

/// `a < b` para números de secuencia u16 con envolvente (RFC 1982).
#[inline]
pub fn seq_lt_u16(a: u16, b: u16) -> bool {
    (a.wrapping_sub(b) as i16) < 0
}

// ---------------------------------------------------------------------------
// recepción: reensamblado (hilo de red) + decodificación (hilo propio)
// ---------------------------------------------------------------------------

/// Trabajo para el hilo de decodificación: quién, carril y JPEG crudo.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct DecKey {
    id: EndpointId,
    lane: Lane,
}

struct DecJob {
    key: DecKey,
    frame: u16,
    data: Vec<u8>,
    /// true = vaciar y cerrar el decodificador de este carril (VIDEO_STOP)
    reset: bool,
}

fn is_jpeg(data: &[u8]) -> bool {
    data.starts_with(&[0xFF, 0xD8])
}

/// Aviso «hay trabajo» y «hay imagen nueva»: nadie sondea con esperas fijas.
static JOB_READY: Condvar = Condvar::new();
static PIC_READY: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

pub fn signal_picture() {
    *PIC_READY.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    PIC_READY.1.notify_one();
}

/// La UI duerme aquí hasta que haya imagen nueva (o venza `max`).
pub fn wait_picture(max: Duration) {
    let g = PIC_READY.0.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok((mut g, _)) = PIC_READY.1.wait_timeout_while(g, max, |new| !*new) {
        *g = false;
    }
}

/// Estado H.264 de un carril recibido.
#[cfg(windows)]
struct H264Lane {
    dec: crate::h264_mf::Decoder,
    last: Option<u16>,
}

#[cfg(windows)]
type Decoders = std::collections::HashMap<DecKey, H264Lane>;
#[cfg(not(windows))]
type Decoders = ();

#[cfg(windows)]
fn decode_h264(lanes: &mut Decoders, job: &DecJob) -> anyhow::Result<Option<CapFrame>> {
    let key_frame = crate::yuv::has_nal(&job.data, 5);
    if !lanes.contains_key(&job.key) {
        if !key_frame {
            return Ok(None); // hasta el primer frame clave no hay imagen
        }
        lanes.insert(
            job.key,
            H264Lane {
                dec: crate::h264_mf::Decoder::new()?,
                last: None,
            },
        );
    }
    let Some(lane) = lanes.get_mut(&job.key) else {
        return Ok(None);
    };
    // Un hueco corrompería la imagen: esperar al siguiente frame clave.
    if !key_frame && lane.last != Some(job.frame.wrapping_sub(1)) {
        lane.last = None;
        return Ok(None);
    }
    lane.last = Some(job.frame);
    Ok(lane
        .dec
        .decode(&job.data)?
        .map(|(w, h, rgb)| CapFrame { w, h, rgb, t_us: 0 }))
}

#[cfg(not(windows))]
fn decode_h264(_: &mut Decoders, _: &DecJob) -> anyhow::Result<Option<CapFrame>> {
    anyhow::bail!("H.264 solo en Windows")
}

/// Cola con COALESCENCIA por (participante, carril): si llega un frame más
/// nuevo mientras hay uno sin decodificar, el viejo SE REEMPLAZA — el panel
/// solo quiere el último, el tardío no acumula retardo (§arquitectura).
static DECODE_Q: OnceLock<Mutex<VecDeque<DecJob>>> = OnceLock::new();
const DECODE_Q_CAP: usize = 8;

fn decode_q() -> &'static Mutex<VecDeque<DecJob>> {
    DECODE_Q.get_or_init(|| Mutex::new(VecDeque::with_capacity(DECODE_Q_CAP)))
}

/// Registra peers y arranca el hilo de decodificación (duerme si no hay
/// trabajo; cero CPU en reposo).
pub fn register(peers: Peers) {
    let _ = std::thread::Builder::new()
        .name("video-dec".into())
        .stack_size(512 * 1024)
        .spawn(move || decode_loop(peers));
}

fn decode_loop(peers: Peers) {
    let mut rx_t0 = Instant::now();
    let mut rx_n: u64 = 0;
    let mut lanes = Decoders::default();
    loop {
        let job = {
            let q = decode_q().lock().unwrap_or_else(|e| e.into_inner());
            let (mut q, _) = JOB_READY
                .wait_timeout_while(q, Duration::from_secs(10), |q| q.is_empty())
                .unwrap_or_else(|e| e.into_inner());
            q.pop_front()
        };
        let Some(job) = job else {
            // 10 s sin vídeo: soltar los decodificadores y la capacidad de la cola (RAM)
            lanes = Decoders::default();
            if let Ok(mut q) = decode_q().lock() {
                q.shrink_to_fit();
            }
            continue;
        };
        if job.reset {
            #[cfg(windows)]
            lanes.remove(&job.key);
            continue;
        }
        let decoded = if is_jpeg(&job.data) {
            decode_jpeg(&job.data).map(Some)
        } else {
            decode_h264(&mut lanes, &job)
        };
        match decoded {
            Ok(None) => {}
            Ok(Some(frame)) => {
                if frame.w == 0 || frame.h == 0 {
                    continue;
                }
                // Guardar como Arc<[u8]>: cero copias al pasar a `video-ui` y a la UI.
                let arc: Arc<[u8]> = Arc::from(frame.rgb);
                let mut g = peers.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(p) = g.get_mut(&job.key.id) {
                    p.video_lane_mut(job.key.lane).store(frame.w, frame.h, arc);
                    STATS.rx_frames.fetch_add(1, Ordering::Relaxed);
                    rx_n += 1;
                }
                drop(g);
                signal_picture();
            }
            Err(_) => {
                STATS.dec_failed.fetch_add(1, Ordering::Relaxed);
                // Un decodificador roto se rehace con el siguiente frame clave.
                #[cfg(windows)]
                lanes.remove(&job.key);
            }
        }
        // FPS de recepción medidos en ventanas de 5 s (como la emisión)
        let el = rx_t0.elapsed().as_secs();
        if el >= 5 {
            STATS
                .rx_fps
                .store((rx_n as f64 / el as f64) as u32, Ordering::Relaxed);
            rx_t0 = Instant::now();
            rx_n = 0;
        }
    }
}

/// Entrada del datagrama de vídeo desde `handle_datagram` (net.rs).
/// Reensambla (barato) y encola el JPEG cerrado para decodificar aparte.
pub fn rx_datagram(p: &[u8], peers: &Peers, id: EndpointId) {
    let Some((lane_b, frame, idx, total, payload)) = crate::protocol::decode_video_frag(p) else {
        return;
    };
    let lane = if lane_b == 0 {
        Lane::Screen
    } else {
        Lane::Camera
    };
    STATS.rx_frags.fetch_add(1, Ordering::Relaxed);
    // oversize manifiesto: no reservar semejante montón
    if total as usize * VIDEO_FRAG_PAYLOAD > VIDEO_FRAME_MAX {
        STATS.rx_oversize.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let mut closed: Option<Vec<u8>> = None;
    {
        let mut g = peers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(peer) = g.get_mut(&id) {
            let l = peer.video_lane_mut(lane);
            closed = l.asm.push(frame, idx, total, payload);
        }
    }
    if let Some(data) = closed {
        let key = DecKey { id, lane };
        let mut q = decode_q().lock().unwrap_or_else(|e| e.into_inner());
        if is_jpeg(&data) {
            // JPEG: cada frame es independiente, solo importa el último
            q.retain(|j| j.key != key);
        } else if q.iter().filter(|j| j.key == key).count() >= 2 {
            // H.264 atrasado (>=2 frames): vaciar cola para mantener el retardo al mínimo
            q.retain(|j| j.key != key);
        }
        if q.len() >= DECODE_Q_CAP * 2 {
            q.pop_front(); // techo de RAM
        }
        q.push_back(DecJob {
            key,
            frame,
            data,
            reset: false,
        });
        JOB_READY.notify_one();
    }
}

/// Señal inmediata `VIDEO_STOP`: el par dejó de compartir pantalla o cámara.
/// Limpia el mosaico y suelta el decodificador H.264 al instante.
pub fn rx_stop(p: &[u8], peers: &Peers, id: EndpointId) {
    let Some(lane) = decode_video_stop(p) else {
        return;
    };
    {
        let mut g = peers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(peer) = g.get_mut(&id) {
            peer.video_lane_mut(lane).clear();
        }
    }
    let key = DecKey { id, lane };
    {
        let mut q = decode_q().lock().unwrap_or_else(|e| e.into_inner());
        q.retain(|j| j.key != key);
        q.push_back(DecJob {
            key,
            frame: 0,
            data: Vec::new(),
            reset: true,
        });
        JOB_READY.notify_one();
    }
    signal_picture();
}

// ---------------------------------------------------------------------------
// emisión
// ---------------------------------------------------------------------------

/// Manejo de una sesión de compartición activa (pantalla o cámara).
pub struct ShareCtl {
    stop: Arc<AtomicBool>,
    lane: Lane,
}

impl ShareCtl {
    /// Parada, pedida o porque la captura murió sola.
    pub fn ended(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if self.lane == Lane::Screen {
            STATS.active_screen.store(false, Ordering::Relaxed);
            STATS.tx_fps_screen.store(0, Ordering::Relaxed);
        } else {
            STATS.active_camera.store(false, Ordering::Relaxed);
            STATS.tx_fps_camera.store(0, Ordering::Relaxed);
        }
    }
}

impl Drop for ShareCtl {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Arranca a compartir `target` por `lane` a todos los participantes.
/// SOLO se llama por acción explícita del usuario (§privacidad: cero
/// transmisión antes de «Compartir»; en reposo no se reserva nada).
pub fn share(
    peers: Peers,
    target: ShareTarget,
    lane: Lane,
    fps: u8,
    max_w: u32,
    max_h: u32,
    quality: u8,
) -> anyhow::Result<ShareCtl> {
    // describir ANTES de mover `target` a la sesión de captura
    let desc = describe(&target);
    let cap = capture::start(target, fps, max_w, max_h)?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    match lane {
        Lane::Screen => {
            STATS.active_screen.store(true, Ordering::Relaxed);
            *STATS.src_screen.lock().unwrap_or_else(|e| e.into_inner()) = desc.clone();
        }
        Lane::Camera => {
            STATS.active_camera.store(true, Ordering::Relaxed);
            *STATS.src_camera.lock().unwrap_or_else(|e| e.into_inner()) = desc.clone();
        }
    }
    let _ = std::thread::Builder::new()
        .name("video-tx".into())
        .stack_size(512 * 1024)
        .spawn(move || {
            send_loop(peers, cap, stop2, lane, quality, fps);
        });
    log::info(&format!(
        "vídeo: carril {} · compartiendo {desc} a {fps} fps",
        lane.name_es()
    ));
    crate::diag::event(&format!(
        "vídeo: carril {} · compartiendo {desc} a {fps} fps",
        lane.name_es()
    ));
    Ok(ShareCtl { stop, lane })
}

fn describe(t: &ShareTarget) -> String {
    match t {
        ShareTarget::Monitor(i) => format!("monitor {i}"),
        ShareTarget::Window(w) => format!("ventana {w}"),
        ShareTarget::Region { x, y, w, h } => format!("región {x},{y} {w}×{h}"),
        ShareTarget::TestPattern => "patrón de prueba".into(),
        ShareTarget::Camera(_) => "cámara".into(),
    }
}

fn send_video_stop(peers: &Peers, lane: Lane) {
    let stop_pkt = bytes::Bytes::copy_from_slice(&encode_video_stop(lane));
    let conns: Vec<Connection> = {
        let g = peers.lock().unwrap_or_else(|e| e.into_inner());
        g.values().map(|p| p.conn.clone()).collect()
    };
    // Enviar 3 veces rápidas para fiabilidad sobre datagramas QUIC
    for _ in 0..3 {
        for c in &conns {
            let _ = c.send_datagram(stop_pkt.clone());
        }
    }
}

fn send_loop(
    peers: Peers,
    cap: capture::CapSession,
    stop: Arc<AtomicBool>,
    lane: Lane,
    quality: u8,
    fps: u8,
) {
    crate::jitter::boost_net_thread();
    // Saltar 100 IDs al arrancar: nunca choca con la sesión anterior
    let mut frame_id: u16 = NEXT_FRAME_ID.fetch_add(100, Ordering::Relaxed);
    let mut pkt = vec![0u8; VIDEO_FRAG_HDR + VIDEO_FRAG_PAYLOAD];
    let mut sent_t0 = Instant::now();
    let mut sent_n: u64 = 0;
    let mut codec = Codec::new(quality, fps);
    let mut prev_peer_ids: Vec<EndpointId> = Vec::new();
    let mut peer_ids: Vec<EndpointId> = Vec::with_capacity(10);
    let mut conns: Vec<Connection> = Vec::with_capacity(10);
    while !stop.load(Ordering::Relaxed) {
        let Some(mut frame) = cap.recv_timeout(Duration::from_millis(500)) else {
            if cap.ended() {
                stop.store(true, Ordering::Relaxed);
                break;
            }
            continue; // pausa: reintenta hasta stop
        };
        // menos latencia: si el envío va por detrás, solo sale el más nuevo
        while let Some(newer) = cap.try_recv() {
            frame = newer;
        }
        if frame.rgb.is_empty() {
            continue;
        }
        // conexiones actuales (lock corto y sin reservar Vec por frame)
        peer_ids.clear();
        conns.clear();
        {
            let g = peers.lock().unwrap_or_else(|e| e.into_inner());
            for (&id, p) in g.iter() {
                peer_ids.push(id);
                conns.push(p.conn.clone());
            }
        }
        peer_ids.sort();
        if conns.is_empty() {
            prev_peer_ids.clear();
            continue; // nadie: ni se codifica ni se envía
        }
        // Si entra alguien nuevo mientras compartimos, forzar SPS+PPS+IDR
        // para que vea la imagen en <1 s en vez de esperar.
        if !prev_peer_ids.is_empty() && peer_ids.iter().any(|id| !prev_peer_ids.contains(id)) {
            codec.reset_for_keyframe();
        }
        prev_peer_ids.clear();
        prev_peer_ids.extend_from_slice(&peer_ids);
        for unit in codec.encode(&frame) {
            // el número avanza aunque se descarte: así el receptor ve el hueco
            let id = frame_id;
            frame_id = frame_id.wrapping_add(1);
            NEXT_FRAME_ID.store(frame_id.wrapping_add(1), Ordering::Relaxed);
            let frags = fragment(&unit);
            if unit.len() > VIDEO_FRAME_MAX || frags.is_empty() {
                STATS.enc_dropped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let total = frags.len() as u16;
            for (idx, payload) in frags.iter().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let len = write_video_frag(&mut pkt, lane, id, idx as u16, total, payload);
                let bytes = bytes::Bytes::copy_from_slice(&pkt[..len]);
                for c in &conns {
                    match c.send_datagram(bytes.clone()) {
                        Ok(()) => {
                            STATS.tx_frags.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(_) => {
                            STATS.tx_err.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                // ráfagas de 32 KB con 1 ms entre ellas (keyframes rápidos sin saturar UDP)
                if idx % BURST == BURST - 1 && idx + 1 < frags.len() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        sent_n += 1;
        let el = sent_t0.elapsed().as_secs();
        if el >= 5 {
            let f = (sent_n as f64 / el as f64) as u32;
            if lane == Lane::Screen {
                STATS.tx_fps_screen.store(f, Ordering::Relaxed);
            } else {
                STATS.tx_fps_camera.store(f, Ordering::Relaxed);
            }
            sent_t0 = Instant::now();
            sent_n = 0;
        }
    }
    send_video_stop(&peers, lane);
    if lane == Lane::Screen {
        STATS.active_screen.store(false, Ordering::Relaxed);
        STATS.tx_fps_screen.store(0, Ordering::Relaxed);
    } else {
        STATS.active_camera.store(false, Ordering::Relaxed);
        STATS.tx_fps_camera.store(0, Ordering::Relaxed);
    }
    log::info(&format!("vídeo: carril {} detenido", lane.name_es()));
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// helpers de Peer (state.rs define el campo; aquí el acceso tipado)
// ---------------------------------------------------------------------------

/// Carril de vídeo recibido de un participante. El último frame decodificado
/// vive como `Arc<[u8]>` RGB8: cero copias al entregarlo al hilo de UI y
/// liberación inmediata al parar.
pub struct PeerVideoLane {
    pub asm: Asm,
    pub w: u32,
    pub h: u32,
    /// último frame decodificado (RGB8 compartido, 8 bytes al clonar)
    pub rgb: Arc<[u8]>,
    pub frames: u64,
    /// generación: avanza con cada frame guardado (el hilo de UI solo
    /// reconstruye la imagen cuando cambia — 0 trabajo si no hay vídeo)
    pub gen: u64,
    pub last_at: Option<Instant>,
}

fn empty_rgb() -> Arc<[u8]> {
    static EMPTY: OnceLock<Arc<[u8]>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::from(&[][..])).clone()
}

impl Default for PeerVideoLane {
    fn default() -> Self {
        Self {
            asm: Asm::default(),
            w: 0,
            h: 0,
            rgb: empty_rgb(),
            frames: 0,
            gen: 0,
            last_at: None,
        }
    }
}

impl PeerVideoLane {
    fn store(&mut self, w: u32, h: u32, rgb: Arc<[u8]>) {
        self.w = w;
        self.h = h;
        self.rgb = rgb;
        self.frames += 1;
        self.gen += 1;
        self.last_at = Some(Instant::now());
    }

    fn clear(&mut self) {
        self.asm.reset();
        self.w = 0;
        self.h = 0;
        self.rgb = empty_rgb();
        self.frames = 0;
        self.gen += 1;
        self.last_at = None;
    }
}

/// Vídeo y audio de escritorio recibidos de un participante.
#[derive(Default)]
pub struct PeerVideo {
    pub screen: PeerVideoLane,
    pub camera: PeerVideoLane,
    /// §1 receptor: ocultar la cámara de este participante (sin tirarla).
    pub cam_hidden: bool,
}

impl Peer {
    /// Carril de vídeo recibido (0 pantalla · 1 cámara).
    pub fn video_lane_mut(&mut self, lane: Lane) -> &mut PeerVideoLane {
        match lane {
            Lane::Screen => &mut self.video.screen,
            _ => &mut self.video.camera,
        }
    }
}

/// Un frame recibido listo para pintar, extraído bajo un lock CORTO (clona solo
/// el puntero `Arc<[u8]>`: 8 bytes en vez de 6 MB en 1080p).
#[derive(Clone)]
pub struct RxFrame {
    pub id: EndpointId,
    pub lane: Lane,
    pub w: u32,
    pub h: u32,
    pub rgb: Arc<[u8]>,
    pub gen: u64,
    pub name: String,
    pub cam_hidden: bool,
    /// Último frame hace cuánto (para «congelado» en el mosaico futuro).
    #[allow(dead_code)] // reservado: aviso de stream congelado en la UI
    pub last_at: Option<Instant>,
}

/// Extrae los frames RECIBIDOS cuyo `gen` cambió desde la última vez que se
/// preguntó (el hilo de UI pasa su propio registro de generaciones). Lock
/// corto: solo clona punteros `Arc`.
pub fn collect_changed(
    peers: &Peers,
    seen: &mut std::collections::HashMap<(EndpointId, u8), u64>,
) -> Vec<RxFrame> {
    let mut out = Vec::new();
    let g = peers.lock().unwrap_or_else(|e| e.into_inner());
    for (id, p) in g.iter() {
        for (lane, l) in [
            (Lane::Screen, &p.video.screen),
            (Lane::Camera, &p.video.camera),
        ] {
            let key = (*id, lane as u8);
            let entry = seen.entry(key).or_insert(0);
            if l.gen != *entry {
                *entry = l.gen;
                out.push(RxFrame {
                    id: *id,
                    lane,
                    w: l.w,
                    h: l.h,
                    rgb: l.rgb.clone(),
                    gen: l.gen,
                    name: p.name.clone(),
                    cam_hidden: p.video.cam_hidden,
                    last_at: l.last_at,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32, fill: u8) -> CapFrame {
        CapFrame {
            w,
            h,
            rgb: vec![fill; (w * h * 3) as usize],
            t_us: 0,
        }
    }

    #[test]
    fn jpeg_roundtrip_conserva_dimensiones() {
        let f = frame(64, 48, 200);
        let jpeg = encode_jpeg(&f, 80).expect("enc");
        assert!(jpeg.len() < 64 * 48 * 3 / 4, "JPEG debe comprimir plano");
        let back = decode_jpeg(&jpeg).expect("dec");
        assert_eq!((back.w, back.h), (64, 48));
        // plano gris → decodificado cerca del original (JPEG con pérdida)
        let mean: f32 = back.rgb.iter().map(|&v| v as f32).sum::<f32>() / back.rgb.len() as f32;
        assert!((mean - 200.0).abs() < 12.0, "media decodificada {mean}");
    }

    #[test]
    fn fragmentacion_y_reensamblado_completo() {
        let jpeg: Vec<u8> = (0..2500u32).map(|i| (i % 251) as u8).collect();
        let frags = fragment(&jpeg);
        assert!(frags.len() == 3); // 2500 → 1000+1000+500
        let mut asm = Asm::default();
        for (i, f) in frags.iter().enumerate() {
            let out = asm.push(7, i as u16, frags.len() as u16, f);
            if i + 1 == frags.len() {
                assert_eq!(out.expect("último cierra"), jpeg);
            } else {
                assert!(out.is_none());
            }
        }
    }

    #[test]
    fn fragmento_perdido_tira_el_frame_entero() {
        let jpeg: Vec<u8> = (0..900u32).map(|i| (i % 249) as u8).collect();
        let frags = fragment(&jpeg);
        assert_eq!(frags.len(), 1);
        let mut asm = Asm::default();
        // frame 10 con 3 fragmentos, se pierde el del medio
        let a = asm.push(10, 0, 3, &[1u8; 40]);
        assert!(a.is_none());
        let b = asm.push(10, 2, 3, &[2u8; 40]);
        assert!(b.is_none());
        // llega el frame 11: el 10 se descarta contándolo como incompleto
        let before = STATS.rx_incomplete.load(Ordering::Relaxed);
        let c = asm.push(11, 0, 1, &[3u8; 40]);
        assert!(c.is_some());
        assert_eq!(
            STATS.rx_incomplete.load(Ordering::Relaxed),
            before + 1,
            "el frame con hueco debe contarse como tirado"
        );
    }

    #[test]
    fn seq_u16_envolvente_como_la_voz() {
        assert!(seq_lt_u16(0, 1));
        assert!(!seq_lt_u16(1, 1));
        assert!(seq_lt_u16(u16::MAX, 0));
        assert!(!seq_lt_u16(0, u16::MAX - 3));
    }

    #[test]
    fn cabecera_mentirosa_no_rompe_el_ensamblador() {
        let mut asm = Asm::default();
        let a = asm.push(5, 0, 4, &[9u8; 64]);
        assert!(a.is_none());
        // mismo id de frame pero «total» distinto: se ignora
        let b = asm.push(5, 1, 7, &[9u8; 64]);
        assert!(b.is_none());
        // índice fuera de rango: se ignora
        let c = asm.push(5, 9, 4, &[9u8; 64]);
        assert!(c.is_none());
        // el estado sigue siendo el bueno: el frame BUENO llega con otro id
        // (el 5 quedó a medias: al cerrar el 6 el ensamblador tira el 5 y
        // sigue funcionando — eso es «no romper el ensamblador»)
        let jpeg: Vec<u8> = (0..2_500u32).map(|i| i as u8).collect();
        let frags = fragment(&jpeg);
        let mut done = None;
        for (i, f) in frags.iter().enumerate() {
            let out = asm.push(6, i as u16, frags.len() as u16, f);
            if out.is_some() {
                done = out;
            }
        }
        assert_eq!(done.expect("el frame bueno cierra"), jpeg);
    }

    #[test]
    fn patron_de_prueba_por_todo_el_canal_local() {
        // captura sintética → JPEG → fragmentar → reensamblar → decodificar:
        // sin red, verifica TODO el camino de datos (CI/Linux incluido).
        let s = capture::start(ShareTarget::TestPattern, 30, 640, 360).expect("cap");
        let f = s.recv_timeout(Duration::from_millis(600)).expect("frame");
        s.stop();
        let jpeg = encode_jpeg(&f, 75).expect("enc");
        let frags = fragment(&jpeg);
        assert!(!frags.is_empty());
        let mut asm = Asm::default();
        let mut out = None;
        for (i, fr) in frags.iter().enumerate() {
            let o = asm.push(1, i as u16, frags.len() as u16, fr);
            if o.is_some() {
                out = o;
            }
        }
        let back = decode_jpeg(&out.expect("reensamblado")).expect("dec");
        assert_eq!((back.w, back.h), (640, 360));
    }

    #[test]
    fn enc_stats_se_mueven() {
        let n0 = STATS.enc_n.load(Ordering::Relaxed);
        let _ = encode_jpeg(&frame(32, 32, 7), 60);
        assert!(STATS.enc_n.load(Ordering::Relaxed) > n0);
    }

    // ---- Fase 6 · integración y estrés (sin red: CI/Linux incluido) ----

    #[test]
    fn protocolo_completo_paquete_a_paquete_ida_y_vuelta() {
        // captura sintética → JPEG → fragmentos → `write_video_frag` (el
        // paquete EXACTO de la red) → `decode_video_frag` → ensamblador →
        // JPEG cerrado → `decode_jpeg`: el camino real sin usar la red.
        let s = capture::start(ShareTarget::TestPattern, 30, 640, 360).expect("cap");
        let f = s.recv_timeout(Duration::from_millis(600)).expect("frame");
        s.stop();
        let jpeg = encode_jpeg(&f, 75).expect("enc");
        let frags = fragment(&jpeg);
        assert!(!frags.is_empty());
        let mut pkt = vec![0u8; VIDEO_FRAG_HDR + VIDEO_FRAG_PAYLOAD];
        let mut asm = Asm::default();
        let mut cerrados = 0;
        for (i, frag) in frags.iter().enumerate() {
            let n = crate::protocol::write_video_frag(
                &mut pkt,
                Lane::Screen,
                9,
                i as u16,
                frags.len() as u16,
                frag,
            );
            let (lane, frame, idx, total, payload) =
                crate::protocol::decode_video_frag(&pkt[..n]).expect("paquete válido");
            assert_eq!(lane, 0, "el carril pantalla viaja en el byte de tipo");
            assert_eq!(frame, 9);
            assert_eq!(idx as usize, i);
            if let Some(j) = asm.push(frame, idx, total, payload) {
                cerrados += 1;
                assert_eq!(j, jpeg, "reensamblado idéntico al JPEG emitido");
            }
        }
        assert_eq!(cerrados, 1, "el frame debe cerrarse exactamente una vez");
    }

    #[test]
    fn fuzz_datagramas_aleatorios_sin_panic_y_supervivencia() {
        // Basura aleatoria por el decodificador de paquetes y por el
        // ensamblador: nada debe entrar en pánico ni corromper el estado
        // (un frame bueno posterior sigue cerrando).
        let mut seed = 0xC0FFEEu64;
        let mut rnd = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as u32
        };
        let mut asm = Asm::default();
        let mut pkt = vec![0u8; VIDEO_FRAG_HDR + VIDEO_FRAG_PAYLOAD];
        for _ in 0..2000 {
            for b in pkt.iter_mut() {
                *b = rnd() as u8;
            }
            let n = 8 + (rnd() as usize) % (pkt.len() - 8).max(1);
            if let Some((_, frame, idx, total, payload)) =
                crate::protocol::decode_video_frag(&pkt[..n])
            {
                let _ = asm.push(frame, idx, total, payload);
            }
        }
        assert!(
            asm.dropped < 2000,
            "no puede tirar más frames de los que entran"
        );
        // cierra un frame de 1 fragmento para resetear el ensamblador…
        assert!(asm.push(0xFFFF, 0, 1, &[9u8]).is_some());
        // …y el frame bueno de 3 fragmentos debe montarse igual que siempre
        let jpeg: Vec<u8> = (0..2_500u32).map(|i| (i % 251) as u8).collect();
        let frags = fragment(&jpeg);
        let mut done = None;
        for (i, f) in frags.iter().enumerate() {
            let n = crate::protocol::write_video_frag(
                &mut pkt,
                Lane::Camera,
                60_000,
                i as u16,
                frags.len() as u16,
                f,
            );
            let (_, frame, idx, total, payload) =
                crate::protocol::decode_video_frag(&pkt[..n]).expect("legítimo");
            if let Some(j) = asm.push(frame, idx, total, payload) {
                done = Some(j);
            }
        }
        assert_eq!(done.expect("el frame bueno cierra tras el fuzz"), jpeg);
    }

    #[test]
    fn estres_simultaneo_voz_video_y_escritorio_sin_red() {
        // La prueba de integración de la fase 6: las TRES cadenas (voz Opus →
        // jitter, vídeo JPEG → ensamblador, escritorio Opus → jitter propio)
        // corriendo a la vez en tres hilos durante 300 iteraciones. Sin red,
        // ejercita los mismos caminos de datos que la llamada real.
        const N: u32 = 300;
        let h_voz = std::thread::spawn(move || {
            let mut enc =
                rusty_opus::OpusEncoder::new(48_000, 1, rusty_opus::Application::Voip).unwrap();
            let mut jit = crate::jitter::Jitter::default();
            let pcm = [0.05f32; 480];
            let mut opus = [0u8; 1275];
            let mut pkt = [0u8; crate::protocol::AUDIO_PACKET_MAX];
            for seq in 0..N {
                let n = enc.encode(&pcm, 480, &mut opus).unwrap();
                let len = crate::protocol::encode_opus_into(&mut pkt, seq, &opus[..n]);
                let (s, o) = crate::protocol::decode_audio(&pkt[..len]).expect("voz");
                assert_eq!(s, seq);
                jit.push(s, o);
            }
            let buffered = jit.buffered_frames_pub();
            for _ in 0..4800 {
                let _ = jit.pop(); // decodifica sin pánico
            }
            buffered
        });
        let h_video = std::thread::spawn(move || {
            let s = capture::start(ShareTarget::TestPattern, 60, 640, 360).expect("cap");
            let mut pkt = vec![0u8; VIDEO_FRAG_HDR + VIDEO_FRAG_PAYLOAD];
            let mut asm = Asm::default();
            let mut cerrados = 0u32;
            for frame_id in 0..N {
                let f = s.recv_timeout(Duration::from_millis(400)).expect("frame");
                let jpeg = encode_jpeg(&f, 70).expect("enc");
                let frags = fragment(&jpeg);
                for (i, frag) in frags.iter().enumerate() {
                    let n = crate::protocol::write_video_frag(
                        &mut pkt,
                        Lane::Screen,
                        frame_id as u16,
                        i as u16,
                        frags.len() as u16,
                        frag,
                    );
                    let (_, frame, idx, total, payload) =
                        crate::protocol::decode_video_frag(&pkt[..n]).expect("vídeo");
                    if asm.push(frame, idx, total, payload).is_some() {
                        cerrados += 1;
                    }
                }
            }
            s.stop();
            cerrados
        });
        let h_desk = std::thread::spawn(move || {
            let mut enc =
                rusty_opus::OpusEncoder::new(48_000, 1, rusty_opus::Application::Voip).unwrap();
            let mut desk = crate::jitter::Jitter::default();
            let voz = crate::jitter::Jitter::default();
            let pcm = [0.03f32; 480];
            let mut opus = [0u8; 1275];
            let mut pkt = [0u8; crate::protocol::AUDIO_PACKET_MAX];
            for seq in 0..N {
                let n = enc.encode(&pcm, 480, &mut opus).unwrap();
                let len = crate::protocol::encode_desk_into(&mut pkt, seq, &opus[..n]);
                let (s, o) = crate::protocol::decode_desk(&pkt[..len]).expect("desk");
                desk.push(s, o);
                // §5: el jitter del escritorio es un búfer APARTE del de voz
                assert_eq!(voz.buffered_frames_pub(), 0);
            }
            let buffered = desk.buffered_frames_pub();
            desk.mark_end(N - 1);
            for _ in 0..4800 {
                let _ = desk.pop();
            }
            buffered
        });
        let v = h_voz.join().expect("voz");
        let c = h_video.join().expect("vídeo");
        let d = h_desk.join().expect("escritorio");
        assert!(v > 0, "la voz debe quedar en el jitter");
        assert_eq!(c, N, "los 300 frames de vídeo deben cerrarse");
        assert!(d > 0, "el escritorio debe quedar en su jitter");
    }

    #[test]
    fn video_stop_y_reinicio_3x_sin_quedar_en_negro() {
        // Verifica la regresión 5.9: parar y volver a compartir 3 veces seguidas
        // usando `encode_video_stop`/`decode_video_stop` + avance de `frame_id`
        // y reseteo limpio de `Asm`.
        let mut pkt = vec![0u8; VIDEO_FRAG_HDR + VIDEO_FRAG_PAYLOAD];
        let mut asm = Asm::default();
        for round in 0..3u16 {
            let fid = NEXT_FRAME_ID.fetch_add(100, Ordering::Relaxed);
            let jpeg = encode_jpeg(&frame(64, 48, 80 + round as u8 * 40), 75).unwrap();
            let frags = fragment(&jpeg);
            let mut closed = None;
            for (i, fr) in frags.iter().enumerate() {
                let n = crate::protocol::write_video_frag(
                    &mut pkt,
                    Lane::Screen,
                    fid,
                    i as u16,
                    frags.len() as u16,
                    fr,
                );
                let (_, f, idx, total, payload) =
                    crate::protocol::decode_video_frag(&pkt[..n]).unwrap();
                if let Some(j) = asm.push(f, idx, total, payload) {
                    closed = Some(j);
                }
            }
            assert_eq!(closed.expect("frame cierra en cada reinicio"), jpeg);
            let stop_b = encode_video_stop(Lane::Screen);
            assert_eq!(
                crate::protocol::decode_video_stop(&stop_b),
                Some(Lane::Screen)
            );
            asm.reset();
        }
        // Incluso si el frame_id reiniciase a 1 tras reset(), el ensamblador acepta
        let out = asm.push(1, 0, 1, &[0xFF, 0xD8, 0x01]);
        assert!(out.is_some());
    }
}
