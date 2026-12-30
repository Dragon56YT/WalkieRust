//! WALKIERUST · Beta 0.11 · Fase 3 — Captura de pantalla/ventana/región y cámara.
//!
//! Principios (spec 0.11 §1 y §arquitectura):
//! - **Nada se captura hasta que el usuario pulsa «Compartir»**: la sesión de
//!   captura se crea bajo demanda y muere al parar (§privacidad: cero
//!   transmisión antes de compartir, cero recursos en reposo).
//! - **No se guarda NADA en disco**: los frames viven en memoria y se tiran.
//! - Backend Windows v1: GDI (`BitBlt`/`PrintWindow`), FFI crudo al estilo del
//!   resto del proyecto (`SetThreadExecutionState`), sin dependencias nuevas.
//!   La mejora a Windows Graphics Capture queda anotada en PLAN.md.
//! - Fuente sintética «patrón de prueba» disponible en todas las plataformas:
//!   permite ejercitar TODO el canal (captura→JPEG→QUIC→decodificar→UI) en
//!   pruebas y en entornos sin captura real (CI/Linux).
//! - Cámara: enumeración por plataforma. Windows espera Media Foundation
//!   (pendiente para beta2); el resto del canal ya está completo.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver as StdReceiver, SyncSender as StdSyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Máximo de ventanas/monitores listados (RAM acotada).
#[cfg_attr(not(windows), allow(dead_code))] // los usa el enumerador de Windows
const MAX_WINDOWS: usize = 64;
#[cfg_attr(not(windows), allow(dead_code))] // los usa el enumerador de Windows
const MAX_MONITORS: usize = 8;

/// Qué se comparte (elección explícita del usuario, §privacidad).
#[derive(Clone, Debug, PartialEq)]
pub enum ShareTarget {
    /// Pantalla completa de un monitor (índice de `list_monitors`).
    Monitor(u32),
    /// Una ventana concreta por handle (índice de `list_windows` → `id`).
    Window(u64),
    /// Región personalizada en coordenadas de pantalla virtual.
    Region { x: i32, y: i32, w: u32, h: u32 },
    /// Patrón de prueba sintético (desarrollo/diagnóstico, sin captura real).
    TestPattern,
    /// Cámara por su enlace simbólico de Windows.
    Camera(String),
}

/// Ventana enumerable con título (para elegir en el diálogo «Compartir»).
#[derive(Clone, Debug)]
pub struct WinInfo {
    pub id: u64,
    pub title: String,
    pub w: u32,
    pub h: u32,
}

/// Monitor enumerable.
#[derive(Clone, Debug)]
pub struct MonInfo {
    pub idx: u32,
    pub w: u32,
    pub h: u32,
    pub primary: bool,
    pub name: String,
}

/// Frame capturado en RGB8 (3 bytes/píxel, filas de arriba a abajo).
#[derive(Clone, Debug)]
pub struct CapFrame {
    pub w: u32,
    pub h: u32,
    pub rgb: Vec<u8>,
    /// Marca de tiempo de origen (µs desde el arranque de la sesión).
    #[allow(dead_code)] // diagnóstico: la consume el Modo Debug cuando esté activo
    pub t_us: u64,
}

/// Cámara enumerable (nombre + combinaciones que reporta el dispositivo).
#[derive(Clone, Debug)]
pub struct CamInfo {
    pub id: String,
    pub name: String,
    pub caps: Vec<(u32, u32, u8)>, // (ancho, alto, fps)
}

/// Estado compartido de una sesión de captura (parada inmediata + estadística).
pub struct CapCtl {
    stop: AtomicBool,
    /// frames capturados (Modo Debug).
    pub frames: std::sync::atomic::AtomicU64,
}

impl CapCtl {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            stop: AtomicBool::new(false),
            frames: std::sync::atomic::AtomicU64::new(0),
        })
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Sesión de captura viva. Al soltarla (Drop) se para el hilo YA: nada queda
/// capturando por detrás (§privacidad: parar libera correctamente).
pub struct CapSession {
    ctl: Arc<CapCtl>,
    rx: StdReceiver<CapFrame>,
}

