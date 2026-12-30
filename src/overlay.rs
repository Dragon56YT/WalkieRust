//! Overlay nativo ultra-ligero sobre el juego (Win32 GDI + layered click-through).
//! - **0 dependencias nuevas, 0 GPU, 0 FPS de impacto**.
//! - No roba el foco ni los clics (`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`).
//! - Se oculta por completo fuera de llamada o cuando está desactivado.
//! - Solo repinta cuando cambia quién habla, tu estado de micro o el ping.
//! - Configurable (Beta 6 QoL): esquina, opacidad, tamaño, monitor y contenido.

#[derive(Clone, Default, PartialEq, Eq)]
pub struct OverlayState {
    pub visible: bool,
    pub ping_txt: String,
    pub muted: bool,
    pub deafened: bool,
    pub rows: Vec<(String, bool)>, // (nombre, hablando)
}

/// Configuración del overlay (Beta 6 QoL). Se guarda en `amigos.json`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OverlayCfg {
    pub corner: u8,  // 0 sup-izq, 1 sup-der, 2 inf-izq, 3 inf-der
    pub alpha: u8,   // 0..255 (opacidad de la ventanita)
    pub scale: u8,   // 0 pequeño, 1 normal, 2 grande
    pub monitor: u8, // 0 primario, 1 secundario (si existe; si no, primario)
    pub show_ping: bool,
    pub show_names: bool,
}

impl Default for OverlayCfg {
    fn default() -> Self {
        Self {
            corner: 0,
            alpha: 232,
            scale: 1,
            monitor: 0,
            show_ping: true,
            show_names: true,
        }
    }
}

impl OverlayCfg {
    /// Se construye desde los ajustes guardados (`Stored.ov_*`).
    pub fn from_settings(
        corner: u8,
        alpha: u8,
        scale: u8,
        monitor: u8,
        ping: bool,
        names: bool,
    ) -> Self {
        Self {
            corner: corner.min(3),
            alpha: alpha.clamp(40, 255),
            scale: scale.min(2),
            monitor: monitor.min(1),
            show_ping: ping,
            show_names: names,
        }
    }
}

/// Escala visual según el ajuste de tamaño (0.8× / 1× / 1.25×).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn overlay_scale_f(scale: u8) -> f32 {
    match scale {
        0 => 0.8,
        2 => 1.25,
        _ => 1.0,
    }
}

/// Tamaño del overlay: (ancho, alto, alto de fila). El alto depende de cuánta
/// gente caben (máx. 8 filas + 240 px de tope).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn overlay_size(scale: u8, n_rows: usize) -> (i32, i32, i32) {
    let f = overlay_scale_f(scale);
    let w = (224.0 * f).round() as i32;
    let row = (22.0 * f).round() as i32;
    let h = (32.0 + n_rows.max(1) as f32 * row as f32 + 8.0).round() as i32;
    (w, h.min(240), row)
}

/// Posición de la esquina elegida dentro del monitor dado (`x, y, w, h`).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn overlay_position(mon: (i32, i32, i32, i32), corner: u8, w: i32, h: i32) -> (i32, i32) {
    let m = 16i32;
    let (mx, my, mw, mh) = mon;
    let x = if corner == 1 || corner == 3 {
        mx + mw - w - m
    } else {
        mx + m
    };
    let y = if corner >= 2 { my + mh - h - m } else { my + m };
    (x, y)
}

#[cfg(windows)]
use std::sync::{Arc, Condvar, Mutex};

#[cfg(windows)]
static OV_SLOT: once_cell_lite::Slot<Arc<OverlayShared>> = once_cell_lite::Slot::new();

#[cfg(windows)]
pub struct OverlayShared {
    pub state: Mutex<(OverlayState, OverlayCfg)>,
    pub cv: Condvar,
}

#[cfg(windows)]
mod once_cell_lite {
    use std::sync::OnceLock;
    pub struct Slot<T>(OnceLock<T>);
    impl<T> Slot<T> {
        pub const fn new() -> Self {
            Self(OnceLock::new())
        }
        pub fn get_or_init(&self, f: impl FnOnce() -> T) -> &T {
            self.0.get_or_init(f)
        }
        pub fn get(&self) -> Option<&T> {
            self.0.get()
        }
    }
}

pub fn start() {
    #[cfg(windows)]
    {
        let shared = OV_SLOT
            .get_or_init(|| {
                Arc::new(OverlayShared {
                    state: Mutex::new((OverlayState::default(), OverlayCfg::default())),
                    cv: Condvar::new(),
                })
            })
            .clone();
        let _ = std::thread::Builder::new()
            .name("overlay".into())
            .stack_size(512 * 1024)
            .spawn(move || win::run_overlay(shared));
    }
}

