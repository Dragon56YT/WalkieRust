//! Bandeja del sistema nativa en Windows (`Shell_NotifyIconW`).
//! - 0 dependencias externas, hilo propio de 512 KB dormido esperando eventos Win32.
//! - Clic izquierdo: restaurar/mostrar WalkieRust.
//! - Clic derecho: menú nativo completo (Beta 6 QoL): micrófono, ensordecer,
//!   siempre encima, overlay, contestar/rechazar si te llaman y colgar.
//! - **Icono dinámico** (Beta 6 QoL): cambia solo — normal / en llamada /
//!   silenciado — usando recursos del .exe (ids 1, 2 y 3 incrustados por build.rs).
//! - **Aviso de Windows** (globo) cuando te llaman con la ventana minimizada,
//!   con Contestar/Rechazar en el menú del icono.

use crate::audio::Ctl;
use crate::friends::Store;
use crate::msg::Action;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;

#[cfg(windows)]
static QUIT_FLAG: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
static TRAY_CTX: Mutex<Option<TrayCtx>> = Mutex::new(None);
#[cfg(windows)]
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
#[cfg(windows)]
static TRAY_KIND: AtomicU8 = AtomicU8::new(0);

/// Qué icono de bandeja toca mostrar ahora (pure, para tests):
/// 0 normal · 1 en llamada · 2 silenciado · 3 te están llamando.
pub fn icon_kind(in_call: bool, muted: bool, ringing: bool) -> u8 {
    if ringing {
        3
    } else if muted {
        2
    } else if in_call {
        1
    } else {
        0
    }
}

