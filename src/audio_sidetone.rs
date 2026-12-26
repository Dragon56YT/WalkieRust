//! WalkieRust Beta 0.11 — Fase 2: Mic Sidetone.
//! Copia local lock-free usando `crate::spsc::Spsc`, separada de la red:
//! - Apagado: 0 reservas, 0 lecturas, 0 coste en la ruta crítica del micro.
//! - Encendido: mezcla local con ganancia independiente (por defecto 35 %).
//! - Jamás duplica tu voz hacia Opus ni hacia QUIC.

#![allow(dead_code)]

use crate::spsc::Spsc;
use crate::state::{get_f32, set_f32};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// ~85 ms mono @ 48 kHz; potencia de 2 exigida por `Spsc::new`.
pub const SIDETONE_CAP: usize = 1 << 12;

pub struct SidetoneCtl {
    pub enabled: AtomicBool,
    pub only_in_call: AtomicBool,
    pub testing_local: AtomicBool,
    pub gain: AtomicU32,    // bits de f32 (0.0..1.0; por defecto 0.35)
    pub cost_us: AtomicU32, // coste medido solo si Debug Mode está activo
}

impl Default for SidetoneCtl {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            only_in_call: AtomicBool::new(true),
            testing_local: AtomicBool::new(false),
            gain: AtomicU32::new(0.35f32.to_bits()),
            cost_us: AtomicU32::new(0),
        }
    }
}

impl SidetoneCtl {
    #[inline]
    pub fn set_gain(&self, g: f32) {
        set_f32(&self.gain, g.clamp(0.0, 1.0));
    }

    #[inline]
    pub fn gain(&self) -> f32 {
        get_f32(&self.gain)
    }

    #[inline]
    pub fn active(&self, in_call: bool) -> bool {
        if !self.enabled.load(Ordering::Relaxed) {
            return false;
        }
        if self.only_in_call.load(Ordering::Relaxed) {
            in_call || self.testing_local.load(Ordering::Relaxed)
        } else {
            true
        }
    }
}

/// Llamar desde el hilo de captura *después* de encolar la trama de voz.
/// Usa la API real `Spsc::push_slice` y nunca altera `pcm`.
#[inline]
pub fn tap_local_mic(ctl: &SidetoneCtl, in_call: bool, pcm: &[f32], ring: &Spsc) {
    if !ctl.active(in_call) {
        return;
    }
    let _ = ring.push_slice(pcm);
}

/// Mezcla la monitorización local dentro del buffer de salida (antes de `soft_clip`).
#[inline]
pub fn mix_into_output(ctl: &SidetoneCtl, in_call: bool, ring: &Spsc, out: &mut [f32]) {
    if !ctl.active(in_call) {
        return;
    }
    let g = ctl.gain();
    if g <= 0.001 {
        return;
    }
    for sample in out.iter_mut() {
        let Some(v) = ring.pop() else {
            break;
        };
        *sample += v * g;
    }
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
}