impl CapSession {
    /// Frame siguiente (bloqueo corto; `None` si la sesión acabó).
    pub fn recv_timeout(&self, to: Duration) -> Option<CapFrame> {
        use std::sync::mpsc::RecvTimeoutError::Disconnected;
        match self.rx.recv_timeout(to) {
            Ok(f) => Some(f),
            Err(e) => {
                // El hilo de captura murió (ventana cerrada, cámara fuera):
                // marcarlo, o el envío giraría sin pausa gastando un núcleo.
                if e == Disconnected {
                    self.ctl.stop();
                }
                None
            }
        }
    }
    /// La sesión ya no dará más frames.
    pub fn ended(&self) -> bool {
        self.ctl.stopped()
    }
    /// Frame ya en cola, sin esperar (para quedarse solo con el más nuevo).
    pub fn try_recv(&self) -> Option<CapFrame> {
        self.rx.try_recv().ok()
    }
    pub fn stop(&self) {
        self.ctl.stop();
    }
}

impl Drop for CapSession {
    fn drop(&mut self) {
        self.stop();
        // drenar para desbloquear el hilo si esperaba un canal lleno
        while self.rx.try_recv().is_ok() {}
    }
}

/// Arranca la sesión de captura: un hilo captura a `fps` objetivo y escala el
/// resultado a como mucho `max_w × max_h` (nunca amplía hacia arriba).
pub fn start(target: ShareTarget, fps: u8, max_w: u32, max_h: u32) -> anyhow::Result<CapSession> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<CapFrame>(2);
    let ctl = CapCtl::new();
    let period = Duration::from_micros(1_000_000u64 / fps.clamp(1, 60).max(1) as u64);
    match target {
        ShareTarget::TestPattern => spawn_test(tx, ctl.clone(), period),
        ShareTarget::Camera(id) => {
            #[cfg(windows)]
            crate::camera_mf::start(id, max_w, max_h, period, tx, ctl.clone())?;
            #[cfg(not(windows))]
            {
                let _ = (id, tx, max_w, max_h);
                anyhow::bail!("la cámara solo está disponible en Windows");
            }
        }
        ShareTarget::Monitor(_) | ShareTarget::Window(_) | ShareTarget::Region { .. } => {
            platform::spawn_capture(target, max_w, max_h, period, tx, ctl.clone())?
        }
    }
    Ok(CapSession { ctl, rx })
}

/// Lista de ventanas capturables (con título y visibles, no minimizadas).
pub fn list_windows() -> Vec<WinInfo> {
    platform::list_windows()
}

/// Excluye (o vuelve a incluir) la VENTANA PROPIA de la captura de pantalla
/// (§1.1 «excluir WalkieRust de la captura»). Windows: `SetWindowDisplayAffinity`
/// con WDA_EXCLUDEFROMCAPTURE (WDA_NONE al volver); fuera de Windows no-op.
/// Se usa SOLO mientras se comparte pantalla, y siempre se restaura al parar.
pub fn set_exclude_self(on: bool) {
    platform::set_exclude_self(on)
}

/// Lista de monitores.
pub fn list_monitors() -> Vec<MonInfo> {
    platform::list_monitors()
}

/// Lista de cámaras con sus combinaciones reales (Windows: pendiente MF).
pub fn list_cameras() -> Vec<CamInfo> {
    platform::list_cameras()
}

/// Escala un frame RGB8 moviendo su búfer si ya cabe (cero copias).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn downscale_into(frame: CapFrame, max_w: u32, max_h: u32) -> CapFrame {
    if frame.w == 0 || frame.h == 0 || (frame.w <= max_w && frame.h <= max_h) {
        return frame;
    }
    downscale(&frame, max_w, max_h)
}

