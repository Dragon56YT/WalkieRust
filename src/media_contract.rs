//! WalkieRust Beta 0.11 — Fases 3, 4 y 5: Contrato multimedia P2P.
//! Separa estrictamente voz (datagramas QUIC prioritarios), vídeo y loopback.
//! Candidatos nativos Windows: `windows-capture` + `iroh-live` (MoQ) + NVENC/QSV/AMF.

#![allow(dead_code)]

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureSource {
    Monitor { id: String, width: u32, height: u32 },
    Window { hwnd_id: u64, title: String },
    Region { x: i32, y: i32, width: u32, height: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoRes {
    P480,
    P720,
    P1080,
    P1440,
    P2160,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamState {
    Stopped,
    PreviewOnly,
    Live,
    Paused,
}

#[derive(Clone, Debug)]
pub struct DesktopAudioCfg {
    pub enabled: bool,
    pub volume: f32,
    pub muted_locally: bool,
    pub exclude_walkierust_audio: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RoomMediaLock {
    /// Regla Beta 0.11 §1.7: máximo 1 emisor de pantalla simultáneo por sala.
    pub active_screen_sharer: Option<String>,
}

impl RoomMediaLock {
    pub fn try_acquire_screen(&mut self, peer_id: &str) -> Result<(), &'static str> {
        match &self.active_screen_sharer {
            None => {
                self.active_screen_sharer = Some(peer_id.to_string());
                Ok(())
            }
            Some(cur) if cur == peer_id => Ok(()),
            Some(_) => Err("Otro participante ya está compartiendo pantalla en esta sala."),
        }
    }

    pub fn release_screen(&mut self, peer_id: &str) {
        if self.active_screen_sharer.as_deref() == Some(peer_id) {
            self.active_screen_sharer = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_un_emisor_de_pantalla_por_sala() {
        let mut lock = RoomMediaLock::default();
        assert!(lock.try_acquire_screen("ruben").is_ok());
        assert!(lock.try_acquire_screen("ruben").is_ok());
        assert!(lock.try_acquire_screen("lucia").is_err());
        lock.release_screen("lucia");
        assert!(lock.try_acquire_screen("lucia").is_err());
        lock.release_screen("ruben");
        assert!(lock.try_acquire_screen("lucia").is_ok());
    }
}
