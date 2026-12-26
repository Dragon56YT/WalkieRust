//! WalkieRust Beta 0.11 — Fases 3, 4 y 5: Contrato multimedia P2P.
//! Separa estrictamente voz (datagramas QUIC prioritarios), vídeo (streams -20)
//! y audio del escritorio (streams -15). Regla §1.7: 1 emisor de pantalla por sala;
//! cámaras independientes por participante.

use std::collections::HashSet;

pub const MAX_VIDEO_PACKET_BYTES: usize = 2 * 1024 * 1024; // 2 MB tope anti-OOM
pub const MAX_DESKTOP_AUDIO_BYTES: usize = 512;
pub const VIDEO_STREAM_TAG: u8 = 6;
pub const DESKTOP_AUDIO_STREAM_TAG: u8 = 7;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureSource {
    Monitor {
        id: String,
        name: String,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        is_primary: bool,
    },
    Window {
        hwnd_id: u64,
        title: String,
        width: u32,
        height: u32,
    },
    Region {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
}

impl CaptureSource {
    pub fn display_name(&self) -> String {
        match self {
            CaptureSource::Monitor {
                name,
                width,
                height,
                ..
            } => format!("{name} ({width}×{height})"),
            CaptureSource::Window { title, .. } => title.clone(),
            CaptureSource::Region {
                x,
                y,
                width,
                height,
            } => format!("Región {width}×{height} @ ({x},{y})"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    Screen = 0,
    Camera = 1,
}

impl StreamKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Screen),
            1 => Some(Self::Camera),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoRes {
    P480 = 0,
    P720 = 1,
    P1080 = 2,
    P1440 = 3,
    P2160 = 4,
}

impl VideoRes {
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::P480,
            1 => Self::P720,
            2 => Self::P1080,
            3 => Self::P1440,
            _ => Self::P2160,
        }
    }

    pub fn dims(self) -> (u32, u32) {
        match self {
            Self::P480 => (854, 480),
            Self::P720 => (1280, 720),
            Self::P1080 => (1920, 1080),
            Self::P1440 => (2560, 1440),
            Self::P2160 => (3840, 2160),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::P480 => "480p",
            Self::P720 => "720p",
            Self::P1080 => "1080p",
            Self::P1440 => "1440p",
            Self::P2160 => "4K",
        }
    }

    pub fn step_down(self) -> Option<Self> {
        match self {
            Self::P2160 => Some(Self::P1440),
            Self::P1440 => Some(Self::P1080),
            Self::P1080 => Some(Self::P720),
            Self::P720 => Some(Self::P480),
            Self::P480 => None,
        }
    }

    pub fn step_up(self) -> Option<Self> {
        match self {
            Self::P480 => Some(Self::P720),
            Self::P720 => Some(Self::P1080),
            Self::P1080 => Some(Self::P1440),
            Self::P1440 => Some(Self::P2160),
            Self::P2160 => None,
        }
    }

    pub fn recommended_kbps(self, fps: u8) -> u32 {
        let base = match self {
            Self::P480 => 900,
            Self::P720 => 1800,
            Self::P1080 => 3200,
            Self::P1440 => 5500,
            Self::P2160 => 9000,
        };
        if fps >= 60 {
            (base * 3) / 2
        } else if fps <= 15 {
            (base * 2) / 3
        } else {
            base
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamState {
    Stopped = 0,
    PreviewOnly = 1,
    Live = 2,
    Paused = 3,
}

impl StreamState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "detenido",
            Self::PreviewOnly => "vista previa",
            Self::Live => "en vivo",
            Self::Paused => "en pausa",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoLayout {
    ScreenPip = 0,
    SideBySide = 1,
    CameraBig = 2,
    ScreenOnly = 3,
}

impl VideoLayout {
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::ScreenPip,
            1 => Self::SideBySide,
            2 => Self::CameraBig,
            _ => Self::ScreenOnly,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::ScreenPip => Self::SideBySide,
            Self::SideBySide => Self::CameraBig,
            Self::CameraBig => Self::ScreenOnly,
            Self::ScreenOnly => Self::ScreenPip,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ScreenPip => "Pantalla + Cámara",
            Self::SideBySide => "Lado a lado",
            Self::CameraBig => "Cámara ampliada",
            Self::ScreenOnly => "Solo pantalla",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharePerm {
    Anyone = 0,
    HostOnly = 1,
}

impl SharePerm {
    pub fn from_u8(v: u8) -> Self {
        if v == 1 {
            Self::HostOnly
        } else {
            Self::Anyone
        }
    }
}

#[derive(Clone, Debug)]
pub struct DesktopAudioCfg {
    pub enabled: bool,
    pub volume: f32,
    pub muted_locally: bool,
    pub exclude_walkierust_audio: bool,
}

impl Default for DesktopAudioCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            volume: 0.85,
            muted_locally: false,
            exclude_walkierust_audio: true,
        }
    }
}

/// Control de sala multimedia (Beta 0.11 §1.7):
/// - Máximo 1 emisor de pantalla simultáneo por sala.
/// - Cámaras independientes por participante.
/// - Permiso configurable: todos o solo anfitrión.
#[derive(Clone, Debug, Default)]
pub struct RoomMediaLock {
    pub active_screen_sharer: Option<String>,
    pub screen_paused: bool,
    pub active_cameras: HashSet<String>,
    pub perm: u8, // 0 = todos, 1 = solo anfitrión
}

impl RoomMediaLock {
    pub fn can_share_screen(&self, peer_id: &str, is_host: bool) -> Result<(), &'static str> {
        if SharePerm::from_u8(self.perm) == SharePerm::HostOnly && !is_host {
            return Err("Solo el anfitrión puede compartir pantalla en esta sala.");
        }
        match &self.active_screen_sharer {
            None => Ok(()),
            Some(cur) if cur == peer_id => Ok(()),
            Some(_) => Err("Otro participante ya está compartiendo pantalla en esta sala."),
        }
    }

    pub fn try_acquire_screen(&mut self, peer_id: &str) -> Result<(), &'static str> {
        match &self.active_screen_sharer {
            None => {
                self.active_screen_sharer = Some(peer_id.to_string());
                self.screen_paused = false;
                Ok(())
            }
            Some(cur) if cur == peer_id => Ok(()),
            Some(_) => Err("Otro participante ya está compartiendo pantalla en esta sala."),
        }
    }

    pub fn release_screen(&mut self, peer_id: &str) {
        if self.active_screen_sharer.as_deref() == Some(peer_id) {
            self.active_screen_sharer = None;
            self.screen_paused = false;
        }
    }

    pub fn set_camera(&mut self, peer_id: &str, active: bool) {
        if active {
            self.active_cameras.insert(peer_id.to_string());
        } else {
            self.active_cameras.remove(peer_id);
        }
    }

    pub fn remove_peer(&mut self, peer_id: &str) {
        self.release_screen(peer_id);
        self.active_cameras.remove(peer_id);
    }

    pub fn clear(&mut self) {
        self.active_screen_sharer = None;
        self.screen_paused = false;
        self.active_cameras.clear();
    }
}