/// Cambia el estado (quién habla, ping, micro) si hay diferencia.
pub fn update(next: OverlayState) {
    #[cfg(windows)]
    if let Some(shared) = OV_SLOT.get() {
        let mut g = shared.state.lock().unwrap();
        if g.0 != next {
            g.0 = next;
            shared.cv.notify_one();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = next;
    }
}

/// Cambia la configuración (esquina, opacidad, tamaño, monitor, contenido).
pub fn set_cfg(cfg: OverlayCfg) {
    #[cfg(windows)]
    if let Some(shared) = OV_SLOT.get() {
        let mut g = shared.state.lock().unwrap();
        if g.1 != cfg {
            g.1 = cfg;
            shared.cv.notify_one();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = cfg;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_size_scales_rows_and_caps_height() {
        // normal: 224 de ancho, fila 22, con 3 filas ≈ 106 de alto
        let (w, h, row) = overlay_size(1, 3);
        assert_eq!(w, 224);
        assert_eq!(row, 22);
        assert_eq!(h, 32 + 3 * 22 + 8);
        // pequeño y grande escalan ancho y fila
        let (w0, _, row0) = overlay_size(0, 1);
        let (w2, _, row2) = overlay_size(2, 1);
        assert!(w0 < w && w < w2, "{w0} < {w} < {w2}");
        assert!(row0 < row && row < row2);
        // con 0 filas cuenta 1 (mínimo razonable) y el alto se tope a 240
        let (_, h_max, _) = overlay_size(1, 40);
        assert_eq!(h_max, 240);
    }

    #[test]
    fn overlay_position_respects_corner() {
        let mon = (0, 0, 1920, 1080);
        let w = 224;
        let h = 106;
        // sup-izq
        assert_eq!(overlay_position(mon, 0, w, h), (16, 16));
        // sup-der: pegado a la derecha
        let (x, y) = overlay_position(mon, 1, w, h);
        assert_eq!((x, y), (1920 - w - 16, 16));
        // inf-izq
        let (x, y) = overlay_position(mon, 2, w, h);
        assert_eq!((x, y), (16, 1080 - h - 16));
        // inf-der
        let (x, y) = overlay_position(mon, 3, w, h);
        assert_eq!((x, y), (1920 - w - 16, 1080 - h - 16));
        // con monitor desplazado (secundario a la derecha del primario)
        let mon2 = (1920, 0, 1280, 720);
        let (x, y) = overlay_position(mon2, 3, w, h);
        assert_eq!((x, y), (1920 + 1280 - w - 16, 720 - h - 16));
    }

    #[test]
    fn overlay_cfg_from_settings_clamps() {
        let c = OverlayCfg::from_settings(9, 10, 9, 5, false, true);
        assert_eq!(c.corner, 3);
        assert_eq!(c.alpha, 40, "la opacidad mínima es 40");
        assert_eq!(c.scale, 2);
        assert_eq!(c.monitor, 1);
        assert!(!c.show_ping);
        assert!(c.show_names);
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::time::Duration;

    const WS_POPUP: u32 = 0x8000_0000;
    const WS_EX_LAYERED: u32 = 0x0008_0000;
    const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
    const WS_EX_TOPMOST: u32 = 0x0000_0008;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

    const LWA_ALPHA: u32 = 0x02;
    const SW_HIDE: i32 = 0;
    const SW_SHOWNOACTIVATE: i32 = 4;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_NOZORDER: u32 = 0x0004;
    const TRANSPARENT_BK: i32 = 1;
    const PS_SOLID: i32 = 0;
    const FW_BOLD: i32 = 700;
    const DEFAULT_CHARSET: u32 = 1;
    const CLEARTYPE_QUALITY: u32 = 5;

    const PM_REMOVE: u32 = 0x0001;
    const WM_PAINT: u32 = 0x000F;

    const SPI_GETWORKAREA: u32 = 0x0030;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct PaintStruct {
        hdc: isize,
        f_erase: i32,
        rc_paint: Rect,
        f_restore: i32,
        f_inc_update: i32,
        rgb_reserved: [u8; 32],
    }

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: isize,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
    }

    #[repr(C)]
    struct WndClassW {
        style: u32,
        lpfn_wnd_proc: extern "system" fn(isize, u32, usize, isize) -> isize,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: isize,
        h_icon: isize,
        h_cursor: isize,
        hbr_background: isize,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
    }

    #[repr(C)]
    struct MonitorInfoW {
        cb_size: u32,
        rc_monitor: Rect,
        rc_work: Rect,
        dw_flags: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(wc: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            cls: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: isize,
            menu: isize,
            inst: isize,
            param: *mut c_void,
        ) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, w: usize, l: isize) -> isize;
        fn PeekMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn SetLayeredWindowAttributes(hwnd: isize, key: u32, alpha: u8, flags: u32) -> i32;
        fn InvalidateRect(hwnd: isize, rect: *const Rect, erase: i32) -> i32;
        fn BeginPaint(hwnd: isize, ps: *mut PaintStruct) -> isize;
        fn EndPaint(hwnd: isize, ps: *const PaintStruct) -> i32;
        fn DrawTextW(hdc: isize, text: *const u16, count: i32, rect: *mut Rect, fmt: u32) -> i32;
        fn SystemParametersInfoW(action: u32, param: u32, pv: *mut c_void, winini: u32) -> i32;
        fn EnumDisplayMonitors(
            hdc: isize,
            clip: *const Rect,
            cb: extern "system" fn(isize, isize, *mut Rect, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn GetMonitorInfoW(hmonitor: isize, lpmi: *mut MonitorInfoW) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateSolidBrush(color: u32) -> isize;
        fn CreatePen(style: i32, width: i32, color: u32) -> isize;
        fn SelectObject(hdc: isize, obj: isize) -> isize;
        fn DeleteObject(obj: isize) -> i32;
        fn RoundRect(hdc: isize, l: i32, t: i32, r: i32, b: i32, rw: i32, rh: i32) -> i32;
        fn Ellipse(hdc: isize, l: i32, t: i32, r: i32, b: i32) -> i32;
        fn SetBkMode(hdc: isize, mode: i32) -> i32;
        fn SetTextColor(hdc: isize, color: u32) -> u32;
        fn CreateFontW(
            h: i32,
            w: i32,
            esc: i32,
            ori: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strike: u32,
            charset: u32,
            out_prec: u32,
            clip_prec: u32,
            quality: u32,
            pitch: u32,
            face: *const u16,
        ) -> isize;
    }

    fn rgb(r: u8, g: u8, b: u8) -> u32 {
        (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
    }

    fn utf16(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn utf16z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Área de trabajo del monitor elegido: primario (con `SystemParametersInfoW`)
    /// o el primero que NO sea el primario si piden el secundario.
    fn monitor_work_area(monitor: u8) -> (i32, i32, i32, i32) {
        let mut primary = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                &mut primary as *mut Rect as *mut c_void,
                0,
            );
        }
        if monitor != 1 {
            return (
                primary.left,
                primary.top,
                primary.right - primary.left,
                primary.bottom - primary.top,
            );
        }
        // Buscar un monitor que NO sea el primario (contiene el origen 0,0).
        struct Ctx {
            other: Option<(i32, i32, i32, i32)>,
        }
        extern "system" fn mon_cb(hmon: isize, _dc: isize, _rc: *mut Rect, lp: isize) -> i32 {
            let ctx = unsafe { &mut *(lp as *mut Ctx) };
            let mut mi = MonitorInfoW {
                cb_size: std::mem::size_of::<MonitorInfoW>() as u32,
                rc_monitor: Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                rc_work: Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                dw_flags: 0,
            };
            if unsafe { GetMonitorInfoW(hmon, &mut mi) } == 0 {
                return 1;
            }
            const MONITORINFOF_PRIMARY: u32 = 1;
            let is_primary = (mi.dw_flags & MONITORINFOF_PRIMARY) != 0;
            if !is_primary && ctx.other.is_none() {
                let w = mi.rc_work;
                ctx.other = Some((w.left, w.top, w.right - w.left, w.bottom - w.top));
            }
            1 // seguir
        }
        let mut ctx = Ctx { other: None };
        unsafe {
            EnumDisplayMonitors(0, null(), mon_cb, &mut ctx as *mut Ctx as isize);
        }
        match ctx.other {
            Some(r) => r,
            None => (
                primary.left,
                primary.top,
                primary.right - primary.left,
                primary.bottom - primary.top,
            ),
        }
    }

    thread_local! {
        static CUR_STATE: std::cell::RefCell<OverlayState> = std::cell::RefCell::new(OverlayState::default());
        static CUR_CFG: std::cell::RefCell<OverlayCfg> = std::cell::RefCell::new(OverlayCfg::default());
    }

    extern "system" fn wnd_proc(hwnd: isize, msg: u32, w: usize, l: isize) -> isize {
        if msg == WM_PAINT {
            CUR_STATE.with(|cell_st| {
                CUR_CFG.with(|cell_cfg| {
                    let st = cell_st.borrow();
                    let cfg = cell_cfg.borrow();
                    let mut ps = PaintStruct {
                        hdc: 0,
                        f_erase: 0,
                        rc_paint: Rect {
                            left: 0,
                            top: 0,
                            right: 0,
                            bottom: 0,
                        },
                        f_restore: 0,
                        f_inc_update: 0,
                        rgb_reserved: [0; 32],
                    };
                    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
                    if hdc != 0 && st.visible {
                        let f = overlay_scale_f(cfg.scale);
                        let (w, h, row) = overlay_size(cfg.scale, st.rows.len().max(1));
                        // Paleta CABINA: obsidiana cálida #141210, borde #352E24, ámbar #FFB03A
                        let bg = unsafe { CreateSolidBrush(rgb(0x14, 0x12, 0x10)) };
                        let pen = unsafe { CreatePen(PS_SOLID, 1, rgb(0x35, 0x2E, 0x24)) };
                        let old_b = unsafe { SelectObject(hdc, bg) };
                        let old_p = unsafe { SelectObject(hdc, pen) };
                        unsafe {
                            RoundRect(hdc, 0, 0, w, h, 12, 12);
                            SetBkMode(hdc, TRANSPARENT_BK);
                        }
                        let font_h = (-12.0 * f).round() as i32;
                        let face = utf16z("Segoe UI");
                        let font = unsafe {
                            CreateFontW(
                                font_h,
                                0,
                                0,
                                0,
                                FW_BOLD,
                                0,
                                0,
                                0,
                                DEFAULT_CHARSET,
                                0,
                                0,
                                CLEARTYPE_QUALITY,
                                0,
                                face.as_ptr(),
                            )
                        };
                        let old_f = unsafe { SelectObject(hdc, font) };

                        // Cabecera
                        let status = if st.deafened {
                            "SORDO"
                        } else if st.muted {
                            "MIC OFF"
                        } else {
                            "WALKIERUST"
                        };
                        let hdr_color = if st.deafened {
                            rgb(0xFF, 0x57, 0x57)
                        } else if st.muted {
                            rgb(0xFF, 0xB0, 0x3A)
                        } else {
                            rgb(0xBC, 0xAF, 0x97)
                        };
                        unsafe { SetTextColor(hdc, hdr_color) };
                        let hdr_u = utf16(status);
                        if !hdr_u.is_empty() {
                            let hdr_w = (w * 62 / 100) - 16;
                            let mut r_hdr = Rect {
                                left: 10,
                                top: 7,
                                right: 10 + hdr_w,
                                bottom: 26,
                            };
                            unsafe {
                                DrawTextW(hdc, hdr_u.as_ptr(), hdr_u.len() as i32, &mut r_hdr, 0)
                            };
                        }

                        if cfg.show_ping {
                            unsafe { SetTextColor(hdc, rgb(0x45, 0xE0, 0x7F)) };
                            let ping_u = utf16(&st.ping_txt);
                            if !ping_u.is_empty() {
                                let mut r_ping = Rect {
                                    left: w - 84,
                                    top: 7,
                                    right: w - 10,
                                    bottom: 26,
                                };
                                unsafe {
                                    DrawTextW(
                                        hdc,
                                        ping_u.as_ptr(),
                                        ping_u.len() as i32,
                                        &mut r_ping,
                                        2,
                                    )
                                }; // DT_RIGHT
                            }
                        }

                        // Filas de participantes (o resumen si se ocultaron los nombres)
                        let mut y = (28.0 * f).round() as i32;
                        let dot_d = (8.0 * f).round() as i32;
                        let green_b = unsafe { CreateSolidBrush(rgb(0x45, 0xE0, 0x7F)) };
                        let dim_b = unsafe { CreateSolidBrush(rgb(0x3B, 0x38, 0x30)) };
                        let no_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(0x14, 0x12, 0x10)) };
                        unsafe { SelectObject(hdc, no_pen) };
                        if cfg.show_names {
                            for (name, speaking) in st.rows.iter().take(8) {
                                unsafe {
                                    SelectObject(hdc, if *speaking { green_b } else { dim_b });
                                    Ellipse(hdc, 11, y + 5, 11 + dot_d, y + 5 + dot_d);
                                    SetTextColor(
                                        hdc,
                                        if *speaking {
                                            rgb(0xF4, 0xEE, 0xE2)
                                        } else {
                                            rgb(0x9A, 0x8A, 0x70)
                                        },
                                    );
                                }
                                let nu = utf16(name);
                                if !nu.is_empty() {
                                    let mut rn = Rect {
                                        left: 26,
                                        top: y,
                                        right: w - 12,
                                        bottom: y + row,
                                    };
                                    unsafe {
                                        DrawTextW(hdc, nu.as_ptr(), nu.len() as i32, &mut rn, 0)
                                    };
                                }
                                y += row;
                            }
                        } else {
                            // sin nombres: solo cuántos están hablando ahora
                            let talking = st.rows.iter().filter(|(_, s)| *s).count();
                            let txt = if talking > 0 {
                                format!("{talking} hablando")
                            } else {
                                format!("{} en llamada", st.rows.len())
                            };
                            unsafe { SetTextColor(hdc, rgb(0xF4, 0xEE, 0xE2)) };
                            let tu = utf16(&txt);
                            let mut rn = Rect {
                                left: 26,
                                top: y,
                                right: w - 12,
                                bottom: y + row,
                            };
                            unsafe { DrawTextW(hdc, tu.as_ptr(), tu.len() as i32, &mut rn, 0) };
                        }
                        unsafe {
                            SelectObject(hdc, old_f);
                            SelectObject(hdc, old_b);
                            SelectObject(hdc, old_p);
                            DeleteObject(green_b);
                            DeleteObject(dim_b);
                            DeleteObject(no_pen);
                            DeleteObject(font);
                            DeleteObject(bg);
                            DeleteObject(pen);
                        }
                    }
                    unsafe { EndPaint(hwnd, &ps) };
                })
            });
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }

    pub fn run_overlay(shared: Arc<OverlayShared>) {
        let h_inst = unsafe { GetModuleHandleW(null()) };
        let cls = utf16z("WalkieRustOverlayCls");
        let wc = WndClassW {
            style: 0,
            lpfn_wnd_proc: wnd_proc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: h_inst,
            h_icon: 0,
            h_cursor: 0,
            hbr_background: 0,
            lpsz_menu_name: null(),
            lpsz_class_name: cls.as_ptr(),
        };
        unsafe { RegisterClassW(&wc) };
        let (w0, h0, _) = overlay_size(1, 1);
        let mon0 = monitor_work_area(0);
        let (x0, y0) = overlay_position(mon0, 0, w0, h0);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                cls.as_ptr(),
                cls.as_ptr(),
                WS_POPUP,
                x0,
                y0,
                w0,
                h0,
                0,
                0,
                h_inst,
                null_mut(),
            )
        };
        if hwnd == 0 {
            return;
        }
        unsafe { SetLayeredWindowAttributes(hwnd, 0, 232, LWA_ALPHA) };

        let mut shown = false;
        let mut msg = Msg {
            hwnd: 0,
            message: 0,
            w_param: 0,
            l_param: 0,
            time: 0,
            pt: Point { x: 0, y: 0 },
        };
        let mut last = (OverlayState::default(), OverlayCfg::default());
        loop {
            while unsafe { PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) } != 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let cur = {
                let g = shared.state.lock().unwrap();
                if *g == last {
                    let (g2, _) = shared
                        .cv
                        .wait_timeout(g, Duration::from_millis(250))
                        .unwrap();
                    g2.clone()
                } else {
                    g.clone()
                }
            };
            if cur != last {
                let cfg_changed = cur.1 != last.1;
                last = cur.clone();
                CUR_STATE.with(|c| *c.borrow_mut() = cur.0.clone());
                CUR_CFG.with(|c| *c.borrow_mut() = cur.1.clone());
                let cfg = &cur.1;
                let (w, h, _) = overlay_size(cfg.scale, cur.0.rows.len().max(1));
                if cur.0.visible || cfg_changed {
                    let mon = monitor_work_area(cfg.monitor);
                    let (x, y) = overlay_position(mon, cfg.corner, w, h);
                    unsafe {
                        SetWindowPos(hwnd, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                        if cfg_changed {
                            // la opacidad solo se toca al cambiar la configuración
                            SetLayeredWindowAttributes(hwnd, 0, cfg.alpha, LWA_ALPHA);
                        }
                    }
                    if cur.0.visible && !shown {
                        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                        shown = true;
                    }
                    unsafe { InvalidateRect(hwnd, null(), 0) };
                }
                if !cur.0.visible && shown {
                    unsafe { ShowWindow(hwnd, SW_HIDE) };
                    shown = false;
                }
            }
        }
    }
}
