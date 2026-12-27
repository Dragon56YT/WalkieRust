//! Cámara por Media Foundation. Las DLL de MF se cargan SOLO al usar la cámara
//! (LoadLibrary): con la cámara apagada no ocupan ni un byte de RAM.
use crate::capture::{downscale, CamInfo, CapCtl, CapFrame};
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

unsafe fn sym(dll: &str, name: &[u8]) -> anyhow::Result<*const c_void> {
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
    run().unwrap_or_else(|e| {
        crate::log::error(&format!("cámara: {e:#}"));
        Vec::new()
    })
}

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// Lector en RGB32. Se elige el formato nativo más grande que no pase de
/// 1280×720 (menos RAM y menos latencia que capturar a 4K y reducir).
unsafe fn open(api: Api, id: &str) -> anyhow::Result<(IMFMediaSource, IMFSourceReader, u32, u32)> {
    let dev = devices(api)?
        .into_iter()
        .find(|d| text(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK) == id)
        .ok_or_else(|| anyhow::anyhow!("la cámara ya no está conectada"))?;
    let source: IMFMediaSource = dev.ActivateObject()?;
    let attrs = attributes(api)?;
    attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
    let mut raw = std::ptr::null_mut();
    (api.create_reader)(source.as_raw(), attrs.as_raw(), &mut raw).ok()?;
    let reader = IMFSourceReader::from_raw(raw);

    let mut best: Option<(u64, IMFMediaType)> = None;
    let mut i = 0;
    while let Ok(t) = reader.GetNativeMediaType(STREAM, i) {
        i += 1;
        let size = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
        let (w, h) = (size >> 32, size & 0xFFFF_FFFF);
        if w <= 1280 && h <= 720 && best.as_ref().is_none_or(|(a, _)| w * h > *a) {
            best = Some((w * h, t));
        }
    }
    if let Some((_, t)) = best {
        let _ = reader.SetCurrentMediaType(STREAM, None, &t);
    }
    let create_type: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT =
        std::mem::transmute(sym("mfplat.dll", b"MFCreateMediaType\0")?);
    let mut raw = std::ptr::null_mut();
    create_type(&mut raw).ok()?;
    let out = IMFMediaType::from_raw(raw);
    out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
    reader.SetCurrentMediaType(STREAM, None, &out)?;
    let size = reader
        .GetCurrentMediaType(STREAM)?
        .GetUINT64(&MF_MT_FRAME_SIZE)?;
    let (w, h) = ((size >> 32) as u32, size as u32);
    anyhow::ensure!(w > 0 && h > 0 && w <= 4096 && h <= 4096, "formato raro");
    Ok((source, reader, w, h))
}

/// BGRX con paso con signo → RGB de arriba a abajo. Lock2D da la primera fila
/// visible y el paso correcto aunque el búfer esté al revés.
unsafe fn to_rgb(sample: &IMFSample, w: u32, h: u32) -> anyhow::Result<Vec<u8>> {
    let buffer: IMF2DBuffer = sample.GetBufferByIndex(0)?.cast()?;
    let mut row0: *mut u8 = std::ptr::null_mut();
    let mut pitch = 0i32;
    buffer.Lock2D(&mut row0, &mut pitch)?;
    let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
    for y in 0..h as isize {
        let row = std::slice::from_raw_parts(row0.offset(y * pitch as isize), w as usize * 4);
        for px in row.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }
    }
    buffer.Unlock2D()?;
    Ok(rgb)
}

/// Abre la cámara en su propio hilo. Devuelve el error de apertura (ocupada,
/// permiso denegado…) en vez de fallar en silencio.
pub fn start(
    id: String,
    max_w: u32,
    max_h: u32,
    period: Duration,
    tx: SyncSender<CapFrame>,
    ctl: Arc<CapCtl>,
) -> anyhow::Result<()> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let worker_ctl = ctl.clone();
    std::thread::Builder::new()
        .name("cam-mf".into())
        .stack_size(384 * 1024)
        .spawn(move || unsafe {
            let (source, reader, w, h) = match init().and_then(|api| open(api, &id)) {
                Ok(x) => {
                    let _ = ready_tx.send(Ok(()));
                    x
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("{e:#}")));
                    return;
                }
            };
            let t0 = Instant::now();
            let mut next = t0;
            while !worker_ctl.stopped() {
                let mut flags = 0u32;
                let mut sample: Option<IMFSample> = None;
                if let Err(e) =
                    reader.ReadSample(STREAM, 0, None, Some(&mut flags), None, Some(&mut sample))
                {
                    crate::log::error(&format!("cámara: lectura fallida: {e}"));
                    break;
                }
                let Some(sample) = sample else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let now = Instant::now();
                if now < next {
                    continue; // más rápido que lo pedido: se descarta sin copiar
                }
                next = (next + period).max(now);
                if let Ok(rgb) = to_rgb(&sample, w, h) {
                    let frame = CapFrame {
                        w,
                        h,
                        rgb,
                        t_us: t0.elapsed().as_micros() as u64,
                    };
                    let _ = tx.try_send(downscale(&frame, max_w, max_h));
                }
            }
            let _ = source.Shutdown(); // apaga el LED ya
        })?;
    ready_rx
        .recv_timeout(Duration::from_secs(8))
        .map_err(|_| {
            ctl.stop();
            anyhow::anyhow!("la cámara no responde")
        })?
        .map_err(|e| anyhow::anyhow!(e))
}