/// Cabecera de paquete de vídeo en stream uni:
/// `[tag=6][kind u8][codec u8][flags u8][seq u32 LE][ts_ms u32 LE][w u16 LE][h u16 LE]
/// [len u32 LE][payload...]`
pub const VIDEO_HDR_BYTES: usize = 20;

#[derive(Clone, Debug)]
pub struct VideoPacket {
    pub kind: StreamKind,
    pub codec: u8, // 1 = PNG keyframe, 2 = Delta tiles
    pub keyframe: bool,
    pub seq: u32,
    pub ts_ms: u32,
    pub width: u16,
    pub height: u16,
    pub payload: Vec<u8>,
}

pub fn encode_video_packet(pkt: &VideoPacket) -> Vec<u8> {
    let mut buf = Vec::with_capacity(VIDEO_HDR_BYTES + pkt.payload.len());
    buf.push(VIDEO_STREAM_TAG);
    buf.push(pkt.kind as u8);
    buf.push(pkt.codec);
    buf.push(if pkt.keyframe { 1 } else { 0 });
    buf.extend_from_slice(&pkt.seq.to_le_bytes());
    buf.extend_from_slice(&pkt.ts_ms.to_le_bytes());
    buf.extend_from_slice(&pkt.width.to_le_bytes());
    buf.extend_from_slice(&pkt.height.to_le_bytes());
    buf.extend_from_slice(&(pkt.payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(&pkt.payload);
    buf
}

pub fn decode_video_packet(raw: &[u8]) -> Option<VideoPacket> {
    if raw.len() < VIDEO_HDR_BYTES || raw[0] != VIDEO_STREAM_TAG {
        return None;
    }
    let kind = StreamKind::from_u8(raw[1])?;
    let codec = raw[2];
    let keyframe = (raw[3] & 1) != 0;
    let seq = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
    let ts_ms = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]);
    let width = u16::from_le_bytes([raw[12], raw[13]]);
    let height = u16::from_le_bytes([raw[14], raw[15]]);
    let len = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]) as usize;
    if len > MAX_VIDEO_PACKET_BYTES || raw.len() != VIDEO_HDR_BYTES + len {
        return None;
    }
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return None;
    }
    Some(VideoPacket {
        kind,
        codec,
        keyframe,
        seq,
        ts_ms,
        width,
        height,
        payload: raw[VIDEO_HDR_BYTES..].to_vec(),
    })
}

