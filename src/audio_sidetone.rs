//! WalkieRust Beta 0.11 — Fase 2: Mic Sidetone (monitorización local).
//! Copia una muestra local del micrófono hacia la salida sin pasar por la red,
//! sin duplicar la voz transmitida y con coste prácticamente nulo cuando está OFF.

use crate::spsc::Spsc;
use crate::state::{get_f32, set_f32};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

pub struct SidetoneCtl {
    pub enabled: AtomicBool,
    /// Bits de f32 (0.0..=1.0). Por defecto 0.35 (35 %).
    pub gain: AtomicU32,
    pub only_in_call: AtomicBool,
    /// Prueba local de monitorización antes de entrar en llamada.
    pub testing: AtomicBool,
    /// Coste medido de mezcla en microsegundos para Debug Mode.
    pub active_us: AtomicU32,
}

impl Default for SidetoneCtl {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            gain: AtomicU32::new(0.35f32.to_bits()),
            only_in_call: AtomicBool::new(true),
            testing: AtomicBool::new(false),
            active_us: AtomicU32::new(0),
        }
    }
}

impl SidetoneCtl {
    #[inline]
    pub fn gain(&self) -> f32 {
        get_f32(&self.gain).clamp(0.0, 1.0)
    }

    #[inline]
    pub fn set_gain(&self, v: f32) {
        set_f32(&self.gain, v.clamp(0.0, 1.0));
    }

    #[inline]
    pub fn is_active(&self, in_call: bool) -> bool {
        if self.testing.load(Ordering::Relaxed) {
            return true;
        }
        if !self.enabled.load(Ordering::Relaxed) {
            return false;
        }
        !self.only_in_call.load(Ordering::Relaxed) || in_call
    }
}

/// Copia local sin bloquear ni alterar la señal transmitida por Opus/QUIC.
#[inline]
pub fn tap_local_mic(ctl: &SidetoneCtl, in_call: bool, pcm: &[f32], ring: &Spsc) {
    if !ctl.is_active(in_call) {
        return;
    }
    ring.push_slice(pcm);
}

/// Mezcla la copia local en el búfer de salida con ganancia independiente.
#[inline]
pub fn mix_into_output(ctl: &SidetoneCtl, in_call: bool, ring: &Spsc, out: &mut [f32]) {
    if !ctl.is_active(in_call) {
        if ring.len() > 0 {
            ring.clear();
        }
        ctl.active_us.store(0, Ordering::Relaxed);
        return;
    }
    let t0 = Instant::now();
    let g = ctl.gain();
    for s in out.iter_mut() {
        if let Some(v) = ring.pop() {
            *s += v * g;
        } else {
            break;
        }
    }
    ctl.active_us
        .store(t0.elapsed().as_micros() as u32, Ordering::Relaxed);
}

/// Heurística prudente para advertir posible realimentación acústica cuando
/// la salida parece ser altavoces (no auriculares).
pub fn likely_speakers(output_name: &str) -> bool {
    let low = output_name.to_ascii_lowercase();
    if low.contains("headphone")
        || low.contains("headset")
        || low.contains("auricular")
        || low.contains("casco")
        || low.contains("earbud")
        || low.contains("buds")
        || low.contains("airpod")
        || low.contains("iem")
    {
        return false;
    }
    low.contains("speaker")
        || low.contains("altavoz")
        || low.contains("altavoces")
        || low.contains("monitor")
        || low.contains("hdmi")
        || low.contains("displayport")
        || low.contains("tv")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidetone_apagado_no_toca_el_ring_ni_la_salida() {
        let ctl = SidetoneCtl::default();
        let ring = Spsc::new(64);
        let pcm = [0.5f32; 4];
        tap_local_mic(&ctl, true, &pcm, &ring);
        assert_eq!(ring.len(), 0);
        let mut out = [0.1f32; 4];
        mix_into_output(&ctl, true, &ring, &mut out);
        assert_eq!(out, [0.1f32; 4]);
    }

    #[test]
    fn sidetone_mezcla_con_ganancia_independiente() {
        let ctl = SidetoneCtl::default();
        ctl.enabled.store(true, Ordering::Relaxed);
        ctl.set_gain(0.5);
        let ring = Spsc::new(64);
        tap_local_mic(&ctl, true, &[0.4, 0.8], &ring);
        let mut out = [0.1, 0.1];
        mix_into_output(&ctl, true, &ring, &mut out);
        assert!((out[0] - 0.3).abs() < 1e-5);
        assert!((out[1] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn sidetone_respeta_only_in_call_y_test() {
        let ctl = SidetoneCtl::default();
        ctl.enabled.store(true, Ordering::Relaxed);
        ctl.only_in_call.store(true, Ordering::Relaxed);
        assert!(!ctl.is_active(false));
        assert!(ctl.is_active(true));
        ctl.testing.store(true, Ordering::Relaxed);
        assert!(ctl.is_active(false));
    }

    #[test]
    fn detecta_altavoces_vs_auriculares() {
        assert!(likely_speakers("Speakers (Realtek Audio)"));
        assert!(likely_speakers("Altavoces USB"));
        assert!(!likely_speakers("Headphones (HyperX Cloud II)"));
        assert!(!likely_speakers("Auriculares Bluetooth"));
    }
}
