//! Sonidos sintetizados en el propio mezclador (48 kHz): timbre de llamada,
//! avisos de entrar/salir y tonos discretos de silenciar/activar/ensordecer.

use crate::jitter::RATE;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const RING_ON1: usize = 19_200; // 400 ms a 440 Hz @ 48 kHz
const RING_OFF1: usize = 9_600; // 200 ms de silencio
const RING_ON2: usize = 19_200; // 400 ms a 620 Hz
const RING_OFF2: usize = 9_600;
const RING_PERIOD: usize = RING_ON1 + RING_OFF1 + RING_ON2 + RING_OFF2;

struct Blip {
    start: usize, // muestra absoluta
    len: usize,
    f0: f32,
    f1: f32,
}

struct SndState {
    ringing: bool,
    pos: usize,
    blips: VecDeque<Blip>,
}

pub struct Snd(Mutex<SndState>);

impl Snd {
    pub fn shared() -> Arc<Self> {
        Arc::new(Self(Mutex::new(SndState {
            ringing: false,
            pos: 0,
            blips: VecDeque::new(),
        })))
    }

    pub fn ring_on(&self) {
        self.0.lock().unwrap().ringing = true;
    }

    pub fn ring_off(&self) {
        self.0.lock().unwrap().ringing = false;
    }

    /// Aviso de que alguien entra en la llamada.
    pub fn join(&self) {
        self.push_blip(4800, 880.0, 1320.0);
    }

    /// Aviso de que alguien sale.
    pub fn leave(&self) {
        self.push_blip(7200, 440.0, 220.0);
    }

    /// Tono corto propio al silenciar (descendente) o activar micro (ascendente).
    pub fn mute_cue(&self, muted: bool) {
        if muted {
            self.push_blip(3600, 520.0, 340.0);
        } else {
            self.push_blip(3600, 360.0, 580.0);
        }
    }

    /// Tono corto propio al ensordecer (grave) o volver a oír (agudo).
    pub fn deafen_cue(&self, deafened: bool) {
        if deafened {
            self.push_blip(4400, 380.0, 210.0);
        } else {
            self.push_blip(4400, 260.0, 480.0);
        }
    }

    /// Tono de prueba de salida (auriculares): acorde limpio ascendente ~0.5 s.
    pub fn test_tone(&self) {
        self.push_blip(12_000, 440.0, 440.0);
        let mut st = self.0.lock().unwrap();
        let pos = st.pos + 12_000;
        st.blips.push_back(Blip {
            start: pos,
            len: 12_000,
            f0: 660.0,
            f1: 660.0,
        });
    }

    fn push_blip(&self, len: usize, f0: f32, f1: f32) {
        let mut st = self.0.lock().unwrap();
        let pos = st.pos;
        st.blips.push_back(Blip {
            start: pos,
            len,
            f0,
            f1,
        });
    }

    /// Mezcla los sonidos en `out` (trama de 10 ms a 48 kHz) con volumen `vol` (0..1).
    pub fn mix(&self, vol: f32, out: &mut [f32]) {
        let mut st = self.0.lock().unwrap();
        let base = st.pos;
        // Timbre de llamada
        if st.ringing {
            let phase = base % RING_PERIOD;
            let (on, freq) = if phase < RING_ON1 {
                (true, 440.0)
            } else if phase < RING_ON1 + RING_OFF1 {
                (false, 0.0)
            } else if phase < RING_ON1 + RING_OFF1 + RING_ON2 {
                (true, 620.0)
            } else {
                (false, 0.0)
            };
            if on {
                for (i, o) in out.iter_mut().enumerate() {
                    let t = (base + i) as f32;
                    *o += (2.0 * std::f32::consts::PI * freq * t / RATE as f32).sin() * 0.40 * vol;
                }
            }
        }
        // Avisos breves con barrido de frecuencia
        st.blips.retain(|b| b.start + b.len > base);
        for b in &st.blips {
            let amp = |i: usize| {
                let fade = 600usize.min(b.len / 2);
                let a = i.min(b.len - i).min(fade) as f32 / fade.max(1) as f32;
                0.30 * a
            };
            for (i, o) in out.iter_mut().enumerate() {
                let abs = base + i;
                if abs >= b.start && abs < b.start + b.len {
                    let p = (abs - b.start) as f32 / b.len as f32;
                    let f = b.f0 + (b.f1 - b.f0) * p;
                    let t = abs as f32;
                    *o += (2.0 * std::f32::consts::PI * f * t / RATE as f32).sin()
                        * amp(abs - b.start)
                        * vol;
                }
            }
        }
        st.pos += out.len();
    }
}