/// Cabecera de paquete de audio del escritorio en stream uni independiente:
/// `[tag=7][seq u32 LE][len u16 LE][opus...]`
pub const DESK_AUDIO_HDR_BYTES: usize = 7;

pub fn encode_desktop_audio_packet(seq: u32, opus: &[u8]) -> Vec<u8> {
    let len = opus.len().min(MAX_DESKTOP_AUDIO_BYTES);
    let mut out = Vec::with_capacity(DESK_AUDIO_HDR_BYTES + len);
    out.push(DESKTOP_AUDIO_STREAM_TAG);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&(len as u16).to_le_bytes());
    out.extend_from_slice(&opus[..len]);
    out
}

pub fn decode_desktop_audio_packet(raw: &[u8]) -> Option<(u32, &[u8])> {
    if raw.len() < DESK_AUDIO_HDR_BYTES || raw[0] != DESKTOP_AUDIO_STREAM_TAG {
        return None;
    }
    let seq = u32::from_le_bytes([raw[1], raw[2], raw[3], raw[4]]);
    let len = u16::from_le_bytes([raw[5], raw[6]]) as usize;
    if len > MAX_DESKTOP_AUDIO_BYTES || raw.len() != DESK_AUDIO_HDR_BYTES + len {
        return None;
    }
    Some((seq, &raw[DESK_AUDIO_HDR_BYTES..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_un_emisor_de_pantalla_y_permiso_anfitrion() {
        let mut lock = RoomMediaLock::default();
        assert!(lock.can_share_screen("ruben", false).is_ok());
        assert!(lock.try_acquire_screen("ruben").is_ok());
        assert!(lock.try_acquire_screen("ruben").is_ok());
        assert!(lock.try_acquire_screen("lucia").is_err());
        lock.release_screen("lucia");
        assert!(lock.try_acquire_screen("lucia").is_err());
        lock.release_screen("ruben");
        lock.perm = SharePerm::HostOnly as u8;
        assert!(lock.can_share_screen("lucia", false).is_err());
        assert!(lock.can_share_screen("ruben", true).is_ok());
        lock.set_camera("lucia", true);
        assert!(lock.active_cameras.contains("lucia"));
        lock.remove_peer("lucia");
        assert!(!lock.active_cameras.contains("lucia"));
    }

    #[test]
    fn video_y_desktop_audio_roundtrip() {
        let pkt = VideoPacket {
            kind: StreamKind::Screen,
            codec: 1,
            keyframe: true,
            seq: 42,
            ts_ms: 1234,
            width: 1280,
            height: 720,
            payload: vec![1, 2, 3, 4],
        };
        let bytes = encode_video_packet(&pkt);
        let dec = decode_video_packet(&bytes).expect("debe decodificar video");
        assert_eq!(dec.seq, 42);
        assert_eq!(dec.width, 1280);
        assert_eq!(dec.payload, vec![1, 2, 3, 4]);
        assert!(decode_video_packet(&[6, 0, 0]).is_none());

        let da = encode_desktop_audio_packet(9, &[0xAA, 0xBB, 0xCC]);
        let (seq, data) = decode_desktop_audio_packet(&da).expect("debe decodificar audio");
        assert_eq!(seq, 9);
        assert_eq!(data, &[0xAA, 0xBB, 0xCC]);
    }
}