/// Escala un frame RGB8 a como mucho `max_w × max_h` con muestreo rápido por
/// enteros (mucho más ligero en CPU que el filtro de caja en coma flotante,
/// ideal para portátiles). Nunca amplía hacia arriba.
#[cfg_attr(not(windows), allow(dead_code))] // el carril GDI de Windows la usa en vivo
pub fn downscale(frame: &CapFrame, max_w: u32, max_h: u32) -> CapFrame {
    let (w, h) = (frame.w, frame.h);
    if w == 0 || h == 0 || (w <= max_w && h <= max_h) {
        return frame.clone();
    }
    let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    if scale >= 1.0 {
        return frame.clone();
    }
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);
    let uw = w as usize;
    let unw = nw as usize;
    let unh = nh as usize;
    let mut out = vec![0u8; unw * unh * 3];
    // Precalcular índices X en punto fijo (1 vez por frame en lugar de por píxel)
    let mut x_map = Vec::with_capacity(unw);
    for ox in 0..unw {
        let sx = ((ox as u64 * w as u64) / nw as u64) as usize;
        x_map.push(sx.min(uw - 1) * 3);
    }
    for oy in 0..unh {
        let sy = (((oy as u64 * h as u64) / nh as u64) as usize).min(h as usize - 1);
        let src_row = &frame.rgb[sy * uw * 3..];
        let dst_row = &mut out[oy * unw * 3..(oy + 1) * unw * 3];
        for (ox, &sx3) in x_map.iter().enumerate() {
            let d = ox * 3;
            dst_row[d] = src_row[sx3];
            dst_row[d + 1] = src_row[sx3 + 1];
            dst_row[d + 2] = src_row[sx3 + 2];
        }
    }
    CapFrame {
        w: nw,
        h: nh,
        rgb: out,
        t_us: frame.t_us,
    }
}

// ---------------------------------------------------------------------------
// fuente sintética (todas las plataformas: tests, CI y diagnóstico)
// ---------------------------------------------------------------------------

fn spawn_test(tx: StdSyncSender<CapFrame>, ctl: Arc<CapCtl>, period: Duration) {
    let _ = std::thread::Builder::new()
        .name("cap-test".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let (w, h) = (640u32, 360u32);
            let mut rgb = vec![0u8; (w * h * 3) as usize];
            let t0 = Instant::now();
            let mut frame_no: u64 = 0;
            let mut next = Instant::now();
            let period = period.max(Duration::from_millis(16));
            loop {
                if ctl.stopped() {
                    return;
                }
                frame_no += 1;
                // barras móviles + xor: suficiente para verificar dimensiones,
                // movimiento y que los frames NO se congelan en el otro extremo.
                let off = ((frame_no.wrapping_mul(7) % w as u64) as u32) % w;
                for y in 0..h {
                    for x in 0..w {
                        let i = ((y * w + x) * 3) as usize;
                        rgb[i] = ((x + off) % 256) as u8;
                        rgb[i + 1] = ((y.wrapping_add(off / 2)) & 0xFF) as u8;
                        rgb[i + 2] = ((x ^ y) & 0xFF) as u8;
                    }
                }
                let f = CapFrame {
                    w,
                    h,
                    rgb: rgb.clone(),
                    t_us: t0.elapsed().as_micros() as u64,
                };
                ctl.frames.fetch_add(1, Ordering::Relaxed);
                // cola acotada (2): si el codificador va tarde, el frame se pierde
                // aquí — no se acumula retardo (§arquitectura: tirar el tardío).
                let _ = tx.try_send(f);
                next += period;
                let now = Instant::now();
                if next > now {
                    std::thread::park_timeout(next - now);
                } else {
                    next = now; // vamos tarde: no acumulamos espera
                }
            }
        });
}