/// Estado que el hilo de refresco empuja a la bandeja (no-op fuera de Windows).
/// `kind` = [`icon_kind`]. `balloon` muestra un aviso de Windows (título, texto)
/// — se usa para "te llaman" cuando la ventana está minimizada u oculta.
#[cfg_attr(not(windows), allow(unused_mut))]
pub fn set_state(kind: u8, mut balloon: Option<(String, String)>) {
    #[cfg(windows)]
    {
        use std::sync::OnceLock;
        static LAST_BALLOON: OnceLock<Mutex<Option<(String, String)>>> = OnceLock::new();
        let last_balloon = LAST_BALLOON.get_or_init(|| Mutex::new(None));
        {
            let mut lb = last_balloon.lock().unwrap();
            let same = lb.as_ref() == balloon.as_ref();
            if same {
                balloon = None; // no repetir el mismo globo
            } else {
                *lb = balloon.clone();
            }
        }
        let changed =
            TRAY_KIND.swap(kind.min(3), Ordering::Relaxed) != kind.min(3) || balloon.is_some();
        if changed {
            let hwnd = TRAY_HWND.load(Ordering::Relaxed);
            if hwnd != 0 {
                // guardar el globo para que wnd_proc lo incluya en el NIM_MODIFY
                if let Some((t, x)) = balloon {
                    let _ = PENDING_BALLOON.lock().unwrap().replace((t, x));
                }
                unsafe { post_message(hwnd, WM_APP_TRAY2, 0, 0) };
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (kind, balloon);
    }
}

#[cfg(windows)]
static PENDING_BALLOON: Mutex<Option<(String, String)>> = Mutex::new(None);
#[cfg(windows)]
const WM_APP_TRAY2: u32 = 0x8002;

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn PostMessageW(hwnd: isize, msg: u32, w: usize, l: isize) -> i32;
}

#[cfg(windows)]
unsafe fn post_message(hwnd: isize, msg: u32, w: usize, l: isize) -> i32 {
    unsafe { PostMessageW(hwnd, msg, w, l) }
}

pub fn was_quit_requested() -> bool {
    #[cfg(windows)]
    {
        QUIT_FLAG.load(Ordering::Relaxed)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn request_quit() {
    #[cfg(windows)]
    {
        QUIT_FLAG.store(true, Ordering::Relaxed);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn start(
    ctl: Arc<Ctl>,
    store: Arc<Mutex<Store>>,
    actions: UnboundedSender<Action>,
    on_mute_cue: impl Fn(bool) + Send + 'static,
    on_deafen_cue: impl Fn(bool) + Send + 'static,
    on_show: impl Fn() + Send + 'static,
    on_quit: impl Fn() + Send + 'static,
) {
    #[cfg(not(windows))]
    {
        let _ = (
            ctl,
            store,
            actions,
            on_mute_cue,
            on_deafen_cue,
            on_show,
            on_quit,
        );
    }
    #[cfg(windows)]
    {
        *TRAY_CTX.lock().unwrap() = Some(TrayCtx {
            ctl,
            store,
            actions: Mutex::new(Some(actions)),
            on_mute_cue: Box::new(on_mute_cue),
            on_deafen_cue: Box::new(on_deafen_cue),
            on_show: Box::new(on_show),
            on_quit: Box::new(on_quit),
        });
        let _ = std::thread::Builder::new()
            .name("bandeja".into())
            .stack_size(512 * 1024)
            .spawn(tray_thread);
    }
}

#[cfg(windows)]
struct TrayCtx {
    ctl: Arc<Ctl>,
    store: Arc<Mutex<Store>>,
    actions: Mutex<Option<UnboundedSender<Action>>>,
    on_mute_cue: Box<dyn Fn(bool) + Send>,
    on_deafen_cue: Box<dyn Fn(bool) + Send>,
    on_show: Box<dyn Fn() + Send>,
    on_quit: Box<dyn Fn() + Send>,
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::{null, null_mut};

    const WM_APP_TRAY: u32 = 0x8001;
    const WM_LBUTTONUP: isize = 0x0202;
    const WM_LBUTTONDBLCLK: isize = 0x0203;
    const WM_RBUTTONUP: isize = 0x0205;
    const WM_COMMAND: u32 = 0x0111;
    const WM_DESTROY: u32 = 0x0002;

    const CMD_SHOW: usize = 1001;
    const CMD_MUTE: usize = 1002;
    const CMD_QUIT: usize = 1003;
    const CMD_DEAFEN: usize = 1004;
    const CMD_TOPMOST: usize = 1010;
    const CMD_OVERLAY: usize = 1011;
    const CMD_HANGUP: usize = 1012;
    const CMD_ANSWER: usize = 1013;
    const CMD_REJECT: usize = 1014;

    const NIN_BALLOONUSERCLICK: isize = 0x0405;

    const NIM_ADD: u32 = 0;
    const NIM_MODIFY: u32 = 1;
    const NIM_DELETE: u32 = 2;
    const NIF_MESSAGE: u32 = 0x01;
    const NIF_ICON: u32 = 0x02;
    const NIF_TIP: u32 = 0x04;
    const NIF_INFO: u32 = 0x10;
    const NIIF_INFO: u32 = 0x01;

    const MF_STRING: u32 = 0x0000;
    const MF_CHECKED: u32 = 0x0008;
    const MF_SEPARATOR: u32 = 0x0800;
    const TPM_BOTTOMALIGN: u32 = 0x0020;
    const TPM_LEFTALIGN: u32 = 0x0000;
    const TPM_RIGHTBUTTON: u32 = 0x0002;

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
    struct NotifyIconDataW {
        cb_size: u32,
        hwnd: isize,
        u_id: u32,
        u_flags: u32,
        u_callback_message: u32,
        h_icon: isize,
        sz_tip: [u16; 128],
        dw_state: u32,
        dw_state_mask: u32,
        sz_info: [u16; 256],
        u_version: u32,
        sz_info_title: [u16; 64],
        dw_info_flags: u32,
        guid_item: [u8; 16],
        h_balloon_icon: isize,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NotifyIconDataW) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(lp_wnd_class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            hwnd_parent: isize,
            h_menu: isize,
            h_instance: isize,
            lp_param: *mut c_void,
        ) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, w: usize, l: isize) -> isize;
        fn GetMessageW(lp_msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
        fn TranslateMessage(lp_msg: *const Msg) -> i32;
        fn DispatchMessageW(lp_msg: *const Msg) -> isize;
        fn LoadIconW(h_inst: isize, name: *const u16) -> isize;
        fn CreatePopupMenu() -> isize;
        fn AppendMenuW(h_menu: isize, flags: u32, id: usize, text: *const u16) -> i32;
        fn TrackPopupMenu(
            h_menu: isize,
            flags: u32,
            x: i32,
            y: i32,
            res: i32,
            hwnd: isize,
            rect: *const c_void,
        ) -> i32;
        fn DestroyMenu(h_menu: isize) -> i32;
        fn GetCursorPos(pt: *mut Point) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn PostQuitMessage(code: i32);
    }

    fn utf16z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Icono del .exe para cada estado: 1 normal · 2 en llamada · 3 silenciado.
    fn icon_for_kind(h_inst: isize, kind: u8) -> isize {
        let id: usize = match kind {
            1 | 3 => 2,
            2 => 3,
            _ => 1,
        };
        let h = unsafe { LoadIconW(h_inst, id as *const u16) };
        if h == 0 {
            // recurso que falta (exe viejo): icono estándar de información
            unsafe { LoadIconW(0, 32516usize as *const u16) }
        } else {
            h
        }
    }

    fn tip_for_kind(kind: u8) -> &'static str {
        match kind {
            1 => "WalkieRust · EN LLAMADA",
            2 => "WalkieRust · micro silenciado",
            3 => "WalkieRust · ¡te llaman!",
            _ => "WalkieRust · Voz ultra-ligera",
        }
    }

    /// Actualiza el icono/globo por `set_state` desde el hilo de refresco.
    unsafe fn apply_tray_state(hwnd: isize, h_inst: isize, kind: u8) {
        let mut nid = NotifyIconDataW {
            cb_size: size_of::<NotifyIconDataW>() as u32,
            hwnd,
            u_id: 1,
            u_flags: NIF_ICON | NIF_TIP,
            u_callback_message: WM_APP_TRAY,
            h_icon: icon_for_kind(h_inst, kind),
            sz_tip: [0u16; 128],
            dw_state: 0,
            dw_state_mask: 0,
            sz_info: [0u16; 256],
            u_version: 0,
            sz_info_title: [0u16; 64],
            dw_info_flags: 0,
            guid_item: [0u8; 16],
            h_balloon_icon: 0,
        };
        for (dst, src) in nid.sz_tip.iter_mut().zip(tip_for_kind(kind).encode_utf16()) {
            *dst = src;
        }
        // globo pendiente (aviso de "te llaman" con ventana minimizada)
        let balloon = PENDING_BALLOON.lock().unwrap().take();
        if let Some((title, text)) = balloon {
            nid.u_flags |= NIF_INFO;
            for (dst, src) in nid.sz_info_title.iter_mut().zip(title.encode_utf16()) {
                *dst = src;
            }
            for (dst, src) in nid.sz_info.iter_mut().zip(text.encode_utf16()) {
                *dst = src;
            }
            nid.dw_info_flags = NIIF_INFO;
        }
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }

    extern "system" fn wnd_proc(hwnd: isize, msg: u32, w: usize, l: isize) -> isize {
        match msg {
            WM_APP_TRAY2 => {
                let h_inst = unsafe { GetModuleHandleW(null()) };
                let kind = TRAY_KIND.load(Ordering::Relaxed).min(3);
                unsafe { apply_tray_state(hwnd, h_inst, kind) };
                0
            }
            WM_APP_TRAY => {
                if l == WM_LBUTTONUP || l == WM_LBUTTONDBLCLK || l == NIN_BALLOONUSERCLICK {
                    if let Some(ctx) = TRAY_CTX.lock().unwrap().as_ref() {
                        (ctx.on_show)();
                    }
                } else if l == WM_RBUTTONUP {
                    let menu = unsafe { CreatePopupMenu() };
                    if menu != 0 {
                        // Capturar el estado en una foto y SOLTAR los locks antes
                        // del menú modal de TrackPopupMenu: su bucle interno
                        // despacha mensajes en este mismo hilo y cualquier
                        // reentrada sobre TRAY_CTX (o el store) bloquearía
                        // (bug-hunt beta7, M-2).
                        let snap = {
                            let ctx = TRAY_CTX.lock().unwrap();
                            ctx.as_ref().map(|ctx| {
                                let (top, overlay) = {
                                    let s = ctx.store.lock().unwrap();
                                    (s.settings.always_on_top, s.settings.overlay_enabled)
                                };
                                (
                                    ctx.ctl.mic_muted.load(Ordering::Relaxed),
                                    ctx.ctl.deafened.load(Ordering::Relaxed),
                                    ctx.ctl.ringing.load(Ordering::Relaxed),
                                    ctx.ctl.in_call.load(Ordering::Relaxed),
                                    top,
                                    overlay,
                                )
                            })
                        };
                        let Some((muted, deaf, ringing, in_call, top, overlay)) = snap else {
                            unsafe { DestroyMenu(menu) };
                            return 0;
                        };
                        let open_t = utf16z("Abrir WalkieRust");
                        let mute_t = utf16z(if muted {
                            "Activar micrófono"
                        } else {
                            "Silenciar micrófono"
                        });
                        let deaf_t = utf16z(if deaf { "Volver a oír" } else { "Ensordecer" });
                        let top_t = utf16z("Siempre encima");
                        let ov_t = utf16z("Overlay sobre el juego");
                        unsafe {
                            AppendMenuW(menu, MF_STRING, CMD_SHOW, open_t.as_ptr());
                            AppendMenuW(menu, MF_SEPARATOR, 0, null());
                            AppendMenuW(
                                menu,
                                MF_STRING | if muted { MF_CHECKED } else { 0 },
                                CMD_MUTE,
                                mute_t.as_ptr(),
                            );
                            AppendMenuW(
                                menu,
                                MF_STRING | if deaf { MF_CHECKED } else { 0 },
                                CMD_DEAFEN,
                                deaf_t.as_ptr(),
                            );
                            AppendMenuW(
                                menu,
                                MF_STRING | if top { MF_CHECKED } else { 0 },
                                CMD_TOPMOST,
                                top_t.as_ptr(),
                            );
                            AppendMenuW(
                                menu,
                                MF_STRING | if overlay { MF_CHECKED } else { 0 },
                                CMD_OVERLAY,
                                ov_t.as_ptr(),
                            );
                            AppendMenuW(menu, MF_SEPARATOR, 0, null());
                            if ringing {
                                let ans_t = utf16z("Contestar");
                                let rej_t = utf16z("Rechazar");
                                AppendMenuW(
                                    menu,
                                    MF_STRING | MF_CHECKED,
                                    CMD_ANSWER,
                                    ans_t.as_ptr(),
                                );
                                AppendMenuW(menu, MF_STRING, CMD_REJECT, rej_t.as_ptr());
                            }
                            if in_call {
                                let hang_t = utf16z("Colgar llamada");
                                AppendMenuW(menu, MF_STRING, CMD_HANGUP, hang_t.as_ptr());
                            }
                            let quit_t = utf16z("Salir por completo");
                            AppendMenuW(menu, MF_SEPARATOR, 0, null());
                            AppendMenuW(menu, MF_STRING, CMD_QUIT, quit_t.as_ptr());
                            let mut pt = Point { x: 0, y: 0 };
                            GetCursorPos(&mut pt);
                            SetForegroundWindow(hwnd);
                            TrackPopupMenu(
                                menu,
                                TPM_BOTTOMALIGN | TPM_LEFTALIGN | TPM_RIGHTBUTTON,
                                pt.x,
                                pt.y,
                                0,
                                hwnd,
                                null(),
                            );
                            DestroyMenu(menu);
                        }
                    }
                }
                0
            }
            WM_COMMAND => {
                match w & 0xFFFF {
                    CMD_SHOW => {
                        if let Some(ctx) = TRAY_CTX.lock().unwrap().as_ref() {
                            (ctx.on_show)();
                        }
                    }
                    CMD_MUTE => {
                        if let Some(ctx) = TRAY_CTX.lock().unwrap().as_ref() {
                            if let Some(tx) = ctx.actions.lock().unwrap().as_ref() {
                                let _ = tx.send(Action::ToggleMicMute);
                            } else {
                                let was = ctx.ctl.mic_muted.fetch_xor(true, Ordering::Relaxed);
                                (ctx.on_mute_cue)(!was);
                            }
                        }
                    }
                    CMD_DEAFEN => {
                        if let Some(ctx) = TRAY_CTX.lock().unwrap().as_ref() {
                            let was = ctx.ctl.deafened.fetch_xor(true, Ordering::Relaxed);
                            (ctx.on_deafen_cue)(!was);
                        }
                    }
                    CMD_TOPMOST => {
                        if let Some(ctx) = TRAY_CTX.lock().unwrap().as_ref() {
                            let next = !ctx.store.lock().unwrap().settings.always_on_top;
                            if let Some(tx) = ctx.actions.lock().unwrap().as_ref() {
                                let _ = tx.send(Action::SetAlwaysOnTop(next));
                            }
                        }
                    }
                    CMD_OVERLAY => {
                        if let Some(ctx) = TRAY_CTX.lock().unwrap().as_ref() {
                            let next = !ctx.store.lock().unwrap().settings.overlay_enabled;
                            if let Some(tx) = ctx.actions.lock().unwrap().as_ref() {
                                let _ = tx.send(Action::SetOverlayEnabled(next));
                            }
                        }
                    }
                    CMD_HANGUP => {
                        if let Some(ctx) = TRAY_CTX.lock().unwrap().as_ref() {
                            if let Some(tx) = ctx.actions.lock().unwrap().as_ref() {
                                let _ = tx.send(Action::Hangup);
                            }
                        }
                    }
                    CMD_ANSWER => {
                        if let Some(ctx) = TRAY_CTX.lock().unwrap().as_ref() {
                            if let Some(tx) = ctx.actions.lock().unwrap().as_ref() {
                                // vale para el timbre normal y para el aviso en llamada
                                let _ = tx.send(Action::Accept);
                                let _ = tx.send(Action::AnswerWaiting);
                            }
                        }
                    }
                    CMD_REJECT => {
                        if let Some(ctx) = TRAY_CTX.lock().unwrap().as_ref() {
                            if let Some(tx) = ctx.actions.lock().unwrap().as_ref() {
                                let _ = tx.send(Action::Reject);
                                let _ = tx.send(Action::RejectWaiting);
                            }
                        }
                    }
                    CMD_QUIT => {
                        QUIT_FLAG.store(true, Ordering::Relaxed);
                        if let Some(ctx) = TRAY_CTX.lock().unwrap().as_ref() {
                            (ctx.on_quit)();
                        }
                    }
                    _ => {}
                }
                0
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
        }
    }

    pub fn tray_thread() {
        let h_inst = unsafe { GetModuleHandleW(null()) };
        let cls = utf16z("WalkieRustTrayCls");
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
                0,
                cls.as_ptr(),
                cls.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                -3isize, // HWND_MESSAGE
                0,
                h_inst,
                null_mut(),
            )
        };
        if hwnd == 0 {
            return;
        }
        TRAY_HWND.store(hwnd, Ordering::Relaxed);
        // Icono propio del .exe (recurso 1, incrustado por build.rs); si no existiera, el estándar.
        let kind = TRAY_KIND.load(Ordering::Relaxed).min(3);
        let icon = icon_for_kind(h_inst, kind);
        let mut tip = [0u16; 128];
        for (dst, src) in tip
            .iter_mut()
            .zip("WalkieRust · Voz ultra-ligera".encode_utf16())
        {
            *dst = src;
        }
        let nid = NotifyIconDataW {
            cb_size: size_of::<NotifyIconDataW>() as u32,
            hwnd,
            u_id: 1,
            u_flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            u_callback_message: WM_APP_TRAY,
            h_icon: icon,
            sz_tip: tip,
            dw_state: 0,
            dw_state_mask: 0,
            sz_info: [0u16; 256],
            u_version: 0,
            sz_info_title: [0u16; 64],
            dw_info_flags: 0,
            guid_item: [0u8; 16],
            h_balloon_icon: 0,
        };
        unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };

        let mut msg = Msg {
            hwnd: 0,
            message: 0,
            w_param: 0,
            l_param: 0,
            time: 0,
            pt: Point { x: 0, y: 0 },
        };
        while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
    }
}

#[cfg(windows)]
use win::tray_thread;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icon_kind_priority() {
        // silencio manda sobre llamada; timbre manda sobre todo
        assert_eq!(icon_kind(false, false, false), 0);
        assert_eq!(icon_kind(true, false, false), 1);
        assert_eq!(icon_kind(true, true, false), 2);
        assert_eq!(icon_kind(false, true, false), 2);
        assert_eq!(icon_kind(true, true, true), 3);
        assert_eq!(icon_kind(false, false, true), 3);
    }
}
