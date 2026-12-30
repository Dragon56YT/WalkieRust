//! H.264 con Media Foundation: codificador por hardware (MFT asíncrono) con
//! respaldo por software, y decodificador de Windows. Todo en modo baja latencia.
use crate::camera_mf::sym;
use crate::yuv;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};
use windows::core::{Interface, GUID, HRESULT};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

const SW_ENCODER: GUID = GUID::from_u128(0x6ca50344_051a_4ded_9779_a43305165e35);
const SW_DECODER: GUID = GUID::from_u128(0x62ce7e72_4c71_4d20_b15d_452831a87d9d);
const NEED_INPUT: u32 = 601;
const HAVE_OUTPUT: u32 = 602;

type Create = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type CreateBuffer = unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT;
type EnumEx = unsafe extern "system" fn(
    GUID,
    u32,
    *const MFT_REGISTER_TYPE_INFO,
    *const MFT_REGISTER_TYPE_INFO,
    *mut *mut *mut c_void,
    *mut u32,
) -> HRESULT;

unsafe fn startup() -> anyhow::Result<()> {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let start: unsafe extern "system" fn(u32, u32) -> HRESULT =
        std::mem::transmute(sym("mfplat.dll", b"MFStartup\0")?);
    start(0x0002_0070, 1).ok()?;
    Ok(())
}

unsafe fn create<T: Interface>(name: &[u8]) -> anyhow::Result<T> {
    let f: Create = std::mem::transmute(sym("mfplat.dll", name)?);
    let mut raw = std::ptr::null_mut();
    f(&mut raw).ok()?;
    Ok(T::from_raw(raw))
}

unsafe fn sample_with(size: u32, data: Option<&[u8]>) -> anyhow::Result<IMFSample> {
    let f: CreateBuffer = std::mem::transmute(sym("mfplat.dll", b"MFCreateMemoryBuffer\0")?);
    let mut raw = std::ptr::null_mut();
    f(size.max(1), &mut raw).ok()?;
    let buffer = IMFMediaBuffer::from_raw(raw);
    if let Some(data) = data {
        let mut p = std::ptr::null_mut();
        buffer.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(data.len() as u32)?;
    }
    let sample: IMFSample = create(b"MFCreateSample\0")?;
    sample.AddBuffer(&buffer)?;
    Ok(sample)
}

unsafe fn bytes_of(sample: &IMFSample) -> anyhow::Result<Vec<u8>> {
    let buffer = sample.ConvertToContiguousBuffer()?;
    let mut p = std::ptr::null_mut();
    let mut len = 0u32;
    buffer.Lock(&mut p, None, Some(&mut len))?;
    let out = std::slice::from_raw_parts(p, len as usize).to_vec();
    buffer.Unlock()?;
    Ok(out)
}

unsafe fn video_type(sub: &GUID, w: u32, h: u32, fps: u32) -> anyhow::Result<IMFMediaType> {
    let t: IMFMediaType = create(b"MFCreateMediaType\0")?;
    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    t.SetGUID(&MF_MT_SUBTYPE, sub)?;
    t.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
    t.SetUINT64(&MF_MT_FRAME_RATE, (fps as u64) << 32 | 1)?;
    t.SetUINT32(&MF_MT_INTERLACE_MODE, 2)?; // progresivo
    Ok(t)
}

/// Un paso de `ProcessOutput`.
enum Out {
    Sample(IMFSample),
    NeedMore,
    FormatChanged,
}

unsafe fn pull(mft: &IMFTransform) -> anyhow::Result<Out> {
    let info = mft.GetOutputStreamInfo(0)?;
    // 0x100 / 0x200: el MFT pone (o puede poner) sus propias muestras
    let own = info.dwFlags & 0x300 != 0;
    let sample = if own {
        None
    } else {
        Some(sample_with(info.cbSize.max(1 << 16), None)?)
    };
    let mut data = [MFT_OUTPUT_DATA_BUFFER {
        dwStreamID: 0,
        pSample: ManuallyDrop::new(sample),
        dwStatus: 0,
        pEvents: ManuallyDrop::new(None),
    }];
    let mut status = 0u32;
    let result = mft.ProcessOutput(0, &mut data, &mut status);
    let sample = ManuallyDrop::take(&mut data[0].pSample);
    drop(ManuallyDrop::take(&mut data[0].pEvents));
    match result {
        Ok(()) => sample
            .map(Out::Sample)
            .ok_or_else(|| anyhow::anyhow!("sin muestra")),
        Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Out::NeedMore),
        Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => Ok(Out::FormatChanged),
        Err(e) => Err(e.into()),
    }
}

