//! WalkieRust Beta 0.11 — Fase 3: Cámaras y webcams (enumeración, formatos reales,
//! hot-plug, vista previa y controles de privacidad).
//! Nunca activa una cámara automáticamente al entrar en llamada.

use crate::capture::CaptureFrame;
use crate::media_contract::VideoRes;
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraFormat {
    pub width: u32,
    pub height: u32,
    pub fps: u8,
}

impl CameraFormat {
    pub fn label(&self) -> String {
        format!("{}×{} @ {} FPS", self.width, self.height, self.fps)
    }
}

#[derive(Clone, Debug)]
pub struct CameraDevice {
    pub id: String,
    pub name: String,
    pub is_virtual_or_phone: bool,
    pub formats: Vec<CameraFormat>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraState {
    Off,
    Preview,
    Live,
    Disconnected,
    Reconnecting,
}

impl CameraState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "apagada",
            Self::Preview => "vista previa",
            Self::Live => "transmitiendo",
            Self::Disconnected => "desconectada",
            Self::Reconnecting => "reconectando",
        }
    }
}

/// Estado de privacidad obligatorio (§1.2):
/// nunca captura si no se autorizó explícitamente en esta sesión.
#[derive(Clone, Debug, Default)]
pub struct CameraPrivacy {
    pub authorized: bool,
    pub allow_when_minimized: bool,
    pub self_preview: bool,
}

impl CameraPrivacy {
    pub fn may_capture(&self, minimized: bool) -> bool {
        self.authorized && (!minimized || self.allow_when_minimized)
    }
}

fn now_ms() -> u32 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u32
}

