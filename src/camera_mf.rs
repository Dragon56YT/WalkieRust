//! Cámara por Media Foundation. Las DLL de MF se cargan SOLO al usar la cámara
//! (LoadLibrary): con la cámara apagada no ocupan ni un byte de RAM.
use crate::capture::{downscale_into, CamInfo, CapCtl, CapFrame};
use std::ffi::c_void;
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{Interface, GUID, HRESULT, PWSTR};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}

type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type CreateAttrs = unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT;
type EnumDevs = unsafe extern "system" fn(*mut c_void, *mut *mut *mut c_void, *mut u32) -> HRESULT;
type CreateReader =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;

#[derive(Clone, Copy)]
struct Api {
    create_attrs: CreateAttrs,
    enum_devs: EnumDevs,
    create_reader: CreateReader,
}

pub(crate) unsafe fn sym(dll: &str, name: &[u8]) -> anyhow::Result<*const c_void> {
    let wide: Vec<u16> = dll.encode_utf16().chain([0]).collect();
    let module = LoadLibraryW(wide.as_ptr());
    let p = if module == 0 {
        std::ptr::null()
    } else {
        GetProcAddress(module, name.as_ptr())
    };
    anyhow::ensure!(!p.is_null(), "Media Foundation no disponible ({dll})");
    Ok(p)
}

/// Inicia COM y MF en el hilo llamador y resuelve las funciones.
unsafe fn init() -> anyhow::Result<Api> {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let startup: Startup = std::mem::transmute(sym("mfplat.dll", b"MFStartup\0")?);
    // MF_VERSION, MFSTARTUP_LITE (sin sockets)
    startup(0x0002_0070, 1).ok()?;
    Ok(Api {
        create_attrs: std::mem::transmute(sym("mfplat.dll", b"MFCreateAttributes\0")?),
        enum_devs: std::mem::transmute(sym("mf.dll", b"MFEnumDeviceSources\0")?),
        create_reader: std::mem::transmute(sym(
            "mfreadwrite.dll",
            b"MFCreateSourceReaderFromMediaSource\0",
        )?),
    })
}

unsafe fn attributes(api: Api) -> anyhow::Result<IMFAttributes> {
    let mut raw = std::ptr::null_mut();
    (api.create_attrs)(&mut raw, 2).ok()?;
    Ok(IMFAttributes::from_raw(raw))
}

unsafe fn text(dev: &IMFActivate, key: &GUID) -> String {
    let mut p = PWSTR::null();
    let mut len = 0u32;
    if dev.GetAllocatedString(key, &mut p, &mut len).is_err() || p.is_null() {
        return String::new();
    }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const c_void));
    s
}

unsafe fn devices(api: Api) -> anyhow::Result<Vec<IMFActivate>> {
    let attrs = attributes(api)?;
    attrs.SetGUID(
        &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
        &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    )?;
    let mut list: *mut *mut c_void = std::ptr::null_mut();
    let mut count = 0u32;
    (api.enum_devs)(attrs.as_raw(), &mut list, &mut count).ok()?;
    if list.is_null() {
        return Ok(Vec::new());
    }
    let out = (0..count as usize)
        .map(|i| IMFActivate::from_raw(*list.add(i)))
        .collect();
    CoTaskMemFree(Some(list as *const c_void));
    Ok(out)
}

/// Solo nombres: NO se abre ningún dispositivo (no se enciende el LED al
/// abrir el diálogo).
pub fn list() -> Vec<CamInfo> {
    let run = || -> anyhow::Result<Vec<CamInfo>> {
        unsafe {
            let api = init()?;
            Ok(devices(api)?
                .iter()
                .map(|d| CamInfo {
                    id: text(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK),
                    name: text(d, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME),
                    caps: Vec::new(),
                })
                .collect())
        }
    };
    run()
        .unwrap_or_else(|e| {
            crate::log::error(&format!("cámara: {e:#}"));
            Vec::new()
        })
        .into_iter()
        .filter(|c| !c.id.is_empty())
        .collect()
}

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

#[derive(Clone, Copy)]
enum CamFmt {
    Rgb32,
    Nv12,
    Yuy2,
}

