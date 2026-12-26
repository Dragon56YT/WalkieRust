//! WalkieRust Beta 0.11 — Fase 3: Captura de pantalla, ventana y región.
//! Implementación nativa Windows mediante Win32 GDI (0 dependencias nuevas).
//! Siempre excluye la propia ventana de WalkieRust de la lista de ventanas.
//! Limpieza estricta de todos los handles GDI para 0 fugas y 0 RAM en reposo.

use crate::media_contract::CaptureSource;
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct CaptureFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub timestamp_ms: u32,
}

fn now_ms() -> u32 {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u32
}

/// Enumera monitores reales conectados.
pub fn list_monitors() -> Vec<CaptureSource> {
    #[cfg(windows)]
    {
        return win::list_monitors();
    }
    #[cfg(not(windows))]
    {
        vec![CaptureSource::Monitor {
            id: "mon-0".into(),
            name: "Pantalla principal".into(),
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            is_primary: true,
        }]
    }
}

/// Enumera ventanas visibles excluyendo WalkieRust.
pub fn list_windows() -> Vec<CaptureSource> {
    #[cfg(windows)]
    {
        return win::list_windows();
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Captura un único fotograma de la fuente indicada (usado tanto para vista previa
/// ANTES de compartir como para el bucle de emisión en directo).
pub fn grab_frame(source: &CaptureSource, include_cursor: bool) -> anyhow::Result<CaptureFrame> {
    #[cfg(windows)]
    {
        return win::grab_frame(source, include_cursor);
    }
    #[cfg(not(windows))]
    {
        let _ = include_cursor;
        let (w, h) = match source {
            CaptureSource::Monitor { width, height, .. } => ((*width).min(640), (*height).min(360)),
            CaptureSource::Window { width, height, .. } => ((*width).min(640), (*height).min(360)),
            CaptureSource::Region { width, height, .. } => ((*width).min(640), (*height).min(360)),
        };
        let w = w.max(64);
        let h = h.max(64);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = ((x * 40) / w + 20) as u8;
                rgba[idx + 1] = ((y * 35) / h + 18) as u8;
                rgba[idx + 2] = 24;
                rgba[idx + 3] = 255;
            }
        }
        Ok(CaptureFrame {
            width: w,
            height: h,
            rgba,
            timestamp_ms: now_ms(),
        })
    }
}

/// Normaliza una región para evitar dimensiones nulas o desmesuradas.
pub fn clamp_region(x: i32, y: i32, w: u32, h: u32) -> (i32, i32, u32, u32) {
    let cw = w.clamp(64, 3840);
    let ch = h.clamp(64, 2160);
    (x.clamp(-16_384, 16_384), y.clamp(-16_384, 16_384), cw, ch)
}

/// Reducción rápida por caja (nearest/box) conservando proporción si excede (max_w, max_h).
pub fn downscale_rgba(frame: &CaptureFrame, max_w: u32, max_h: u32) -> CaptureFrame {
    let sw = frame.width;
    let sh = frame.height;
    if sw == 0 || sh == 0 || (sw <= max_w && sh <= max_h) {
        return frame.clone();
    }
    let sx = max_w as f32 / sw as f32;
    let sy = max_h as f32 / sh as f32;
    let scale = sx.min(sy).min(1.0);
    let dw = ((sw as f32 * scale).round() as u32).max(2) & !1;
    let dh = ((sh as f32 * scale).round() as u32).max(2) & !1;
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    for dy in 0..dh {
        let src_y = ((dy as u64 * sh as u64) / dh as u64).min(sh as u64 - 1) as u32;
        for dx in 0..dw {
            let src_x = ((dx as u64 * sw as u64) / dw as u64).min(sw as u64 - 1) as u32;
            let si = ((src_y * sw + src_x) * 4) as usize;
            let di = ((dy * dw + dx) * 4) as usize;
            if si + 4 <= frame.rgba.len() {
                out[di..di + 4].copy_from_slice(&frame.rgba[si..si + 4]);
            }
        }
    }
    CaptureFrame {
        width: dw,
        height: dh,
        rgba: out,
        timestamp_ms: frame.timestamp_ms,
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use anyhow::{bail, Result};
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct MonitorInfoExW {
        cb_size: u32,
        rc_monitor: Rect,
        rc_work: Rect,
        dw_flags: u32,
        sz_device: [u16; 32],
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        bmi_header: BitmapInfoHeader,
        bmi_colors: [u32; 1],
    }

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct CursorInfo {
        cb_size: u32,
        flags: u32,
        h_cursor: isize,
        pt_screen_pos: Point,
    }

    #[repr(C)]
    struct IconInfo {
        f_icon: i32,
        x_hotspot: u32,
        y_hotspot: u32,
        hbm_mask: isize,
        hbm_color: isize,
    }

    const MONITORINFOF_PRIMARY: u32 = 1;
    const SRCCOPY: u32 = 0x00CC_0020;
    const CAPTUREBLT: u32 = 0x4000_0000;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;
    const CURSOR_SHOWING: u32 = 1;
    const DI_NORMAL: u32 = 3;
    const PW_RENDERFULLCONTENT: u32 = 2;

    extern "system" {
        fn EnumDisplayMonitors(
            hdc: isize,
            clip: *const Rect,
            cb: extern "system" fn(isize, isize, *mut Rect, isize) -> i32,
            data: isize,
        ) -> i32;
        fn GetMonitorInfoW(hmon: isize, mi: *mut MonitorInfoExW) -> i32;
        fn EnumWindows(cb: extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn IsWindow(hwnd: isize) -> i32;
        fn GetWindowTextLengthW(hwnd: isize) -> i32;
        fn GetWindowTextW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
        fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetCurrentProcessId() -> u32;
        fn GetDC(hwnd: isize) -> isize;
        fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
        fn CreateCompatibleDC(hdc: isize) -> isize;
        fn DeleteDC(hdc: isize) -> i32;
        fn SelectObject(hdc: isize, obj: isize) -> isize;
        fn DeleteObject(obj: isize) -> i32;
        fn CreateDIBSection(
            hdc: isize,
            pbmi: *const BitmapInfo,
            usage: u32,
            ppv_bits: *mut *mut u8,
            h_section: isize,
            offset: u32,
        ) -> isize;
        fn BitBlt(
            hdc_dst: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            hdc_src: isize,
            x1: i32,
            y1: i32,
            rop: u32,
        ) -> i32;
        fn PrintWindow(hwnd: isize, hdc_blt: isize, flags: u32) -> i32;
        fn GetCursorInfo(pci: *mut CursorInfo) -> i32;
        fn GetIconInfo(hicon: isize, picon: *mut IconInfo) -> i32;
        fn DrawIconEx(
            hdc: isize,
            x: i32,
            y: i32,
            hicon: isize,
            cx: i32,
            cy: i32,
            step: u32,
            flicker: isize,
            flags: u32,
        ) -> i32;
    }

    pub fn list_monitors() -> Vec<CaptureSource> {
        let mut out: Vec<CaptureSource> = Vec::new();
        extern "system" fn cb(hmon: isize, _hdc: isize, _rc: *mut Rect, lp: isize) -> i32 {
            let list = unsafe { &mut *(lp as *mut Vec<CaptureSource>) };
            let mut mi = MonitorInfoExW {
                cb_size: std::mem::size_of::<MonitorInfoExW>() as u32,
                rc_monitor: Rect::default(),
                rc_work: Rect::default(),
                dw_flags: 0,
                sz_device: [0u16; 32],
            };
            if unsafe { GetMonitorInfoW(hmon, &mut mi) } != 0 {
                let len = mi
                    .sz_device
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(mi.sz_device.len());
                let dev = OsString::from_wide(&mi.sz_device[..len])
                    .to_string_lossy()
                    .into_owned();
                let w = (mi.rc_monitor.right - mi.rc_monitor.left).max(1) as u32;
                let h = (mi.rc_monitor.bottom - mi.rc_monitor.top).max(1) as u32;
                let primary = (mi.dw_flags & MONITORINFOF_PRIMARY) != 0;
                let label = if primary {
                    format!("Pantalla principal {}", list.len() + 1)
                } else {
                    format!("Monitor {}", list.len() + 1)
                };
                list.push(CaptureSource::Monitor {
                    id: dev,
                    name: label,
                    x: mi.rc_monitor.left,
                    y: mi.rc_monitor.top,
                    width: w,
                    height: h,
                    is_primary: primary,
                });
            }
            1
        }
        unsafe {
            EnumDisplayMonitors(
                0,
                std::ptr::null(),
                cb,
                &mut out as *mut Vec<CaptureSource> as isize,
            );
        }
        out
    }

    pub fn list_windows() -> Vec<CaptureSource> {
        let mut out: Vec<CaptureSource> = Vec::new();
        extern "system" fn cb(hwnd: isize, lp: isize) -> i32 {
            let list = unsafe { &mut *(lp as *mut Vec<CaptureSource>) };
            if list.len() >= 40 {
                return 0;
            }
            unsafe {
                if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                    return 1;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                // Excluir siempre la propia ventana de WalkieRust (§1.1).
                if pid == GetCurrentProcessId() {
                    return 1;
                }
                let len = GetWindowTextLengthW(hwnd);
                if len <= 0 {
                    return 1;
                }
                let mut rc = Rect::default();
                if GetWindowRect(hwnd, &mut rc) == 0 {
                    return 1;
                }
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                if w < 120 || h < 80 {
                    return 1;
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
                if got <= 0 {
                    return 1;
                }
                let title = OsString::from_wide(&buf[..got as usize])
                    .to_string_lossy()
                    .trim()
                    .to_string();
                if title.is_empty()
                    || title == "Program Manager"
                    || title.contains("WalkieRust")
                {
                    return 1;
                }
                list.push(CaptureSource::Window {
                    hwnd_id: hwnd as u64,
                    title,
                    width: w as u32,
                    height: h as u32,
                });
            }
            1
        }
        unsafe {
            EnumWindows(cb, &mut out as *mut Vec<CaptureSource> as isize);
        }
        out
    }

    pub fn grab_frame(source: &CaptureSource, include_cursor: bool) -> Result<CaptureFrame> {
        unsafe {
            let (origin_x, origin_y, width, height, target_hwnd) = match source {
                CaptureSource::Monitor {
                    x,
                    y,
                    width,
                    height,
                    ..
                } => (*x, *y, *width, *height, 0isize),
                CaptureSource::Region {
                    x,
                    y,
                    width,
                    height,
                } => {
                    let (cx, cy, cw, ch) = clamp_region(*x, *y, *width, *height);
                    (cx, cy, cw, ch, 0isize)
                }
                CaptureSource::Window { hwnd_id, .. } => {
                    let h = *hwnd_id as isize;
                    if IsWindow(h) == 0 {
                        bail!("la ventana seleccionada ya se cerró");
                    }
                    let mut rc = Rect::default();
                    if GetWindowRect(h, &mut rc) == 0 {
                        bail!("no se pudo leer el tamaño de la ventana");
                    }
                    let w = (rc.right - rc.left).max(1) as u32;
                    let ht = (rc.bottom - rc.top).max(1) as u32;
                    (rc.left, rc.top, w, ht, h)
                }
            };

            let w = width.clamp(2, 3840) as i32;
            let h = height.clamp(2, 2160) as i32;
            let hdc_screen = GetDC(0);
            if hdc_screen == 0 {
                bail!("GetDC falló");
            }
            let hdc_mem = CreateCompatibleDC(hdc_screen);
            if hdc_mem == 0 {
                ReleaseDC(0, hdc_screen);
                bail!("CreateCompatibleDC falló");
            }
            let bmi = BitmapInfo {
                bmi_header: BitmapInfoHeader {
                    bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    bi_width: w,
                    bi_height: -h, // top-down
                    bi_planes: 1,
                    bi_bit_count: 32,
                    bi_compression: BI_RGB,
                    bi_size_image: 0,
                    bi_x_pels_per_meter: 0,
                    bi_y_pels_per_meter: 0,
                    bi_clr_used: 0,
                    bi_clr_important: 0,
                },
                bmi_colors: [0],
            };
            let mut bits: *mut u8 = std::ptr::null_mut();
            let hbm = CreateDIBSection(
                hdc_mem,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                0,
                0,
            );
            if hbm == 0 || bits.is_null() {
                DeleteDC(hdc_mem);
                ReleaseDC(0, hdc_screen);
                bail!("CreateDIBSection falló");
            }
            let old_obj = SelectObject(hdc_mem, hbm);

            let ok = if target_hwnd != 0 {
                let pr = PrintWindow(target_hwnd, hdc_mem, PW_RENDERFULLCONTENT);
                if pr != 0 {
                    true
                } else {
                    BitBlt(
                        hdc_mem,
                        0,
                        0,
                        w,
                        h,
                        hdc_screen,
                        origin_x,
                        origin_y,
                        SRCCOPY | CAPTUREBLT,
                    ) != 0
                }
            } else {
                BitBlt(
                    hdc_mem,
                    0,
                    0,
                    w,
                    h,
                    hdc_screen,
                    origin_x,
                    origin_y,
                    SRCCOPY | CAPTUREBLT,
                ) != 0
            };

            if ok && include_cursor {
                let mut ci = CursorInfo {
                    cb_size: std::mem::size_of::<CursorInfo>() as u32,
                    flags: 0,
                    h_cursor: 0,
                    pt_screen_pos: Point { x: 0, y: 0 },
                };
                if GetCursorInfo(&mut ci) != 0 && (ci.flags & CURSOR_SHOWING) != 0 {
                    let mut ii = IconInfo {
                        f_icon: 0,
                        x_hotspot: 0,
                        y_hotspot: 0,
                        hbm_mask: 0,
                        hbm_color: 0,
                    };
                    let (hx, hy) = if GetIconInfo(ci.h_cursor, &mut ii) != 0 {
                        if ii.hbm_mask != 0 {
                            DeleteObject(ii.hbm_mask);
                        }
                        if ii.hbm_color != 0 {
                            DeleteObject(ii.hbm_color);
                        }
                        (ii.x_hotspot as i32, ii.y_hotspot as i32)
                    } else {
                        (0, 0)
                    };
                    let cx = ci.pt_screen_pos.x - origin_x - hx;
                    let cy = ci.pt_screen_pos.y - origin_y - hy;
                    if cx >= -32 && cy >= -32 && cx < w && cy < h {
                        DrawIconEx(hdc_mem, cx, cy, ci.h_cursor, 0, 0, 0, 0, DI_NORMAL);
                    }
                }
            }

            let byte_len = (w as usize) * (h as usize) * 4;
            let rgba = if ok {
                let src = std::slice::from_raw_parts(bits, byte_len);
                let mut out = vec![0u8; byte_len];
                // BGRA -> RGBA
                for i in (0..byte_len).step_by(4) {
                    out[i] = src[i + 2];
                    out[i + 1] = src[i + 1];
                    out[i + 2] = src[i];
                    out[i + 3] = 255;
                }
                out
            } else {
                Vec::new()
            };

            SelectObject(hdc_mem, old_obj);
            DeleteObject(hbm);
            DeleteDC(hdc_mem);
            ReleaseDC(0, hdc_screen);

            if !ok {
                bail!("BitBlt falló al capturar pantalla");
            }
            Ok(CaptureFrame {
                width: w as u32,
                height: h as u32,
                rgba,
                timestamp_ms: now_ms(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscale_mantiene_proporcion_y_paridad() {
        let f = CaptureFrame {
            width: 1920,
            height: 1080,
            rgba: vec![128; 1920 * 1080 * 4],
            timestamp_ms: 0,
        };
        let d = downscale_rgba(&f, 640, 480);
        assert!(d.width <= 640 && d.height <= 480);
        assert_eq!(d.width % 2, 0);
        assert_eq!(d.height % 2, 0);
        assert_eq!(d.rgba.len(), (d.width * d.height * 4) as usize);
    }

    #[test]
    fn clamp_region_acota_tamano() {
        let (_, _, w, h) = clamp_region(10, 20, 4, 9999);
        assert_eq!(w, 64);
        assert_eq!(h, 2160);
    }
}
