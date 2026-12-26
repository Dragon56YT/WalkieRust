//! WalkieRust Beta 0.11 — Fase 4: Codificación, decodificación y calidad adaptativa.
//! Codec puro en Rust con 0 dependencias nuevas:
//! - Keyframe (`codec = 1`): PNG rápido (excelente nitidez de texto en escritorio).
//! - Delta (`codec = 2`): mosaico de bloques 32×32 (solo envía bloques modificados).
//! - Detector honesto de encoders hardware Windows (NVENC / Intel QSV / AMD AMF).
//! - Control adaptativo automático de resolución y FPS según CPU/red.

use crate::capture::{downscale_rgba, CaptureFrame};
use crate::media_contract::{StreamKind, VideoPacket, VideoRes};
use std::io::Cursor;

pub const CODEC_PNG_KEY: u8 = 1;
pub const CODEC_DELTA_TILES: u8 = 2;
const TILE: usize = 32;

/// Encoders hardware detectables en el sistema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwEncoderKind {
    Nvenc,
    QuickSync,
    Amf,
    SoftwareTile,
}

impl HwEncoderKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nvenc => "NVIDIA NVENC",
            Self::QuickSync => "Intel Quick Sync",
            Self::Amf => "AMD AMF",
            Self::SoftwareTile => "SW Tile/PNG",
        }
    }
}

/// Detecta disponibilidad de drivers NVENC / QSV / AMF en Windows.
/// Nota honesta: el pipeline actual usa `SoftwareTile` hasta vincular SDK nativo HW.
pub fn probe_hw_encoders() -> Vec<HwEncoderKind> {
    #[cfg(windows)]
    {
        extern "system" {
            fn LoadLibraryW(name: *const u16) -> isize;
            fn FreeLibrary(h: isize) -> i32;
        }
        fn has_dll(dll: &str) -> bool {
            let wide: Vec<u16> = dll.encode_utf16().chain(std::iter::once(0)).collect();
            let h = unsafe { LoadLibraryW(wide.as_ptr()) };
            if h != 0 {
                unsafe { FreeLibrary(h) };
                true
            } else {
                false
            }
        }
        let mut found = Vec::new();
        if has_dll("nvEncodeAPI64.dll") {
            found.push(HwEncoderKind::Nvenc);
        }
        if has_dll("libvpl.dll") || has_dll("libmfx64.dll") {
            found.push(HwEncoderKind::QuickSync);
        }
        if has_dll("amfrt64.dll") {
            found.push(HwEncoderKind::Amf);
        }
        if found.is_empty() {
            found.push(HwEncoderKind::SoftwareTile);
        }
        found
    }
    #[cfg(not(windows))]
    {
        vec![HwEncoderKind::SoftwareTile]
    }
}

pub fn hw_available_label() -> String {
    let list = probe_hw_encoders();
    list.iter()
        .map(|k| k.label())
        .collect::<Vec<_>>()
        .join(" / ")
}

/// Control adaptativo de resolución y FPS para mantener voz prioritaria.
#[derive(Clone, Debug)]
pub struct AdaptiveQuality {
    pub auto: bool,
    pub target_res: VideoRes,
    pub target_fps: u8,
    pub effective_res: VideoRes,
    pub effective_fps: u8,
    pub target_kbps: u32,
    pub warning: Option<String>,
    bad_streak: u8,
    good_streak: u8,
}

impl AdaptiveQuality {
    pub fn new(auto: bool, res: VideoRes, fps: u8, kbps: u32) -> Self {
        let fps = normalize_fps(fps);
        Self {
            auto,
            target_res: res,
            target_fps: fps,
            effective_res: res,
            effective_fps: fps,
            target_kbps: kbps.max(300),
            warning: None,
            bad_streak: 0,
            good_streak: 0,
        }
    }

    pub fn set_target(&mut self, auto: bool, res: VideoRes, fps: u8, kbps: u32) {
        self.auto = auto;
        self.target_res = res;
        self.target_fps = normalize_fps(fps);
        self.effective_res = res;
        self.effective_fps = self.target_fps;
        self.target_kbps = kbps.max(300);
        self.warning = None;
        self.bad_streak = 0;
        self.good_streak = 0;
    }

