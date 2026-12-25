//! Overlay nativo ultra-ligero sobre el juego (Win32 GDI + layered click-through).
//! - **0 dependencias nuevas, 0 GPU, 0 FPS de impacto**.
//! - No roba el foco ni los clics (`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`).
//! - Se oculta por completo fuera de llamada o cuando está desactivado.
//! - Solo repinta cuando cambia quién habla, tu estado de micro o el ping.

#[derive(Clone, Default, PartialEq, Eq)]
pub struct OverlayState {
    pub visible: bool,
    pub ping_txt: String,
    pub muted: bool,
    pub deafened: bool,
    pub rows: Vec<(String, bool)>, // (nombre, hablando)
}

#[cfg(windows)]
use std::sync::{Arc, Condvar, Mutex};

#[cfg(windows)]
static OV_SLOT: once_cell_lite::Slot<Arc<(Mutex<OverlayState>, Condvar)>> =
    once_cell_lite::Slot::new();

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
            .get_or_init(|| Arc::new((Mutex::new(OverlayState::default()), Condvar::new())))
            .clone();
        let _ = std::thread::Builder::new()
            .name("overlay".into())
            .stack_size(512 * 1024)
            .spawn(move || win::run_overlay(shared));
    }
}

pub fn update(next: OverlayState) {
    #[cfg(windows)]
    if let Some(shared) = OV_SLOT.get() {
        let mut g = shared.0.lock().unwrap();
        if *g != next {
            *g = next;
            shared.1.notify_one();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = next;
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
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const TRANSPARENT_BK: i32 = 1;
    const PS_SOLID: i32 = 0;
    const FW_BOLD: i32 = 700;
    const DEFAULT_CHARSET: u32 = 1;
    const CLEARTYPE_QUALITY: u32 = 5;

    const PM_REMOVE: u32 = 0x0001;
    const WM_PAINT: u32 = 0x000F;

    #[repr(C)]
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

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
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
            h: i32, w: i32, esc: i32, ori: i32, weight: i32,
            italic: u32, underline: u32, strike: u32, charset: u32,
            out_prec: u32, clip_prec: u32, quality: u32, pitch: u32, face: *const u16,
        ) -> isize;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(wc: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32, cls: *const u16, title: *const u16, style: u32,
            x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize,
            inst: isize, param: *mut c_void,
        ) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, w: usize, l: isize) -> isize;
        fn PeekMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
        fn SetLayeredWindowAttributes(hwnd: isize, key: u32, alpha: u8, flags: u32) -> i32;
        fn InvalidateRect(hwnd: isize, rect: *const Rect, erase: i32) -> i32;
        fn BeginPaint(hwnd: isize, ps: *mut PaintStruct) -> isize;
        fn EndPaint(hwnd: isize, ps: *const PaintStruct) -> i32;
        fn DrawTextW(hdc: isize, text: *const u16, count: i32, rect: *mut Rect, fmt: u32) -> i32;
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

    thread_local! {
        static CUR_STATE: std::cell::RefCell<OverlayState> = std::cell::RefCell::new(OverlayState::default());
    }

    extern "system" fn wnd_proc(hwnd: isize, msg: u32, w: usize, l: isize) -> isize {
        if msg == WM_PAINT {
            CUR_STATE.with(|cell| {
                let st = cell.borrow();
                let mut ps = PaintStruct {
                    hdc: 0,
                    f_erase: 0,
                    rc_paint: Rect { left: 0, top: 0, right: 0, bottom: 0 },
                    f_restore: 0,
                    f_inc_update: 0,
                    rgb_reserved: [0; 32],
                };
                let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
                if hdc != 0 && st.visible {
                    let h = (32 + st.rows.len().max(1) as i32 * 22 + 8).min(240);
                    // Paleta MAREA Estudio: obsidiana #0C0E11, borde #232A35, esmeralda #2CE58B
                    let bg = unsafe { CreateSolidBrush(rgb(0x0C, 0x0E, 0x11)) };
                    let pen = unsafe { CreatePen(PS_SOLID, 1, rgb(0x23, 0x2A, 0x35)) };
                    let old_b = unsafe { SelectObject(hdc, bg) };
                    let old_p = unsafe { SelectObject(hdc, pen) };
                    unsafe {
                        RoundRect(hdc, 0, 0, 224, h, 12, 12);
                        SetBkMode(hdc, TRANSPARENT_BK);
                    }
                    let face = utf16z("Segoe UI");
                    let font = unsafe {
                        CreateFontW(-12, 0, 0, 0, FW_BOLD, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0, face.as_ptr())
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
                        rgb(0xFF, 0x55, 0x66)
                    } else if st.muted {
                        rgb(0xFF, 0xB0, 0x20)
                    } else {
                        rgb(0x7E, 0x8A, 0x9B)
                    };
                    unsafe { SetTextColor(hdc, hdr_color) };
                    let hdr_u = utf16(status);
                    if !hdr_u.is_empty() {
                        let mut r_hdr = Rect { left: 10, top: 7, right: 140, bottom: 26 };
                        unsafe { DrawTextW(hdc, hdr_u.as_ptr(), hdr_u.len() as i32, &mut r_hdr, 0) };
                    }

                    unsafe { SetTextColor(hdc, rgb(0x2C, 0xE5, 0x8B)) };
                    let ping_u = utf16(&st.ping_txt);
                    if !ping_u.is_empty() {
                        let mut r_ping = Rect { left: 140, top: 7, right: 214, bottom: 26 };
                        unsafe { DrawTextW(hdc, ping_u.as_ptr(), ping_u.len() as i32, &mut r_ping, 2) }; // DT_RIGHT
                    }

                    // Filas de participantes
                    let mut y = 28i32;
                    let green_b = unsafe { CreateSolidBrush(rgb(0x2C, 0xE5, 0x8B)) };
                    let dim_b = unsafe { CreateSolidBrush(rgb(0x3B, 0x45, 0x54)) };
                    let no_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(0x0C, 0x0E, 0x11)) };
                    unsafe { SelectObject(hdc, no_pen) };
                    for (name, speaking) in st.rows.iter().take(8) {
                        unsafe {
                            SelectObject(hdc, if *speaking { green_b } else { dim_b });
                            Ellipse(hdc, 11, y + 5, 19, y + 13);
                            SetTextColor(
                                hdc,
                                if *speaking { rgb(0xE9, 0xEE, 0xF5) } else { rgb(0x7E, 0x8A, 0x9B) },
                            );
                        }
                        let nu = utf16(name);
                        if !nu.is_empty() {
                            let mut rn = Rect { left: 26, top: y, right: 212, bottom: y + 20 };
                            unsafe { DrawTextW(hdc, nu.as_ptr(), nu.len() as i32, &mut rn, 0) };
                        }
                        y += 22;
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
            });
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }

    pub fn run_overlay(shared: Arc<(Mutex<OverlayState>, Condvar)>) {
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
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                cls.as_ptr(),
                cls.as_ptr(),
                WS_POPUP,
                16,
                16,
                224,
                62,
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
            hwnd: 0, message: 0, w_param: 0, l_param: 0, time: 0, pt: Point { x: 0, y: 0 },
        };
        let mut last = OverlayState::default();
        loop {
            while unsafe { PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) } != 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
            let cur = {
                let g = shared.0.lock().unwrap();
                if *g == last {
                    let (g2, _) = shared.1.wait_timeout(g, Duration::from_millis(250)).unwrap();
                    g2.clone()
                } else {
                    g.clone()
                }
            };
            if cur != last {
                last = cur.clone();
                CUR_STATE.with(|c| *c.borrow_mut() = cur.clone());
                if cur.visible {
                    let h = (32 + cur.rows.len().max(1) as i32 * 22 + 8).min(240);
                    unsafe {
                        SetWindowPos(hwnd, 0, 0, 0, 224, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                        if !shown {
                            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                            shown = true;
                        }
                        InvalidateRect(hwnd, null(), 0);
                    }
                } else if shown {
                    unsafe { ShowWindow(hwnd, SW_HIDE) };
                    shown = false;
                }
            }
        }
    }
}