/// Abre la cámara. Intenta RGB32 primero (conversión de MF) y si el driver
/// del portátil lo rechaza, cae limpiamente a NV12 o YUY2 nativos.
unsafe fn open(
    api: Api,
    id: &str,
) -> anyhow::Result<(IMFMediaSource, IMFSourceReader, u32, u32, CamFmt)> {
    let dev = devices(api)?
        .into_iter()
        .find(|d| text(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK) == id)
        .ok_or_else(|| anyhow::anyhow!("la cámara ya no está conectada"))?;
    let source: IMFMediaSource = dev.ActivateObject()?;
    let attrs = attributes(api)?;
    let _ = attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);
    let mut raw = std::ptr::null_mut();
    (api.create_reader)(source.as_raw(), attrs.as_raw(), &mut raw).ok()?;
    let reader = IMFSourceReader::from_raw(raw);

    let mut best: Option<(u64, IMFMediaType)> = None;
    let mut i = 0;
    while let Ok(t) = reader.GetNativeMediaType(STREAM, i) {
        i += 1;
        let size = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
        let (w, h) = (size >> 32, size & 0xFFFF_FFFF);
        if w > 0 && h > 0 && w <= 1280 && h <= 720 && best.as_ref().is_none_or(|(a, _)| w * h > *a)
        {
            best = Some((w * h, t));
        }
    }
    if let Some((_, t)) = best {
        let _ = reader.SetCurrentMediaType(STREAM, None, &t);
    }
    let create_type: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT =
        std::mem::transmute(sym("mfplat.dll", b"MFCreateMediaType\0")?);

    let mut chosen = None;
    for (guid, fmt) in [
        (MFVideoFormat_RGB32, CamFmt::Rgb32),
        (MFVideoFormat_NV12, CamFmt::Nv12),
        (MFVideoFormat_YUY2, CamFmt::Yuy2),
    ] {
        let mut raw_t = std::ptr::null_mut();
        if create_type(&mut raw_t).is_err() || raw_t.is_null() {
            continue;
        }
        let out = IMFMediaType::from_raw(raw_t);
        let _ = out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
        let _ = out.SetGUID(&MF_MT_SUBTYPE, &guid);
        if reader.SetCurrentMediaType(STREAM, None, &out).is_ok() {
            chosen = Some(fmt);
            break;
        }
    }
    let fmt = chosen.ok_or_else(|| {
        anyhow::anyhow!("la cámara no ofrece un formato de vídeo compatible (RGB32/NV12/YUY2)")
    })?;
    let cur = reader.GetCurrentMediaType(STREAM)?;
    let size = cur.GetUINT64(&MF_MT_FRAME_SIZE)?;
    let (w, h) = ((size >> 32) as u32, size as u32);
    anyhow::ensure!(w > 0 && h > 0 && w <= 4096 && h <= 4096, "formato raro");
    let fmt_name = match fmt {
        CamFmt::Rgb32 => "RGB32",
        CamFmt::Nv12 => "NV12",
        CamFmt::Yuy2 => "YUY2",
    };
    crate::log::info(&format!("cámara: abierta en {w}×{h} ({fmt_name})"));
    Ok((source, reader, w, h, fmt))
}

/// Convierte una muestra de cámara (RGB32, NV12 o YUY2) a RGB8 de arriba a abajo.
/// Soporta tanto `IMF2DBuffer` como búfer contiguo plano (común en portátiles).
unsafe fn to_rgb(sample: &IMFSample, w: u32, h: u32, fmt: CamFmt) -> anyhow::Result<Vec<u8>> {
    let (uw, uh) = (w as usize, h as usize);
    let buf0 = sample.GetBufferByIndex(0)?;
    match fmt {
        CamFmt::Rgb32 => {
            if let Ok(b2d) = buf0.cast::<IMF2DBuffer>() {
                let mut row0: *mut u8 = std::ptr::null_mut();
                let mut pitch = 0i32;
                b2d.Lock2D(&mut row0, &mut pitch)?;
                let mut rgb = vec![0u8; uw * uh * 3];
                for y in 0..uh as isize {
                    let row = std::slice::from_raw_parts(row0.offset(y * pitch as isize), uw * 4);
                    let dst_row = &mut rgb[(y as usize) * uw * 3..(y as usize + 1) * uw * 3];
                    for (px, dst) in row
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(dst_row.chunks_exact_mut(3))
                    {
                        dst[0] = px[2];
                        dst[1] = px[1];
                        dst[2] = px[0];
                    }
                }
                b2d.Unlock2D()?;
                Ok(rgb)
            } else {
                let cbuf = sample.ConvertToContiguousBuffer()?;
                let mut p = std::ptr::null_mut();
                let mut len = 0u32;
                cbuf.Lock(&mut p, None, Some(&mut len))?;
                let need = uw * uh * 4;
                let res = if (len as usize) >= need {
                    let data = std::slice::from_raw_parts(p, need);
                    let mut rgb = vec![0u8; uw * uh * 3];
                    for (px, dst) in data.as_chunks::<4>().0.iter().zip(rgb.chunks_exact_mut(3)) {
                        dst[0] = px[2];
                        dst[1] = px[1];
                        dst[2] = px[0];
                    }
                    Ok(rgb)
                } else {
                    Err(anyhow::anyhow!("búfer RGB32 incompleto"))
                };
                cbuf.Unlock()?;
                res
            }
        }
        CamFmt::Nv12 => {
            let cbuf = sample.ConvertToContiguousBuffer()?;
            let mut p = std::ptr::null_mut();
            let mut len = 0u32;
            cbuf.Lock(&mut p, None, Some(&mut len))?;
            let data = std::slice::from_raw_parts(p, len as usize);
            let out = crate::yuv::nv12_to_rgb(data, uw, uh, uw, uh);
            cbuf.Unlock()?;
            out.ok_or_else(|| anyhow::anyhow!("frame NV12 inválido"))
        }
        CamFmt::Yuy2 => {
            let cbuf = sample.ConvertToContiguousBuffer()?;
            let mut p = std::ptr::null_mut();
            let mut len = 0u32;
            cbuf.Lock(&mut p, None, Some(&mut len))?;
            let need = uw * uh * 2;
            let res = if (len as usize) >= need {
                let data = std::slice::from_raw_parts(p, need);
                let mut rgb = vec![0u8; uw * uh * 3];
                let clamp = |v: i32| ((v + 128) >> 8).clamp(0, 255) as u8;
                for (pair, dst) in data.chunks_exact(4).zip(rgb.chunks_exact_mut(6)) {
                    let y0 = 298 * (pair[0] as i32 - 16);
                    let u = pair[1] as i32 - 128;
                    let y1 = 298 * (pair[2] as i32 - 16);
                    let v = pair[3] as i32 - 128;
                    dst[0] = clamp(y0 + 409 * v);
                    dst[1] = clamp(y0 - 100 * u - 208 * v);
                    dst[2] = clamp(y0 + 516 * u);
                    dst[3] = clamp(y1 + 409 * v);
                    dst[4] = clamp(y1 - 100 * u - 208 * v);
                    dst[5] = clamp(y1 + 516 * u);
                }
                Ok(rgb)
            } else {
                Err(anyhow::anyhow!("frame YUY2 incompleto"))
            };
            cbuf.Unlock()?;
            res
        }
    }
}