    /// Alimenta el controlador con tiempo de codificación real y pérdida de red.
    pub fn update(&mut self, encode_ms: f32, loss_pct: f32, rtt_ms: f32) {
        let budget_ms = 1000.0 / self.effective_fps.max(15) as f32;
        let overloaded = encode_ms > budget_ms * 0.78 || loss_pct > 5.0 || rtt_ms > 220.0;
        let healthy = encode_ms < budget_ms * 0.42 && loss_pct < 1.5 && rtt_ms < 120.0;

        if overloaded {
            self.good_streak = 0;
            self.bad_streak = self.bad_streak.saturating_add(1);
            if !self.auto {
                self.warning = Some(format!(
                    "Calidad {} @ {} FPS exigente (enc {:.1} ms, loss {:.1}%)",
                    self.effective_res.label(),
                    self.effective_fps,
                    encode_ms,
                    loss_pct
                ));
                return;
            }
            if self.bad_streak >= 3 {
                self.bad_streak = 0;
                if self.effective_fps > 30 {
                    self.effective_fps = 30;
                } else if self.effective_fps > 15 {
                    self.effective_fps = 15;
                } else if let Some(down) = self.effective_res.step_down() {
                    self.effective_res = down;
                }
                if self.effective_res != self.target_res || self.effective_fps != self.target_fps {
                    self.warning = Some(format!(
                        "Calidad adaptada a {} @ {} FPS",
                        self.effective_res.label(),
                        self.effective_fps
                    ));
                }
            }
        } else if healthy {
            self.bad_streak = 0;
            if self.auto {
                self.good_streak = self.good_streak.saturating_add(1);
                if self.good_streak >= 10 {
                    self.good_streak = 0;
                    if (self.effective_res as u8) < (self.target_res as u8) {
                        if let Some(up) = self.effective_res.step_up() {
                            self.effective_res = up;
                        }
                    } else if self.effective_fps < self.target_fps {
                        self.effective_fps = if self.effective_fps < 30 { 30 } else { 60 };
                        self.effective_fps = self.effective_fps.min(self.target_fps);
                    }
                    if self.effective_res == self.target_res
                        && self.effective_fps == self.target_fps
                    {
                        self.warning = None;
                    }
                }
            } else {
                self.warning = None;
            }
        }
    }
}

pub fn normalize_fps(fps: u8) -> u8 {
    if fps >= 45 {
        60
    } else if fps >= 22 {
        30
    } else {
        15
    }
}

/// Codificador de fotogramas con estado de referencia para delta tiles.
pub struct FrameEncoder {
    prev_w: u32,
    prev_h: u32,
    prev_rgba: Vec<u8>,
    seq: u32,
    since_key: u32,
}

impl Default for FrameEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameEncoder {
    pub fn new() -> Self {
        Self {
            prev_w: 0,
            prev_h: 0,
            prev_rgba: Vec::new(),
            seq: 0,
            since_key: 0,
        }
    }

    pub fn reset(&mut self) {
        self.prev_w = 0;
        self.prev_h = 0;
        self.prev_rgba.clear();
        self.since_key = 0;
    }