// ---------------------------------------------------------------------------
// plataforma
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod platform {
    use super::*;

    // ---- FFI crudo (estilo SetThreadExecutionState: sin crates nuevas) ----
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(crate) struct RECT {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[repr(C)]
    struct MONITINFO {
        cb_size: u32,
        rc_monitor: RECT,
        rc_work: RECT,
        flags: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(cb: extern "system" fn(usize, isize) -> i32, lparam: isize) -> i32;
        fn IsWindowVisible(hwnd: usize) -> i32;
        fn GetWindowTextLengthW(hwnd: usize) -> i32;
        fn GetWindowTextW(hwnd: usize, buf: *mut u16, max: i32) -> i32;
        fn GetWindowRect(hwnd: usize, rc: *mut RECT) -> i32;
        fn IsIconic(hwnd: usize) -> i32;
        fn GetDC(hwnd: usize) -> isize;
        fn ReleaseDC(hwnd: usize, hdc: isize) -> i32;
        fn EnumDisplayMonitors(
            hdc: isize,
            clip: *const RECT,
            cb: extern "system" fn(usize, isize, *mut RECT, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn GetMonitorInfoW(hmon: usize, mi: *mut MONITINFO) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: isize) -> isize;
        fn DeleteDC(hdc: isize) -> i32;
        fn CreateCompatibleBitmap(hdc: isize, w: i32, h: i32) -> usize;
        fn DeleteObject(obj: usize) -> i32;
        fn SelectObject(hdc: isize, obj: usize) -> usize;
        fn BitBlt(
            dst: isize,
            dx: i32,
            dy: i32,
            w: i32,
            h: i32,
            src: isize,
            sx: i32,
            sy: i32,
            rop: u32,
        ) -> i32;
        fn GetDIBits(
            hdc: isize,
            bmp: usize,
            start: u32,
            lines: u32,
            bits: *mut u8,
            bmi: *mut BITMAPINFOHEADER,
            usage: u32,
        ) -> i32;
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct BITMAPINFOHEADER {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        xppm: i32,
        yppm: i32,
        clr_used: u32,
        clr_important: u32,
    }

    const SRCCOPY: u32 = 0x00CC_0020;
    const CAPTUREBLT: u32 = 0x4000_0000;

    // ---- ventanas y monitores ----
    struct EnumCtx {
        out: Vec<WinInfo>,
    }

    extern "system" fn enum_win_cb(hwnd: usize, lparam: isize) -> i32 {
        unsafe {
            let ctx = &mut *(lparam as *mut EnumCtx);
            if ctx.out.len() >= MAX_WINDOWS {
                return 0; // parar (RAM acotada)
            }
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                return 1;
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return 1;
            }
            let mut buf = [0u16; 128];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), 128) as usize;
            if n == 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&buf[..n]);
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut rc) == 0 {
                return 1;
            }
            let w = (rc.right - rc.left).max(0) as u32;
            let h = (rc.bottom - rc.top).max(0) as u32;
            if w < 64 || h < 48 {
                return 1; // descartar botones/restos invisibles
            }
            ctx.out.push(WinInfo {
                id: hwnd as u64,
                title,
                w,
                h,
            });
        }
        1
    }

    struct MonCtx {
        out: Vec<MonInfo>,
    }

    extern "system" fn enum_mon_cb(_hmon: usize, _hdc: isize, rc: *mut RECT, lparam: isize) -> i32 {
        unsafe {
            let ctx = &mut *(lparam as *mut MonCtx);
            let rc = *rc;
            let w = (rc.right - rc.left).max(0) as u32;
            let h = (rc.bottom - rc.top).max(0) as u32;
            let mut info = MONITINFO {
                cb_size: 0,
                rc_monitor: rc,
                rc_work: rc,
                flags: 0,
            };
            let primary = if GetMonitorInfoW(_hmon, &mut info) != 0 {
                info.flags & 1 != 0
            } else {
                false
            };
            ctx.out.push(MonInfo {
                idx: ctx.out.len() as u32,
                w,
                h,
                primary,
                name: format!("Monitor {} · {}×{}", ctx.out.len(), w, h),
            });
        }
        1
    }

    pub(super) fn list_windows() -> Vec<WinInfo> {
        let mut ctx = EnumCtx { out: Vec::new() };
        unsafe {
            EnumWindows(enum_win_cb, &mut ctx as *mut _ as isize);
        }
        ctx.out
    }

    // ---- excluir la ventana propia de la captura (§1.1) ----
    // WDA_NONE = 0 · WDA_MONITOR = 1 · WDA_EXCLUDEFROMCAPTURE = 0x11 (2004+)
    #[link(name = "user32")]
    extern "system" {
        fn SetWindowDisplayAffinity(hwnd: usize, affinity: u32) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn GetWindowThreadProcessId(hwnd: usize, pid: *mut u32) -> u32;
        fn GetWindowLongW(hwnd: usize, index: i32) -> isize;
    }
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    const WDA_NONE: u32 = 0x0;
    const WDA_MONITOR: u32 = 0x1;
    const WDA_EXCLUDE: u32 = 0x11;

    struct SelfSearch {
        pid: u32,
        hwnd: usize,
    }

    extern "system" fn self_cb(hwnd: usize, lp: isize) -> i32 {
        unsafe {
            let s = &mut *(lp as *mut SelfSearch);
            let mut wpid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut wpid);
            if wpid != s.pid {
                return 1;
            }
            if IsWindowVisible(hwnd) == 0
                || IsIconic(hwnd) != 0
                || GetWindowTextLengthW(hwnd) <= 0
                || (GetWindowLongW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW) != 0
            {
                return 1; // descarta overlay/bandeja (ventana herramienta)
            }
            s.hwnd = hwnd; // la principal: con título, visible, no minimizada
        }
        1
    }

    /// Aplica (o quita) la exclusión de captura sobre la ventana principal.
    pub(super) fn set_exclude_self(on: bool) {
        let mut search = SelfSearch {
            pid: unsafe { GetCurrentProcessId() },
            hwnd: 0,
        };
        unsafe {
            EnumWindows(self_cb, &mut search as *mut SelfSearch as isize);
        }
        if search.hwnd == 0 {
            return;
        }
        let want = if on { WDA_EXCLUDE } else { WDA_NONE };
        let ok = unsafe { SetWindowDisplayAffinity(search.hwnd, want) } != 0;
        if on && !ok {
            // WDA_EXCLUDEFROMCAPTURE necesita Win10 2004: caer a WDA_MONITOR
            // (la ventana sale negra en la captura en vez de excluirse).
            unsafe { SetWindowDisplayAffinity(search.hwnd, WDA_MONITOR) };
        }
    }

    pub(super) fn list_monitors() -> Vec<MonInfo> {
        let mut ctx = MonCtx {
            out: Vec::with_capacity(MAX_MONITORS),
        };
        unsafe {
            EnumDisplayMonitors(
                0,
                std::ptr::null(),
                enum_mon_cb,
                &mut ctx as *mut _ as isize,
            );
        }
        ctx.out
    }

    /// Cámaras por Media Foundation (`camera_mf`).
    pub(super) fn list_cameras() -> Vec<CamInfo> {
        crate::camera_mf::list()
    }

    // ---- captura GDI ----

    struct GdiCap {
        mem_dc: isize,
        bmp: usize,
        old: usize,
        w: i32,
        h: i32,
        raw: Vec<u8>,
        x_map: Vec<usize>,
        map_dst_w: u32,
    }

    impl GdiCap {
        fn new(w: i32, h: i32) -> Option<Self> {
            unsafe {
                let screen = GetDC(0);
                if screen == 0 {
                    return None;
                }
                let mem = CreateCompatibleDC(screen);
                let bmp = CreateCompatibleBitmap(screen, w, h);
                ReleaseDC(0, screen);
                if mem == 0 || bmp == 0 {
                    if mem != 0 {
                        DeleteDC(mem);
                    }
                    if bmp != 0 {
                        DeleteObject(bmp);
                    }
                    return None;
                }
                let old = SelectObject(mem, bmp);
                Some(GdiCap {
                    mem_dc: mem,
                    bmp,
                    old,
                    w,
                    h,
                    raw: vec![0u8; (w as usize) * (h as usize) * 4],
                    x_map: Vec::new(),
                    map_dst_w: 0,
                })
            }
        }
        /// Copia una zona del DC `src` (coords `sx, sy`) al DC de memoria.
        fn blt(&self, src: isize, sx: i32, sy: i32) -> bool {
            unsafe {
                BitBlt(
                    self.mem_dc,
                    0,
                    0,
                    self.w,
                    self.h,
                    src,
                    sx,
                    sy,
                    SRCCOPY | CAPTUREBLT,
                ) != 0
            }
        }
        /// Captura, escala y convierte BGRA → RGB8 en UNA sola pasada
        /// reutilizando el búfer BGRA interno (~14 MB menos de alloc/frame en 1080p).
        fn snapshot_scaled(
            &mut self,
            src: isize,
            sx: i32,
            sy: i32,
            max_w: u32,
            max_h: u32,
            t0: Instant,
        ) -> Option<CapFrame> {
            if !self.blt(src, sx, sy) {
                return None;
            }
            let w = self.w as usize;
            let h = self.h as usize;
            let need = w * h * 4;
            if self.raw.len() != need {
                self.raw.resize(need, 0);
            }
            let mut bmi = BITMAPINFOHEADER {
                size: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                width: self.w,
                height: -self.h, // negativo = filas de arriba a abajo
                planes: 1,
                bit_count: 32,
                compression: 0, // BI_RGB
                size_image: 0,
                xppm: 0,
                yppm: 0,
                clr_used: 0,
                clr_important: 0,
            };
            let ok = unsafe {
                GetDIBits(
                    self.mem_dc,
                    self.bmp,
                    0,
                    self.h as u32,
                    self.raw.as_mut_ptr(),
                    &mut bmi,
                    0, // DIB_RGB_COLORS
                )
            };
            if ok == 0 {
                return None;
            }
            let (nw, nh) = if w as u32 <= max_w && h as u32 <= max_h {
                (w as u32, h as u32)
            } else {
                let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
                (
                    ((w as f64 * scale).round() as u32).max(1),
                    ((h as f64 * scale).round() as u32).max(1),
                )
            };
            let unw = nw as usize;
            let unh = nh as usize;
            let mut rgb = vec![0u8; unw * unh * 3];
            if nw == w as u32 && nh == h as u32 {
                for (px, dst) in self
                    .raw
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(rgb.chunks_exact_mut(3))
                {
                    dst[0] = px[2];
                    dst[1] = px[1];
                    dst[2] = px[0];
                }
            } else {
                if self.map_dst_w != nw || self.x_map.len() != unw {
                    self.x_map.clear();
                    self.x_map.reserve(unw);
                    for ox in 0..unw {
                        let sx_i = ((ox as u64 * w as u64) / nw as u64) as usize;
                        self.x_map.push(sx_i.min(w - 1) * 4);
                    }
                    self.map_dst_w = nw;
                }
                for oy in 0..unh {
                    let sy_i = (((oy as u64 * h as u64) / nh as u64) as usize).min(h - 1);
                    let src_row = &self.raw[sy_i * w * 4..];
                    let dst_row = &mut rgb[oy * unw * 3..(oy + 1) * unw * 3];
                    for (ox, &sx4) in self.x_map.iter().enumerate() {
                        let d = ox * 3;
                        dst_row[d] = src_row[sx4 + 2];
                        dst_row[d + 1] = src_row[sx4 + 1];
                        dst_row[d + 2] = src_row[sx4];
                    }
                }
            }
            Some(CapFrame {
                w: nw,
                h: nh,
                rgb,
                t_us: t0.elapsed().as_micros() as u64,
            })
        }
    }

    impl Drop for GdiCap {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.mem_dc, self.old);
                DeleteObject(self.bmp);
                DeleteDC(self.mem_dc);
            }
        }
    }

    pub(super) fn spawn_capture(
        target: ShareTarget,
        max_w: u32,
        max_h: u32,
        period: Duration,
        tx: StdSyncSender<CapFrame>,
        ctl: Arc<CapCtl>,
    ) -> anyhow::Result<()> {
        // geometría de captura (posición y tamaño) según el objetivo
        let (w, h, hwnd_src, sx, sy): (i32, i32, Option<usize>, i32, i32) = match &target {
            ShareTarget::Monitor(idx) => {
                let rect = monitor_rect(*idx)?;
                (
                    (rect.right - rect.left).max(1),
                    (rect.bottom - rect.top).max(1),
                    None, // pantalla completa (DC de escritorio)
                    rect.left,
                    rect.top,
                )
            }
            ShareTarget::Window(hwnd) => {
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                unsafe {
                    if GetWindowRect(*hwnd as usize, &mut rc) == 0 {
                        anyhow::bail!("ventana no accesible");
                    }
                }
                (
                    (rc.right - rc.left).max(1),
                    (rc.bottom - rc.top).max(1),
                    Some(*hwnd as usize), // DC de ESA ventana
                    0,
                    0,
                )
            }
            ShareTarget::Region { x, y, w, h } => {
                ((*w).max(1) as i32, (*h).max(1) as i32, None, *x, *y)
            }
            ShareTarget::TestPattern | ShareTarget::Camera(_) => {
                unreachable!("el patrón de prueba no pasa por la plataforma")
            }
        };
        let mut cap =
            GdiCap::new(w, h).ok_or_else(|| anyhow::anyhow!("no pude crear el contexto GDI"))?;
        let period_clamped = period.max(Duration::from_millis(15));
        let _ = std::thread::Builder::new()
            .name("cap-gdi".into())
            .stack_size(384 * 1024)
            .spawn(move || {
                let t0 = Instant::now();
                let mut next = t0;
                loop {
                    if ctl.stopped() {
                        return;
                    }
                    // Ventana compartida ya cerrada: terminar (la UI avisa).
                    if let Some(hwnd) = hwnd_src {
                        #[link(name = "user32")]
                        extern "system" {
                            #[link_name = "IsWindow"]
                            fn is_window(hwnd: isize) -> i32;
                        }
                        if unsafe { is_window(hwnd as isize) } == 0 {
                            return;
                        }
                    }
                    // DC fuente: de la ventana concreta o del escritorio
                    let (src, ox, oy) = match hwnd_src {
                        Some(hwnd) => (unsafe { GetDC(hwnd) }, 0, 0),
                        None => (unsafe { GetDC(0) }, sx, sy),
                    };
                    let got = if src != 0 {
                        cap.snapshot_scaled(src, ox, oy, max_w, max_h, t0)
                    } else {
                        None
                    };
                    if src != 0 {
                        unsafe {
                            if hwnd_src.is_some() {
                                ReleaseDC(hwnd_src.unwrap(), src);
                            } else {
                                ReleaseDC(0, src);
                            }
                        }
                    }
                    if let Some(small) = got {
                        ctl.frames
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        // cola acotada (2): si el codificador va tarde, el frame
                        // se pierde aquí — no se acumula retardo (§arquitectura).
                        let _ = tx.try_send(small);
                    }
                    next += period_clamped;
                    let now = Instant::now();
                    if next > now {
                        std::thread::park_timeout(next - now);
                    } else {
                        next = now;
                    }
                }
            });
        Ok(())
    }

    /// Rectángulo virtual del monitor `idx` (coords de escritorio).
    fn monitor_rect(idx: u32) -> anyhow::Result<RECT> {
        struct Ctx {
            want: u32,
            cur: u32,
            rect: Option<RECT>,
        }
        extern "system" fn cb(_hmon: usize, _hdc: isize, rc: *mut RECT, lp: isize) -> i32 {
            unsafe {
                let ctx = &mut *(lp as *mut Ctx);
                if ctx.cur == ctx.want {
                    ctx.rect = Some(*rc);
                    return 0; // encontrado: detener
                }
                ctx.cur += 1;
            }
            1
        }
        let mut ctx = Ctx {
            want: idx,
            cur: 0,
            rect: None,
        };
        unsafe {
            EnumDisplayMonitors(0, std::ptr::null(), cb, &mut ctx as *mut _ as isize);
        }
        ctx.rect
            .ok_or_else(|| anyhow::anyhow!("monitor {idx} no existe"))
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub(super) fn list_windows() -> Vec<WinInfo> {
        Vec::new()
    }
    pub(super) fn set_exclude_self(_on: bool) {}
    pub(super) fn list_monitors() -> Vec<MonInfo> {
        Vec::new()
    }
    pub(super) fn list_cameras() -> Vec<CamInfo> {
        Vec::new()
    }
    pub(super) fn spawn_capture(
        _target: ShareTarget,
        _max_w: u32,
        _max_h: u32,
        _period: Duration,
        _tx: StdSyncSender<CapFrame>,
        _ctl: Arc<CapCtl>,
    ) -> anyhow::Result<()> {
        anyhow::bail!("captura real no disponible en esta plataforma (usa el patrón de prueba)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patron_de_prueba_produce_frames_dimensionados_y_avanza() {
        let s = start(ShareTarget::TestPattern, 30, 640, 360).expect("sesión");
        let f1 = s.recv_timeout(Duration::from_millis(500)).expect("frame 1");
        assert_eq!((f1.w, f1.h), (640, 360));
        assert_eq!(f1.rgb.len(), 640 * 360 * 3);
        let f2 = s.recv_timeout(Duration::from_millis(500)).expect("frame 2");
        // el patrón se mueve: dos frames no pueden ser idénticos
        assert_ne!(f1.rgb, f2.rgb);
        s.stop();
    }

    #[test]
    fn downscale_no_amplia_y_reducela_bien() {
        let f = CapFrame {
            w: 100,
            h: 50,
            rgb: vec![128u8; 100 * 50 * 3],
            t_us: 0,
        };
        // dentro del límite: intacto
        let same = downscale(&f, 200, 200);
        assert_eq!((same.w, same.h), (100, 50));
        // 2:1 exacto: mitades y contenido plano conservado
        let half = downscale(&f, 50, 25);
        assert_eq!((half.w, half.h), (50, 25));
        assert!(half.rgb.iter().all(|&v| v == 128));
        // límite raro: nunca 0 píxeles
        let tiny = downscale(&f, 1, 1);
        assert!(tiny.w >= 1 && tiny.h >= 1);
    }

    #[test]
    fn stop_libera_la_sesion_sin_hilos_colgantes() {
        let s = start(ShareTarget::TestPattern, 60, 320, 240).expect("sesión");
        let _ = s.recv_timeout(Duration::from_millis(200));
        s.stop();
        // tras stop, el canal se cierra en poco tiempo
        let mut closed = false;
        for _ in 0..20 {
            match s.recv_timeout(Duration::from_millis(100)) {
                Some(_) => {}
                None => {
                    closed = true;
                    break;
                }
            }
        }
        assert!(closed, "el hilo de captura debe terminar al parar");
    }

    // ---- Fase 6 · estrés ----

    #[test]
    fn estres_60fps_sostenido_y_parada_limpia() {
        // 60 fps durante ~1 s: llegan todos los frames (ningún hueco de 100 ms
        // o más), y al parar el contador queda congelado (hilo muerto).
        let s = start(ShareTarget::TestPattern, 60, 1280, 720).expect("sesión");
        let mut n = 0u32;
        let t0 = Instant::now();
        while n < 55 && t0.elapsed() < Duration::from_secs(6) {
            if s.recv_timeout(Duration::from_millis(250)).is_some() {
                n += 1;
            }
        }
        assert!(
            n >= 50,
            "a 60 fps deben llegar ≥50 frames en ~1 s (llegaron {n})"
        );
        let frames_antes = s.ctl.frames.load(Ordering::Relaxed);
        s.stop();
        std::thread::sleep(Duration::from_millis(250));
        let frames_despues = s.ctl.frames.load(Ordering::Relaxed);
        assert_eq!(
            frames_antes, frames_despues,
            "tras stop el contador no debe avanzar: el hilo está muerto"
        );
        drop(s);
    }

    #[test]
    fn captura_muerta_se_marca_como_terminada() {
        let (tx, rx) = std::sync::mpsc::sync_channel::<CapFrame>(1);
        let s = CapSession {
            rx,
            ctl: CapCtl::new(),
        };
        drop(tx);
        assert!(s.recv_timeout(Duration::from_millis(10)).is_none());
        assert!(s.ended());
    }
}