/// Último error de cámara (para mostrarlo al usuario en un toast).
static LAST_ERR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn take_last_error() -> Option<String> {
    LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Abre y lee la cámara en su propio hilo.
pub fn start(
    id: String,
    max_w: u32,
    max_h: u32,
    period: Duration,
    tx: SyncSender<CapFrame>,
    ctl: Arc<CapCtl>,
) -> anyhow::Result<()> {
    *LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()) = None;
    // No se espera a que abra: tarda segundos y bloquearía el hilo de la
    // llamada. Si falla, `tx` se cierra y la sesión queda como terminada.
    std::thread::Builder::new()
        .name("cam-mf".into())
        .stack_size(512 * 1024)
        .spawn(move || unsafe {
            let (source, reader, w, h, fmt) = match init().and_then(|api| open(api, &id)) {
                Ok(x) => x,
                Err(e) => {
                    let msg = format!("{e:#}");
                    crate::log::error(&format!("cámara: {msg}"));
                    *LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
                    return;
                }
            };
            let t0 = Instant::now();
            let mut next = t0;
            let mut warm_misses = 0u32;
            while !ctl.stopped() {
                let mut flags = 0u32;
                let mut sample: Option<IMFSample> = None;
                if let Err(e) =
                    reader.ReadSample(STREAM, 0, None, Some(&mut flags), None, Some(&mut sample))
                {
                    let msg = format!("lectura fallida: {e}");
                    crate::log::error(&format!("cámara: {msg}"));
                    *LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
                    break;
                }
                // error o fin de flujo (cámara desenchufada): terminar
                let fatal = MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0;
                if flags & fatal as u32 != 0 {
                    let msg = "la cámara dejó de enviar vídeo o se desconectó".to_string();
                    crate::log::error(&format!("cámara: {msg} (flags={flags:#x})"));
                    *LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
                    break;
                }
                let Some(sample) = sample else {
                    warm_misses += 1;
                    if warm_misses > 400 {
                        // ~2 s sin ni un frame (cámara ocupada/bloqueada)
                        let msg = "la cámara no entregó imagen (¿ocupada por otra app o bloqueada en privacidad?)".to_string();
                        crate::log::error(&format!("cámara: {msg}"));
                        *LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                warm_misses = 0;
                let now = Instant::now();
                if now < next {
                    continue; // más rápido que lo pedido: se descarta sin copiar
                }
                next = (next + period).max(now);
                match to_rgb(&sample, w, h, fmt) {
                    Ok(rgb) => {
                        ctl.frames.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let frame = CapFrame {
                            w,
                            h,
                            rgb,
                            t_us: t0.elapsed().as_micros() as u64,
                        };
                        let _ = tx.try_send(downscale_into(frame, max_w, max_h));
                    }
                    Err(e) => {
                        let msg = format!("no se pudo leer el frame: {e:#}");
                        crate::log::error(&format!("cámara: {msg}"));
                        *LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
                        break;
                    }
                }
            }
            let _ = source.Shutdown(); // apaga el LED ya
        })?;
    Ok(())
}
