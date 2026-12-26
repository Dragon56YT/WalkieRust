//! Tipos compartidos entre hilos: quién está en la llamada y utilidades atómicas.

use crate::jitter::Jitter;
use crate::video::PeerVideo;
use iroh::{endpoint::Connection, EndpointId};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Un participante de la llamada, con su conexión, su buffer Opus y sus controles.
pub struct Peer {
    pub name: String,
    pub conn: Connection,
    pub jitter: Jitter,
    pub ping: f64,
    pub volume: f32, // 0..2
    pub muted: bool,
    pub level: f32,
    pub joined: Instant,
    /// igualador suave de volumen por persona (Beta 5 QoL)
    pub leveler: Leveler,
    /// etiqueta de la conexión: distingue reconexiones de duplicados
    pub tag: u64,
    /// tramas de voz recibidas de este participante (se devuelven en PONG)
    pub rx_frames: u32,
    /// último contador de tramas mías que confirmó haber recibido en su PONG
    pub remote_rx_frames: u32,
    /// instante en que su `remote_rx_frames` avanzó por última vez
    pub remote_rx_at: Instant,
    /// escucha SOLO a esta persona (Beta 6 QoL): el resto se agachan al 15 %
    pub solo: bool,
    /// Beta 0.11 · Fases 3–5: vídeo (pantalla/cámara) de este participante.
    pub video: PeerVideo,
    /// Beta 0.11 · Fase 5: audio de escritorio del participante (jitter propio,
    /// independiente del de voz — §5: búfer independiente).
    pub desk: Jitter,
    /// tramas de audio de escritorio recibidas (para «te reciben» del escritorio)
    pub desk_rx: u32,
}

/// Igualador de volumen por persona (Beta 5 QoL): estima en silencio el nivel
/// de VOZ de cada persona y la acerca suavemente a un objetivo común, **sin
/// amplificar el ruido de fondo** (la corrección solo se aplica durante voz,
/// con rodilla suave). 0 hilos, 0 paquetes y 0 memoria extra: todo corre dentro
/// del bucle de mezcla (una pasada de `feed` por persona y trama de 10 ms).
#[derive(Clone)]
pub struct Leveler {
    /// EMA del RMS de voz (solo tramas con voz: puerta por nivel)
    speech_rms: f32,
    /// corrección actual 0.5..2.0 (1.0 = neutra)
    gain: f32,
}

impl Leveler {
    /// Objetivo RMS de voz común al que se acercan todos (≈ -24 dBFS).
    const TARGET: f32 = 0.063;
    /// Puerta de voz: por debajo de este RMS la trama no cuenta como voz.
    const SPEECH_GATE: f32 = 0.012;

    pub fn new() -> Self {
        Self {
            speech_rms: 0.0,
            gain: 1.0,
        }
    }

    /// Recibe el RMS crudo de la trama y devuelve la ganancia efectiva a aplicar
    /// a ESA trama. `enabled` apaga el igualamiento (vuelve suave a neutro).
    #[inline]
    pub fn feed(&mut self, raw_rms: f32, enabled: bool) -> f32 {
        if !enabled {
            // apagado: corrección se retira en ~1 s y no se aplica nada
            if self.gain != 1.0 {
                self.gain += (1.0 - self.gain) * 0.01;
                if (self.gain - 1.0).abs() < 0.001 {
                    self.gain = 1.0;
                }
            }
            return 1.0;
        }
        if raw_rms.is_finite() && raw_rms > Self::SPEECH_GATE {
            // EMA lenta solo con voz: el ruido de fondo no mueve la estimación.
            if self.speech_rms == 0.0 {
                self.speech_rms = raw_rms;
            } else {
                self.speech_rms += (raw_rms - self.speech_rms) * 0.004;
            }
            if self.speech_rms > Self::SPEECH_GATE {
                let target = (Self::TARGET / self.speech_rms).clamp(0.5, 2.0);
                // rampa lenta: máx ±0.002 por trama de 10 ms (≈ 20 %/s)
                self.gain += (target - self.gain).clamp(-0.002, 0.002);
            }
            // La corrección solo se aplica durante voz (rodilla suave entre
            // 0.012 y 0.032 de RMS): el ruido de fondo no se amplifica.
            let w = ((raw_rms - Self::SPEECH_GATE) * 50.0).clamp(0.0, 1.0);
            1.0 + (self.gain - 1.0) * w
        } else {
            // silencio o ruido bajo la puerta: ganancia neutra
            1.0
        }
    }
}

impl Default for Leveler {
    fn default() -> Self {
        Self::new()
    }
}

pub type Peers = Arc<Mutex<HashMap<EndpointId, Peer>>>;

/// Persona que se ha desconectado y está en ventana de reconexión (30 s).
pub type Recon = Arc<Mutex<HashMap<EndpointId, (Instant, Instant)>>>; // (próximo intento, fin)

pub fn set_f32(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Ordering::Relaxed);
}

pub fn get_f32(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leveler_sube_al_quieto_y_baja_al_fuerte_solo_con_voz() {
        let mut quiet = Leveler::new();
        // voz floja (RMS 0.03) durante 5 s: la corrección debe subir
        let mut g = 1.0;
        for _ in 0..500 {
            g = quiet.feed(0.03, true);
            assert!(g >= 1.0, "nunca resta al flojo");
        }
        assert!(
            g > 1.5,
            "5 s de voz floja deben subir la corrección (g={g})"
        );

        let mut loud = Leveler::new();
        let mut g = 1.0;
        for _ in 0..500 {
            g = loud.feed(0.25, true);
            assert!(g <= 1.0 + 1e-6, "nunca suma al fuerte");
        }
        assert!(g < 0.75, "5 s de voz fuerte deben bajarla (g={g})");
    }

    #[test]
    fn leveler_no_amplifica_el_ruido_de_fondo() {
        let mut l = Leveler::new();
        // primero aprende voz floja
        for _ in 0..500 {
            l.feed(0.03, true);
        }
        // ruido de fondo por debajo de la puerta: ganancia exactamente neutra
        assert_eq!(l.feed(0.005, true), 1.0);
        assert_eq!(l.feed(0.0, true), 1.0);
    }

    #[test]
    fn leveler_apagado_vuelve_a_neutro() {
        let mut l = Leveler::new();
        for _ in 0..500 {
            l.feed(0.03, true);
        }
        for _ in 0..300 {
            assert_eq!(l.feed(0.03, false), 1.0, "apagado nunca corrige");
        }
        // tras 3 s apagado, reactivar debe empezar neutro (estimación se rehace)
        let g = l.feed(0.03, true);
        assert!(
            (g - 1.0).abs() < 0.1,
            "debe estar de vuelta cerca de neutro (g={g})"
        );
    }
}