unsafe fn low_latency(mft: &IMFTransform) {
    if let Ok(a) = mft.GetAttributes() {
        let _ = a.SetUINT32(&MF_LOW_LATENCY, 1);
    }
}

pub struct Encoder {
    mft: IMFTransform,
    events: Option<IMFMediaEventGenerator>,
    credits: u32,
    pub w: u32,
    pub h: u32,
    frame_100ns: i64,
    last_time: i64,
    header: Vec<u8>,
    nv12: Vec<u8>,
    pub hardware: bool,
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
    }
}

unsafe fn hardware_mft() -> anyhow::Result<IMFTransform> {
    let enum_ex: EnumEx = std::mem::transmute(sym("mfplat.dll", b"MFTEnumEx\0")?);
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut list: *mut *mut c_void = std::ptr::null_mut();
    let mut count = 0u32;
    // MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER
    enum_ex(
        MFT_CATEGORY_VIDEO_ENCODER,
        0x04 | 0x40,
        &input,
        &output,
        &mut list,
        &mut count,
    )
    .ok()?;
    anyhow::ensure!(!list.is_null(), "sin codificador por hardware");
    let all: Vec<IMFActivate> = (0..count as usize)
        .map(|i| IMFActivate::from_raw(*list.add(i)))
        .collect();
    CoTaskMemFree(Some(list as *const c_void));
    all.iter()
        .find_map(|a| a.ActivateObject::<IMFTransform>().ok())
        .ok_or_else(|| anyhow::anyhow!("sin codificador por hardware"))
}

impl Encoder {
    /// `w`/`h` múltiplos de 16 (así el decodificador no añade relleno).
    pub fn new(w: u32, h: u32, fps: u32, bitrate: u32, hardware: bool) -> anyhow::Result<Self> {
        unsafe {
            startup()?;
            let mft: IMFTransform = if hardware {
                hardware_mft()?
            } else {
                CoCreateInstance(&SW_ENCODER, None, CLSCTX_INPROC_SERVER)?
            };
            let mut events = None;
            if hardware {
                mft.GetAttributes()?
                    .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                events = Some(mft.cast::<IMFMediaEventGenerator>()?);
            }
            low_latency(&mft);
            let out = video_type(&MFVideoFormat_H264, w, h, fps)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, 66)?; // baseline: sin B-frames
            out.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, fps.max(15))?; // IDR cada ~1 s
            mft.SetOutputType(0, &out, 0)?;
            mft.SetInputType(0, &video_type(&MFVideoFormat_NV12, w, h, fps)?, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Self {
                mft,
                events,
                credits: 0,
                w,
                h,
                frame_100ns: 10_000_000 / fps.max(1) as i64,
                last_time: -1,
                header: Vec::new(),
                nv12: Vec::new(),
                hardware,
            })
        }
    }

    /// Codifica un frame RGB (`stride` en píxeles). Devuelve 0 o más unidades.
    pub fn encode(&mut self, rgb: &[u8], stride: usize, t_us: u64) -> anyhow::Result<Vec<Vec<u8>>> {
        let (w, h) = (self.w as usize, self.h as usize);
        yuv::rgb_to_nv12(rgb, stride, w, h, &mut self.nv12);
        unsafe {
            let sample = sample_with(self.nv12.len() as u32, Some(&self.nv12))?;
            let raw_t = t_us as i64 * 10;
            let sample_t = if self.last_time < 0 {
                raw_t.max(0)
            } else {
                raw_t.max(self.last_time + self.frame_100ns)
            };
            self.last_time = sample_t;
            sample.SetSampleTime(sample_t)?;
            sample.SetSampleDuration(self.frame_100ns)?;
            let mut out = Vec::new();
            if self.events.is_none() {
                self.mft.ProcessInput(0, &sample, 0)?;
                while self.collect(&mut out)? {}
                return Ok(out);
            }
            // asíncrono: esperar turno, entregar y recoger (cede primero para sub-ms en HW)
            let deadline = Instant::now() + Duration::from_millis(1500);
            let mut spins = 0u8;
            while self.credits == 0 {
                self.event(&mut out, deadline, &mut spins)?;
            }
            self.mft.ProcessInput(0, &sample, 0)?;
            self.credits -= 1;
            spins = 0;
            while out.is_empty() && self.credits == 0 {
                self.event(&mut out, deadline, &mut spins)?;
            }
            Ok(out)
        }
    }

    unsafe fn event(
        &mut self,
        out: &mut Vec<Vec<u8>>,
        deadline: Instant,
        spins: &mut u8,
    ) -> anyhow::Result<()> {
        let Some(events) = self.events.clone() else {
            return Ok(());
        };
        match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
            Ok(e) => {
                *spins = 0;
                match e.GetType()? {
                    NEED_INPUT => self.credits += 1,
                    HAVE_OUTPUT => while self.collect(out)? {},
                    _ => {}
                }
            }
            Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                anyhow::ensure!(Instant::now() < deadline, "el codificador no responde");
                if *spins < 3 {
                    *spins += 1;
                    std::thread::yield_now();
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    unsafe fn collect(&mut self, out: &mut Vec<Vec<u8>>) -> anyhow::Result<bool> {
        match pull(&self.mft)? {
            Out::Sample(s) => {
                let mut data = bytes_of(&s)?;
                // Si este paquete ya trae SPS/PPS, lo guardamos como respaldo.
                if yuv::has_nal(&data, 7) {
                    if let Some(idr_pos) = find_nal(&data, 5) {
                        if idr_pos > 0 && self.header.is_empty() {
                            self.header = data[..idr_pos].to_vec();
                        }
                    }
                }
                // Cada IDR debe llevar SPS/PPS: quien llega tarde empieza ahí.
                if yuv::has_nal(&data, 5) && !yuv::has_nal(&data, 7) {
                    if self.header.is_empty() {
                        if let Ok(t) = self.mft.GetOutputCurrentType(0) {
                            if let Ok(size) = t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) {
                                let mut blob = vec![0u8; size as usize];
                                if t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut blob, None)
                                    .is_ok()
                                {
                                    self.header = blob;
                                }
                            }
                        }
                    }
                    if !self.header.is_empty() {
                        data.splice(0..0, self.header.iter().copied());
                    }
                }
                out.push(data);
                Ok(true)
            }
            Out::NeedMore => Ok(false),
            Out::FormatChanged => {
                let t = self.mft.GetOutputAvailableType(0, 0)?;
                self.mft.SetOutputType(0, &t, 0)?;
                Ok(true)
            }
        }
    }
}