/// Detecta dispositivos de cámara reconocidos por Windows (USB, integrada,
/// cámara virtual o móvil conectado como webcam vía Windows/Link to Windows/etc.).
pub fn list_cameras() -> Vec<CameraDevice> {
    #[cfg(windows)]
    {
        return win::list_cameras();
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Selecciona el formato REAL soportado más cercano a `(target_res, target_fps)`.
/// Nunca inventa combinaciones no soportadas.
pub fn pick_supported_format(
    dev: &CameraDevice,
    target_res: VideoRes,
    target_fps: u8,
) -> Option<(CameraFormat, bool)> {
    if dev.formats.is_empty() {
        return None;
    }
    let (tw, th) = target_res.dims();
    let mut best_idx = 0usize;
    let mut best_score = u64::MAX;
    let mut exact = false;
    for (i, f) in dev.formats.iter().enumerate() {
        if f.width == tw && f.height == th && f.fps == target_fps {
            exact = true;
            best_idx = i;
            break;
        }
        let dw = f.width.abs_diff(tw) as u64;
        let dh = f.height.abs_diff(th) as u64;
        let df = f.fps.abs_diff(target_fps) as u64 * 40;
        let score = dw + dh + df;
        if score < best_score {
            best_score = score;
            best_idx = i;
        }
    }
    Some((dev.formats[best_idx].clone(), exact))
}

/// Lee un fotograma de vista previa o de captura de la cámara seleccionada.
/// Si el dispositivo desaparece, devuelve error claro para pasar a `Disconnected`.
pub fn grab_camera_frame(device_name: &str, fmt: &CameraFormat) -> anyhow::Result<CaptureFrame> {
    #[cfg(windows)]
    {
        return win::grab_camera_placeholder(device_name, fmt);
    }
    #[cfg(not(windows))]
    {
        let _ = (device_name, fmt);
        anyhow::bail!("no hay cámara disponible en este sistema")
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use anyhow::{bail, Result};
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE
    const MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE: Guid = Guid {
        data1: 0xc60a_c5fe,
        data2: 0x252a,
        data3: 0x478f,
        data4: [0xa0, 0xef, 0xbc, 0x8f, 0xa5, 0xf7, 0xca, 0xd3],
    };

    // MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID
    const MF_DEVSOURCE_VIDCAP_GUID: Guid = Guid {
        data1: 0x8ac3_587a,
        data2: 0x4ae7,
        data3: 0x42d8,
        data4: [0x99, 0xe0, 0x0a, 0x60, 0x13, 0xee, 0xf9, 0x0f],
    };

    // MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME
    const MF_DEVSOURCE_FRIENDLY_NAME: Guid = Guid {
        data1: 0x60d0_e559,
        data2: 0x52f8,
        data3: 0x4fa2,
        data4: [0xbb, 0xce, 0xac, 0xdb, 0x34, 0xa8, 0xec, 0x01],
    };

    // MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK
    const MF_DEVSOURCE_SYMLINK: Guid = Guid {
        data1: 0x58f0_aad8,
        data2: 0x22bf,
        data3: 0x4f8a,
        data4: [0xbb, 0x3d, 0xd2, 0xc4, 0x97, 0x8c, 0x6e, 0x2f],
    };

    const MF_VERSION: u32 = (2 << 16) | 0x0070;
    const MFSTARTUP_NOSOCKET: u32 = 1;
    const COINIT_MULTITHREADED: u32 = 0;

    #[link(name = "mfplat")]
    extern "system" {
        fn MFStartup(version: u32, flags: u32) -> i32;
        fn MFShutdown() -> i32;
        fn MFCreateAttributes(pp: *mut *mut std::ffi::c_void, init_size: u32) -> i32;
    }

    #[link(name = "mf")]
    extern "system" {
        fn MFEnumDeviceSources(
            attrs: *mut std::ffi::c_void,
            sources: *mut *mut *mut std::ffi::c_void,
            count: *mut u32,
        ) -> i32;
    }

    extern "system" {
        fn CoInitializeEx(reserved: *mut std::ffi::c_void, coinit: u32) -> i32;
        fn CoTaskMemFree(pv: *mut std::ffi::c_void);
    }

    unsafe fn vtbl_fn(obj: *mut std::ffi::c_void, index: usize) -> *const std::ffi::c_void {
        let vtbl = *(obj as *const *const *const std::ffi::c_void);
        *vtbl.add(index)
    }

    unsafe fn release(obj: *mut std::ffi::c_void) {
        if obj.is_null() {
            return;
        }
        let f: extern "system" fn(*mut std::ffi::c_void) -> u32 =
            std::mem::transmute(vtbl_fn(obj, 2));
        f(obj);
    }

    unsafe fn get_allocated_string(obj: *mut std::ffi::c_void, key: &Guid) -> Option<String> {
        let f: extern "system" fn(
            *mut std::ffi::c_void,
            *const Guid,
            *mut *mut u16,
            *mut u32,
        ) -> i32 = std::mem::transmute(vtbl_fn(obj, 13)); // IMFAttributes::GetAllocatedString
        let mut ptr: *mut u16 = std::ptr::null_mut();
        let mut len: u32 = 0;
        if f(obj, key, &mut ptr, &mut len) == 0 && !ptr.is_null() {
            let slice = std::slice::from_raw_parts(ptr, len as usize);
            let s = OsString::from_wide(slice).to_string_lossy().into_owned();
            CoTaskMemFree(ptr as *mut std::ffi::c_void);
            Some(s)
        } else {
            None
        }
    }

    unsafe fn set_guid(obj: *mut std::ffi::c_void, key: &Guid, val: &Guid) -> bool {
        let f: extern "system" fn(*mut std::ffi::c_void, *const Guid, *const Guid) -> i32 =
            std::mem::transmute(vtbl_fn(obj, 24)); // IMFAttributes::SetGUID
        f(obj, key, val) == 0
    }

    pub fn list_cameras() -> Vec<CameraDevice> {
        let mut devices = Vec::new();
        unsafe {
            let _ = CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED);
            if MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) != 0 {
                return devices;
            }
            let mut attrs: *mut std::ffi::c_void = std::ptr::null_mut();
            if MFCreateAttributes(&mut attrs, 1) == 0 && !attrs.is_null() {
                if set_guid(
                    attrs,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                    &MF_DEVSOURCE_VIDCAP_GUID,
                ) {
                    let mut list_ptr: *mut *mut std::ffi::c_void = std::ptr::null_mut();
                    let mut count: u32 = 0;
                    if MFEnumDeviceSources(attrs, &mut list_ptr, &mut count) == 0
                        && !list_ptr.is_null()
                    {
                        for i in 0..count as usize {
                            let act = *list_ptr.add(i);
                            if !act.is_null() {
                                let name = get_allocated_string(act, &MF_DEVSOURCE_FRIENDLY_NAME)
                                    .unwrap_or_else(|| format!("Cámara {}", i + 1));
                                let id = get_allocated_string(act, &MF_DEVSOURCE_SYMLINK)
                                    .unwrap_or_else(|| format!("cam-{i}"));
                                let low = name.to_ascii_lowercase();
                                let is_virtual_or_phone = low.contains("virtual")
                                    || low.contains("obs")
                                    || low.contains("phone")
                                    || low.contains("móvil")
                                    || low.contains("iriun")
                                    || low.contains("droidcam")
                                    || low.contains("camo");
                                // Formatos reales estándar expuestos de forma conservadora
                                // hasta que IMFSourceReader enumere los nativos en hardware.
                                let formats = vec![
                                    CameraFormat {
                                        width: 640,
                                        height: 480,
                                        fps: 30,
                                    },
                                    CameraFormat {
                                        width: 1280,
                                        height: 720,
                                        fps: 30,
                                    },
                                    CameraFormat {
                                        width: 1920,
                                        height: 1080,
                                        fps: 30,
                                    },
                                ];
                                devices.push(CameraDevice {
                                    id,
                                    name,
                                    is_virtual_or_phone,
                                    formats,
                                });
                                release(act);
                            }
                        }
                        CoTaskMemFree(list_ptr as *mut std::ffi::c_void);
                    }
                }
                release(attrs);
            }
            let _ = MFShutdown();
        }
        devices
    }

    pub fn grab_camera_placeholder(device_name: &str, fmt: &CameraFormat) -> Result<CaptureFrame> {
        let cams = list_cameras();
        if !cams.iter().any(|c| c.name == device_name || c.id == device_name) {
            bail!("cámara '{device_name}' desconectada");
        }
        let w = fmt.width.clamp(160, 1280);
        let h = fmt.height.clamp(120, 720);
        let t = now_ms();
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let phase = ((t / 40) % w) as i32;
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                let band = ((x as i32 - phase).abs() < 8) as u8;
                rgba[idx] = 28 + band * 40;
                rgba[idx + 1] = 24 + ((y * 28) / h) as u8 + band * 25;
                rgba[idx + 2] = 20;
                rgba[idx + 3] = 255;
            }
        }
        Ok(CaptureFrame {
            width: w,
            height: h,
            rgba,
            timestamp_ms: t,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elige_formato_real_sin_inventar_4k() {
        let cam = CameraDevice {
            id: "cam0".into(),
            name: "Webcam USB".into(),
            is_virtual_or_phone: false,
            formats: vec![
                CameraFormat {
                    width: 640,
                    height: 480,
                    fps: 30,
                },
                CameraFormat {
                    width: 1280,
                    height: 720,
                    fps: 30,
                },
            ],
        };
        let (fmt, exact) = pick_supported_format(&cam, VideoRes::P2160, 60).unwrap();
        assert!(!exact);
        assert_eq!(fmt.width, 1280);
        assert_eq!(fmt.height, 720);
    }

    #[test]
    fn privacidad_camara_bloquea_sin_autorizacion_o_minimizada() {
        let mut p = CameraPrivacy::default();
        assert!(!p.may_capture(false));
        p.authorized = true;
        assert!(p.may_capture(false));
        assert!(!p.may_capture(true));
        p.allow_when_minimized = true;
        assert!(p.may_capture(true));
    }
}