    /// Codifica un frame a la resolución objetivo. Devuelve `None` si la pantalla
    /// no cambió nada respecto al frame anterior (0 ancho de banda en escritorio quieto).
    pub fn encode(
        &mut self,
        kind: StreamKind,
        frame: &CaptureFrame,
        target_res: VideoRes,
        force_key: bool,
    ) -> anyhow::Result<Option<VideoPacket>> {
        let (max_w, max_h) = target_res.dims();
        // Tope práctico para el encoder puro CPU: mantiene baja latencia mientras
        // se vincula NVENC/QSV/AMF para 4K60 sostenido.
        let scaled = downscale_rgba(frame, max_w.min(1920), max_h.min(1080));
        let w = scaled.width;
        let h = scaled.height;
        let need_key = force_key
            || self.prev_w != w
            || self.prev_h != h
            || self.prev_rgba.len() != scaled.rgba.len()
            || self.since_key >= 45;

        if need_key {
            let payload = encode_png_rgba(w, h, &scaled.rgba)?;
            self.prev_w = w;
            self.prev_h = h;
            self.prev_rgba = scaled.rgba;
            self.since_key = 0;
            let seq = self.seq;
            self.seq = self.seq.wrapping_add(1);
            return Ok(Some(VideoPacket {
                kind,
                codec: CODEC_PNG_KEY,
                keyframe: true,
                seq,
                ts_ms: scaled.timestamp_ms,
                width: w as u16,
                height: h as u16,
                payload,
            }));
        }

        // Comparación por bloques 32×32: envía SOLO los bloques que cambiaron.
        let mut diff_tiles: Vec<(u16, u16, u16, u16)> = Vec::new();
        let cols = (w as usize + TILE - 1) / TILE;
        let rows = (h as usize + TILE - 1) / TILE;
        let stride = w as usize * 4;
        for ry in 0..rows {
            let ty = ry * TILE;
            let th = (h as usize - ty).min(TILE);
            for cx in 0..cols {
                let tx = cx * TILE;
                let tw = (w as usize - tx).min(TILE);
                let mut changed = false;
                for y in ty..(ty + th) {
                    let start = y * stride + tx * 4;
                    let end = start + tw * 4;
                    if self.prev_rgba[start..end] != scaled.rgba[start..end] {
                        changed = true;
                        break;
                    }
                }
                if changed {
                    diff_tiles.push((tx as u16, ty as u16, tw as u16, th as u16));
                }
            }
        }

        if diff_tiles.is_empty() {
            return Ok(None);
        }

        // Si cambió más del 45 % del área, un keyframe PNG es más pequeño y nítido.
        let total_tiles = (cols * rows).max(1);
        if diff_tiles.len() * 100 > total_tiles * 45 {
            let payload = encode_png_rgba(w, h, &scaled.rgba)?;
            self.prev_rgba = scaled.rgba;
            self.since_key = 0;
            let seq = self.seq;
            self.seq = self.seq.wrapping_add(1);
            return Ok(Some(VideoPacket {
                kind,
                codec: CODEC_PNG_KEY,
                keyframe: true,
                seq,
                ts_ms: scaled.timestamp_ms,
                width: w as u16,
                height: h as u16,
                payload,
            }));
        }

        let mut payload = Vec::with_capacity(2 + diff_tiles.len() * (8 + TILE * TILE * 4));
        payload.extend_from_slice(&(diff_tiles.len() as u16).to_le_bytes());
        for (tx, ty, tw, th) in diff_tiles {
            payload.extend_from_slice(&tx.to_le_bytes());
            payload.extend_from_slice(&ty.to_le_bytes());
            payload.extend_from_slice(&tw.to_le_bytes());
            payload.extend_from_slice(&th.to_le_bytes());
            for y in (ty as usize)..(ty as usize + th as usize) {
                let start = y * stride + tx as usize * 4;
                let end = start + tw as usize * 4;
                let row = &scaled.rgba[start..end];
                payload.extend_from_slice(row);
                self.prev_rgba[start..end].copy_from_slice(row);
            }
        }
        self.since_key = self.since_key.saturating_add(1);
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        Ok(Some(VideoPacket {
            kind,
            codec: CODEC_DELTA_TILES,
            keyframe: false,
            seq,
            ts_ms: scaled.timestamp_ms,
            width: w as u16,
            height: h as u16,
            payload,
        }))
    }
}