pub struct Decoder {
    mft: IMFTransform,
    time: i64,
}

/// Frame decodificado: ancho, alto y RGB.
pub type Picture = (u32, u32, Vec<u8>);

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
    }
}

fn find_nal(data: &[u8], kind: u8) -> Option<usize> {
    let mut i = 0;
    while i + 4 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 && (data[i + 3] & 0x1F) == kind {
            // Incluir el cuarto cero de start code `00 00 00 01` si existe
            return Some(if i > 0 && data[i - 1] == 0 { i - 1 } else { i });
        }
        i += 1;
    }
    None
}

impl Decoder {
    pub fn new() -> anyhow::Result<Self> {
        unsafe {
            startup()?;
            let mft: IMFTransform = CoCreateInstance(&SW_DECODER, None, CLSCTX_INPROC_SERVER)?;
            low_latency(&mft);
            let input: IMFMediaType = create(b"MFCreateMediaType\0")?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            mft.SetInputType(0, &input, 0)?;
            let me = Self { mft, time: 0 };
            me.choose_output()?;
            me.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            me.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(me)
        }
    }

    unsafe fn choose_output(&self) -> anyhow::Result<()> {
        let mut i = 0;
        loop {
            let t = self.mft.GetOutputAvailableType(0, i)?;
            if t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                self.mft.SetOutputType(0, &t, 0)?;
                return Ok(());
            }
            i += 1;
        }
    }

    pub fn decode(&mut self, unit: &[u8]) -> anyhow::Result<Option<Picture>> {
        unsafe {
            let sample = sample_with(unit.len() as u32, Some(unit))?;
            self.time += 333_333;
            sample.SetSampleTime(self.time)?;
            self.mft.ProcessInput(0, &sample, 0)?;
            let mut picture = None;
            for _ in 0..8 {
                match pull(&self.mft)? {
                    Out::NeedMore => break,
                    Out::FormatChanged => self.choose_output()?,
                    Out::Sample(s) => {
                        let t = self.mft.GetOutputCurrentType(0)?;
                        let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
                        let (w, h) = ((size >> 32) as usize, size as u32 as usize);
                        anyhow::ensure!(w <= 4096 && h <= 4096, "tamaño raro");
                        let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w, |s| s as usize);
                        picture = yuv::nv12_to_rgb(&bytes_of(&s)?, stride, h, w, h)
                            .map(|rgb| (w as u32, h as u32, rgb));
                    }
                }
            }
            Ok(picture)
        }
    }
}