/// Decodificador tolerante a paquetes truncados o maliciosos (sin pánicos).
#[derive(Default)]
pub struct FrameDecoder {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn decode(&mut self, pkt: &VideoPacket) -> anyhow::Result<(&[u8], u32, u32)> {
        match pkt.codec {
            CODEC_PNG_KEY => {
                let mut dec = png::Decoder::new(Cursor::new(&pkt.payload));
                dec.set_transformations(png::Transformations::ALPHA);
                let mut reader = dec.read_info()?;
                let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
                let info = reader.next_frame(&mut buf)?;
                let w = info.width;
                let h = info.height;
                if w == 0 || h == 0 || w > 4096 || h > 4096 {
                    anyhow::bail!("dimensiones PNG inválidas");
                }
                let expected = (w as usize) * (h as usize) * 4;
                if buf.len() < expected {
                    anyhow::bail!("búfer PNG insuficiente");
                }
                buf.truncate(expected);
                self.width = w;
                self.height = h;
                self.rgba = buf;
                Ok((&self.rgba, self.width, self.height))
            }
            CODEC_DELTA_TILES => {
                if self.width != pkt.width as u32 || self.height != pkt.height as u32 {
                    anyhow::bail!("delta recibido sin keyframe compatible");
                }
                let data = &pkt.payload;
                if data.len() < 2 {
                    anyhow::bail!("delta truncado");
                }
                let count = u16::from_le_bytes([data[0], data[1]]) as usize;
                let mut pos = 2usize;
                let stride = self.width as usize * 4;
                for _ in 0..count {
                    if pos + 8 > data.len() {
                        anyhow::bail!("cabecera de tile truncada");
                    }
                    let tx = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
                    let ty = u16::from_le_bytes([data[pos + 2], data[pos + 3]]) as usize;
                    let tw = u16::from_le_bytes([data[pos + 4], data[pos + 5]]) as usize;
                    let th = u16::from_le_bytes([data[pos + 6], data[pos + 7]]) as usize;
                    pos += 8;
                    let tile_bytes = tw
                        .checked_mul(th)
                        .and_then(|v| v.checked_mul(4))
                        .ok_or_else(|| anyhow::anyhow!("overflow de tile"))?;
                    if tx + tw > self.width as usize
                        || ty + th > self.height as usize
                        || pos + tile_bytes > data.len()
                    {
                        anyhow::bail!("tile fuera de límites");
                    }
                    for y in 0..th {
                        let dst = (ty + y) * stride + tx * 4;
                        let src = pos + y * tw * 4;
                        let row_bytes = tw * 4;
                        self.rgba[dst..dst + row_bytes]
                            .copy_from_slice(&data[src..src + row_bytes]);
                    }
                    pos += tile_bytes;
                }
                Ok((&self.rgba, self.width, self.height))
            }
            other => anyhow::bail!("codec de vídeo desconocido: {other}"),
        }
    }
}

fn encode_png_rgba(w: u32, h: u32, rgba: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::with_capacity((w * h) as usize / 4 + 128);
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header()?;
        writer.write_image_data(rgba)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframe_delta_y_pantalla_quieta_roundtrip() {
        let w = 64u32;
        let h = 64u32;
        let mut frame = CaptureFrame {
            width: w,
            height: h,
            rgba: vec![20u8; (w * h * 4) as usize],
            timestamp_ms: 1,
        };
        let mut enc = FrameEncoder::new();
        let mut dec = FrameDecoder::new();

        let key = enc
            .encode(StreamKind::Screen, &frame, VideoRes::P720, true)
            .unwrap()
            .expect("debe generar keyframe");
        assert!(key.keyframe);
        let (out1, ow, oh) = dec.decode(&key).unwrap();
        assert_eq!((ow, oh), (w, h));
        assert_eq!(out1[0], 20);

        // Pantalla idéntica -> 0 bytes enviados.
        assert!(enc
            .encode(StreamKind::Screen, &frame, VideoRes::P720, false)
            .unwrap()
            .is_none());

        // Cambia un solo píxel en bloque (0,0) -> genera delta pequeño.
        frame.rgba[0] = 240;
        frame.rgba[1] = 120;
        let delta = enc
            .encode(StreamKind::Screen, &frame, VideoRes::P720, false)
            .unwrap()
            .expect("debe generar delta");
        assert!(!delta.keyframe);
        let (out2, _, _) = dec.decode(&delta).unwrap();
        assert_eq!(out2[0], 240);
        assert_eq!(out2[1], 120);
    }

    #[test]
    fn adaptativo_baja_calidad_cuando_se_satura() {
        let mut q = AdaptiveQuality::new(true, VideoRes::P2160, 60, 9000);
        for _ in 0..3 {
            q.update(25.0, 8.0, 260.0);
        }
        assert_eq!(q.effective_fps, 30);
        assert!(q.warning.is_some());
    }

    #[test]
    fn decoder_rechaza_delta_malicioso_sin_panico() {
        let mut dec = FrameDecoder::new();
        dec.width = 64;
        dec.height = 64;
        dec.rgba = vec![0; 64 * 64 * 4];
        let bad = VideoPacket {
            kind: StreamKind::Screen,
            codec: CODEC_DELTA_TILES,
            keyframe: false,
            seq: 1,
            ts_ms: 1,
            width: 64,
            height: 64,
            payload: vec![1, 0, 0xFF, 0xFF, 0, 0, 10, 0, 10, 0],
        };
        assert!(dec.decode(&bad).is_err());
    }
}
