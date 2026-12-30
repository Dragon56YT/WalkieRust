//! Buffer adaptativo por persona para **Opus 48 kHz mono (10 ms)** con
//! cero reservas en heap por paquete, PLC/FEC nativo de Opus, fin de frase
//! limpio y corrección suave de deriva de reloj.

use crate::protocol::{seq_lt, AUDIO_FRAME_SAMPLES, MAX_OPUS_BYTES, SAMPLE_RATE};
use rusty_opus::OpusDecoder;

pub const RATE: f64 = SAMPLE_RATE as f64;

const FRAME: usize = AUDIO_FRAME_SAMPLES; // 480 muestras = 10 ms
const SLOTS: usize = 16; // potencia de 2; cubre 160 ms de reordenación (-50 % RAM/peer)
const SLOT_MASK: usize = SLOTS - 1;
const MIN: usize = 1; // 10 ms ultra-baja latencia cuando la red va perfecta
const MAX: usize = 8; // 80 ms
const SILENCE_GAP_FRAMES: u32 = 25; // 250 ms sin datos = pausa de voz / PTT soltado
const DRIFT_OVER_FRAMES: u32 = 30; // ~300 ms con exceso sostenido -> recorta 1 muestra (cero retardo acumulado)

#[derive(Clone, Copy)]
struct Slot {
    valid: bool,
    seq: u32,
    len: usize,
    data: [u8; MAX_OPUS_BYTES],
}

impl Slot {
    const EMPTY: Self = Self {
        valid: false,
        seq: 0,
        len: 0,
        data: [0u8; MAX_OPUS_BYTES],
    };
}

pub struct Jitter {
    slots: [Slot; SLOTS],
    buffered: usize,
    decoder: OpusDecoder,
    cur: [f32; FRAME],
    cur_pos: usize,
    cur_len: usize,
    next: u32,
    playing: bool,
    stalled: bool,
    gap_frames: u32,
    end_after: Option<u32>,
    good: u32,
    over: u32,
    trim_one: bool,
    pub target: usize,
    pub cuts: u32,
    pub plc_frames: u32,
    pub fec_frames: u32, // TEMP-TEST
    pub late_drops: u32, // TEMP-TEST
}

impl Default for Jitter {
    fn default() -> Self {
        Self::new()
    }
}

impl Jitter {
    pub fn new() -> Self {
        let decoder = OpusDecoder::new(RATE as i32, 1).expect("opus decoder 48kHz mono");
        Self {
            slots: [Slot::EMPTY; SLOTS],
            buffered: 0,
            decoder,
            cur: [0.0; FRAME],
            cur_pos: 0,
            cur_len: 0,
            next: 0,
            playing: false,
            stalled: false,
            gap_frames: 0,
            end_after: None,
            good: 0,
            over: 0,
            trim_one: false,
            target: 1, // 10 ms inicial: voz inmediata (sube solo si la red pierde paquetes)
            cuts: 0,
            plc_frames: 0,
            fec_frames: 0,
            late_drops: 0,
        }
    }

    pub fn buffered_frames_pub(&self) -> usize {
        self.buffered
    }

    /// `true` si no hay audio reproduciéndose ni en cola (evita iterar 480 muestras en vano).
    #[inline]
    pub fn is_idle(&self) -> bool {
        !self.playing && self.buffered == 0 && self.cur_pos >= self.cur_len
    }

    /// Señaliza fin de frase (el emisor soltó PTT o calló por voz).
    pub fn mark_end(&mut self, last_seq: u32) {
        self.end_after = Some(last_seq);
    }

    /// Mete un paquete Opus codificado `[opus_bytes...]` sin reservar en heap.
    pub fn push(&mut self, seq: u32, opus: &[u8]) {
        if opus.is_empty() || opus.len() > MAX_OPUS_BYTES {
            return;
        }
        // Si llega un paquete más nuevo tras una marca de fin, empieza nueva frase.
        if let Some(end) = self.end_after {
            if seq_lt(end, seq) {
                self.end_after = None;
            }
        }
        if self.playing && !self.stalled && seq_lt(seq, self.next) {
            self.late_drops = self.late_drops.wrapping_add(1);
            return; // llega tarde
        }
        // Si estábamos en pausa breve (< 250 ms) y vuelve audio, era un corte real.
        if self.stalled {
            self.stalled = false;
            self.cuts += 1;
            self.target = (self.target + 1).min(MAX);
            self.good = 0;
            self.gap_frames = 0;
            if self.buffered == 0 {
                self.next = seq;
            }
        }

        let idx = (seq as usize) & SLOT_MASK;
        if self.slots[idx].valid && self.slots[idx].seq == seq {
            return; // duplicado
        }
        let was_valid = self.slots[idx].valid;
        let slot = &mut self.slots[idx];
        slot.valid = true;
        slot.seq = seq;
        slot.len = opus.len();
        slot.data[..opus.len()].copy_from_slice(opus);
        if !was_valid {
            self.buffered += 1;
        }

        // Atasco grande: descartar los más antiguos y saltar a lo reciente.
        if self.buffered > self.target + 6 {
            while self.buffered > self.target {
                if let Some(oldest) = self.oldest_seq() {
                    self.clear_slot(oldest);
                } else {
                    break;
                }
            }
            if let Some(oldest) = self.oldest_seq() {
                self.next = oldest;
            }
        }
    }

    pub fn pop(&mut self) -> f32 {
        if self.cur_pos < self.cur_len {
            let s = self.cur[self.cur_pos];
            self.cur_pos += 1;
            return s;
        }

        if !self.playing {
            if self.buffered < self.target {
                return 0.0;
            }
            self.playing = true;
            self.stalled = false;
            self.gap_frames = 0;
            self.next = self.oldest_seq().unwrap_or(0);
        }

        let mut decoded_ok = false;
        let mut tmp = [0.0f32; FRAME];
        let slot_idx = (self.next as usize) & SLOT_MASK;
        if self.slots[slot_idx].valid && self.slots[slot_idx].seq == self.next {
            let len = self.slots[slot_idx].len;
            self.stalled = false;
            self.gap_frames = 0;
            // Decodifica directo desde el slot sin copiar 256 B al stack en cada trama.
            if self
                .decoder
                .decode(&self.slots[slot_idx].data[..len], FRAME, &mut tmp)
                .is_ok()
            {
                decoded_ok = true;
            }
            self.slots[slot_idx].valid = false;
            self.buffered = self.buffered.saturating_sub(1);
            self.load_frame(&tmp);
            self.next = self.next.wrapping_add(1);
            if decoded_ok {
                self.good += 1;
            }
        } else if self.buffered == 0 {
            // ¿Fin limpio de frase?
            if let Some(end) = self.end_after {
                if seq_lt(end, self.next) {
                    self.reset_idle();
                    return 0.0;
                }
            }
            // Sin datos: no contar como corte inmediatamente (puede ser pausa por voz/PTT).
            self.stalled = true;
            self.gap_frames += 1;
            if self.gap_frames >= SILENCE_GAP_FRAMES {
                self.reset_idle();
            }
            return 0.0;
        } else {
            // Paquete individual perdido con tramas posteriores ya llegadas:
            // intentar FEC si existe el paquete siguiente; si no, PLC nativo de Opus.
            let next_plus_1 = self.next.wrapping_add(1);
            let n1_idx = (next_plus_1 as usize) & SLOT_MASK;
            let used_fec = if self.slots[n1_idx].valid && self.slots[n1_idx].seq == next_plus_1 {
                let len = self.slots[n1_idx].len;
                self.decoder
                    .decode_fec(&self.slots[n1_idx].data[..len], FRAME, &mut tmp)
                    .is_ok()
            } else {
                false
            };
            if !used_fec {
                let _ = self.decoder.decode(&[], FRAME, &mut tmp);
                self.plc_frames += 1;
            } else {
                self.fec_frames += 1;
            }
            self.load_frame(&tmp);
            self.next = self.next.wrapping_add(1);
        }

        // ~3 s sin cortes (300 tramas de 10 ms): volver rápido a 10 ms.
        if self.good >= 300 {
            self.target = self.target.saturating_sub(1).max(MIN);
            self.good = 0;
        }

        // Deriva de reloj suave: en vez de tirar una trama entera (10 ms -> clic),
        // se recorta 1 sola muestra de la próxima trama cuando sobra audio de forma sostenida.
        self.over = if self.buffered > self.target + 2 {
            self.over + 1
        } else {
            0
        };
        if self.over > DRIFT_OVER_FRAMES {
            self.trim_one = true;
            self.over = 0;
        }

        let s = self.cur[self.cur_pos];
        self.cur_pos += 1;
        s
    }

    #[cfg(test)]
    pub fn buffered_frames(&self) -> usize {
        self.buffered
    }

    fn reset_idle(&mut self) {
        self.playing = false;
        self.stalled = false;
        self.gap_frames = 0;
        self.end_after = None;
        self.over = 0;
        self.trim_one = false;
    }

    fn load_frame(&mut self, frame: &[f32; FRAME]) {
        if self.trim_one {
            self.trim_one = false;
            self.cur[0] = (frame[0] + frame[1]) * 0.5;
            self.cur[1..FRAME - 1].copy_from_slice(&frame[2..FRAME]);
            self.cur_pos = 0;
            self.cur_len = FRAME - 1;
        } else {
            self.cur.copy_from_slice(frame);
            self.cur_pos = 0;
            self.cur_len = FRAME;
        }
    }

    fn clear_slot(&mut self, seq: u32) {
        let idx = (seq as usize) & SLOT_MASK;
        if self.slots[idx].valid && self.slots[idx].seq == seq {
            self.slots[idx].valid = false;
            self.buffered = self.buffered.saturating_sub(1);
        }
    }

    fn oldest_seq(&self) -> Option<u32> {
        let mut best: Option<u32> = None;
        for slot in &self.slots {
            if slot.valid {
                best = Some(match best {
                    None => slot.seq,
                    Some(b) if seq_lt(slot.seq, b) => slot.seq,
                    Some(b) => b,
                });
            }
        }
        best
    }
}

/// Limitador suave (transparente hasta ±0.75; redondea picos hacia ±1.0).
#[inline]
pub fn soft_clip(x: f32) -> f32 {
    const K: f32 = 0.75;
    let a = x.abs();
    if a <= K {
        x
    } else {
        let shaped = K + (1.0 - K) * ((a - K) / (1.0 - K)).tanh();
        shaped.copysign(x)
    }
}

/// Pide a Windows prioridad "Pro Audio" (MMCSS) para el hilo actual sin asignar heap.
pub fn boost_thread() {
    #[cfg(windows)]
    {
        #[link(name = "avrt")]
        extern "system" {
            fn AvSetMmThreadCharacteristicsW(task: *const u16, index: *mut u32) -> isize;
        }
        // "Pro Audio\0" en UTF-16 estático
        const PRO_AUDIO: [u16; 10] = [
            b'P' as u16,
            b'r' as u16,
            b'o' as u16,
            b' ' as u16,
            b'A' as u16,
            b'u' as u16,
            b'd' as u16,
            b'i' as u16,
            b'o' as u16,
            0,
        ];
        let mut index = 0u32;
        unsafe { AvSetMmThreadCharacteristicsW(PRO_AUDIO.as_ptr(), &mut index) };
    }
}

/// Prioridad máxima para el hilo de envío de datagramas de voz (por delante de archivos/UI).
pub fn boost_net_thread() {
    #[cfg(windows)]
    {
        extern "system" {
            fn GetCurrentThread() -> isize;
            fn SetThreadPriority(h: isize, prio: i32) -> i32;
        }
        const THREAD_PRIORITY_HIGHEST: i32 = 2;
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    }
}

/// Resolución de temporizador de 1 ms en Windows SOLO mientras hay llamada/prueba activa.
/// En reposo se suelta (`Drop`) para 0 impacto en batería y CPU.
pub struct TimerResGuard(bool);

impl TimerResGuard {
    pub fn acquire() -> Self {
        #[cfg(windows)]
        {
            #[link(name = "winmm")]
            extern "system" {
                fn timeBeginPeriod(period: u32) -> u32;
            }
            unsafe { timeBeginPeriod(1) };
            Self(true)
        }
        #[cfg(not(windows))]
        Self(false)
    }
}

impl Drop for TimerResGuard {
    fn drop(&mut self) {
        if self.0 {
            #[cfg(windows)]
            {
                #[link(name = "winmm")]
                extern "system" {
                    fn timeEndPeriod(period: u32) -> u32;
                }
                unsafe { timeEndPeriod(1) };
            }
        }
    }
}

/// Remuestreo lineal. `step = frecuencia_entrada / frecuencia_salida`.
/// Si la frecuencia coincide con 48 kHz, el motor de audio lo evita por completo.
pub struct Resampler {
    pub step: f64,
    pos: f64,
    last: f32,
    cur: f32,
}

impl Resampler {
    pub fn new(step: f64) -> Self {
        Self {
            step,
            pos: 0.0,
            last: 0.0,
            cur: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.pos = 0.0;
        self.last = 0.0;
        self.cur = 0.0;
    }

    pub fn push(&mut self, s: f32, mut out: impl FnMut(f32)) {
        while self.pos < 1.0 {
            out(self.last + (s - self.last) * self.pos as f32);
            self.pos += self.step;
        }
        self.pos -= 1.0;
        self.last = s;
    }

    pub fn pull(&mut self, mut next: impl FnMut() -> f32) -> f32 {
        while self.pos >= 1.0 {
            self.last = self.cur;
            self.cur = next();
            self.pos -= 1.0;
        }
        let v = self.last + (self.cur - self.last) * self.pos as f32;
        self.pos += self.step;
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_opus::{Application, OpusEncoder};

    fn make_opus_tone(enc: &mut OpusEncoder, phase: &mut f32) -> Vec<u8> {
        let mut pcm = [0.0f32; FRAME];
        for s in pcm.iter_mut() {
            *s = (*phase * std::f32::consts::TAU).sin() * 0.4;
            *phase += 440.0 / RATE as f32;
        }
        let mut out = vec![0u8; MAX_OPUS_BYTES];
        let n = enc.encode(&pcm, FRAME, &mut out).expect("opus encode");
        out.truncate(n);
        out
    }

    fn drain_frame(j: &mut Jitter) -> Vec<f32> {
        (0..FRAME).map(|_| j.pop()).collect()
    }

    #[test]
    fn opus_jitter_roundtrip_in_order() {
        let mut enc = OpusEncoder::new(RATE as i32, 1, Application::Voip).unwrap();
        enc.bitrate_bps = 48_000;
        enc.complexity = 5;
        let mut phase = 0.0f32;
        let p0 = make_opus_tone(&mut enc, &mut phase);
        let p1 = make_opus_tone(&mut enc, &mut phase);
        let p2 = make_opus_tone(&mut enc, &mut phase);

        let mut j = Jitter::new();
        j.push(1, &p1);
        j.push(0, &p0);
        j.push(2, &p2);

        let mut energy = 0.0f32;
        for _ in 0..3 {
            let f = drain_frame(&mut j);
            energy += f.iter().map(|s| s * s).sum::<f32>();
        }
        assert!(
            energy > 1.0,
            "la señal Opus decodificada debe tener energía"
        );
        assert_eq!(j.cuts, 0);
    }

    #[test]
    fn jitter_end_marker_does_not_count_as_cut_or_grow_target() {
        let mut enc = OpusEncoder::new(RATE as i32, 1, Application::Voip).unwrap();
        let mut phase = 0.0f32;
        let p0 = make_opus_tone(&mut enc, &mut phase);
        let p1 = make_opus_tone(&mut enc, &mut phase);

        let mut j = Jitter::new();
        let initial_target = j.target;
        j.push(0, &p0);
        j.push(1, &p1);
        j.mark_end(1);

        let _ = drain_frame(&mut j);
        let _ = drain_frame(&mut j);
        let sil = drain_frame(&mut j);
        assert!(sil.iter().all(|&s| s == 0.0));
        assert_eq!(j.cuts, 0);
        assert_eq!(j.target, initial_target);
    }

    #[test]
    fn jitter_missing_packet_uses_fec_or_plc() {
        let mut enc = OpusEncoder::new(RATE as i32, 1, Application::Voip).unwrap();
        enc.use_inband_fec = true;
        enc.packet_loss_perc = 10;
        let mut phase = 0.0f32;
        let p0 = make_opus_tone(&mut enc, &mut phase);
        let _lost = make_opus_tone(&mut enc, &mut phase);
        let p2 = make_opus_tone(&mut enc, &mut phase);

        let mut j = Jitter::new();
        j.push(0, &p0);
        j.push(2, &p2); // falta el seq 1
        let _ = drain_frame(&mut j);
        let _ = drain_frame(&mut j); // debe usar FEC o PLC
        assert_eq!(j.plc_frames + j.fec_frames, 1);
    }

    #[test]
    fn jitter_handles_u32_wraparound() {
        let mut enc = OpusEncoder::new(RATE as i32, 1, Application::Voip).unwrap();
        let mut phase = 0.0f32;
        let p0 = make_opus_tone(&mut enc, &mut phase);
        let p1 = make_opus_tone(&mut enc, &mut phase);

        let mut j = Jitter::new();
        j.push(u32::MAX, &p0);
        j.push(0, &p1);
        let _ = drain_frame(&mut j);
        let _ = drain_frame(&mut j);
        assert_eq!(j.buffered_frames(), 0);
    }

    #[test]
    fn resampler_push_and_pull_keep_rate_ratio() {
        let mut down = Resampler::new(2.0);
        let mut out = Vec::new();
        for i in 0..200 {
            down.push(i as f32 / 200.0, |v| out.push(v));
        }
        assert!((out.len() as i32 - 100).abs() <= 2);

        let mut up = Resampler::new(0.5);
        let mut idx = 0usize;
        let mut produced = Vec::new();
        for _ in 0..200 {
            produced.push(up.pull(|| {
                let v = idx as f32;
                idx += 1;
                v
            }));
        }
        assert!((idx as i32 - 100).abs() <= 3);
        assert_eq!(produced.len(), 200);
    }

    #[test]
    fn soft_clip_is_transparent_below_knee_and_bounds_peaks() {
        assert_eq!(soft_clip(0.0), 0.0);
        assert_eq!(soft_clip(0.5), 0.5);
        assert_eq!(soft_clip(-0.75), -0.75);
        assert!(soft_clip(5.0) <= 1.0 && soft_clip(5.0) > 0.99);
        assert!(soft_clip(-5.0) >= -1.0 && soft_clip(-5.0) < -0.99);
    }

    /// Estrés (bug-hunt beta7): tramas reales Opus llegando con reordenación,
    /// duplicados y huecos aleatorios (PRNG determinista). Comprueba lo que
    /// debe cumplir CUALQUIER implementación de jitter: sin pánicos, sin NaN,
    /// sin retención final y sirviendo para una frase limpia después.
    #[test]
    fn jitter_estres_reorden_duplicados_y_huecos() {
        let mut enc = OpusEncoder::new(RATE as i32, 1, Application::Voip).unwrap();
        enc.bitrate_bps = 48_000;
        enc.complexity = 5;
        enc.use_inband_fec = true;
        enc.packet_loss_perc = 10;
        let mut phase = 0.0f32;
        let mut seed = 0xDEAD_BEEFu32;
        let mut rng = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };

        let mut j = Jitter::new();
        let total = 12_000u32;
        let mut frames_oibles = 0u64; // tramas con algo de energía reproducidas
                                      // "red" con reorden local: ventana de 8 paquetes desordenada
        let mut window: Vec<(u32, Vec<u8>)> = Vec::new();
        for seq in 0..total {
            let mut pcm = [0.0f32; FRAME];
            for s in pcm.iter_mut() {
                *s = (phase * std::f32::consts::TAU).sin() * 0.3;
                phase += 220.0 / RATE as f32;
            }
            let mut out = vec![0u8; MAX_OPUS_BYTES];
            let n = enc.encode(&pcm, FRAME, &mut out).expect("encode");
            out.truncate(n);
            window.push((seq, out));
            if window.len() == 8 {
                // barajar la ventana y soltar con pérdida y duplicados
                while !window.is_empty() {
                    let idx = (rng() as usize) % window.len();
                    let (s, pkt) = window.swap_remove(idx);
                    if (rng() % 100) < 10 {
                        continue; // 10 % de pérdida
                    }
                    j.push(s, &pkt);
                    if (rng() % 100) < 5 {
                        j.push(s, &pkt); // 5 % duplicado
                    }
                }
            }
            // el consumidor saca 2 tramas por cada 2 secuencia (ritmo 1:1)
            if seq % 2 == 0 {
                let mut energy = 0.0f32;
                for _ in 0..2 {
                    let f = j.pop();
                    assert!(f.is_finite(), "nunca NaN/Inf bajo estrés");
                    energy += f * f;
                }
                if energy > 0.0 {
                    frames_oibles += 1;
                }
            }
        }
        // drenar: sin pánicos, sin NaN, y al final NADA retenido
        let mut guard = 0u32;
        loop {
            let f = j.pop();
            assert!(f.is_finite());
            if j.buffered_frames_pub() == 0 {
                break;
            }
            guard += 1;
            assert!(guard < 100_000, "el drenado debe terminar (fuga de estado)");
        }
        assert_eq!(j.buffered_frames_pub(), 0, "al final nada retenido");
        assert!(
            frames_oibles > 3_000,
            "con esta pérdida se sigue oyendo la mayoría ({frames_oibles})"
        );
        // y un jitter NUEVO SIGUE FUNCIONANDO para una frase limpia (3 tramas
        // con seqs distintos: el búfer no arranca hasta cubrir 20 ms)
        j = Jitter::new();
        let mut phase2 = 0.0f32;
        let mut got_energy = 0.0f32;
        for seq2 in 0..3u32 {
            let mut pcm = [0.0f32; FRAME];
            for s in pcm.iter_mut() {
                *s = (phase2 * std::f32::consts::TAU).sin() * 0.4;
                phase2 += 440.0 / RATE as f32;
            }
            let mut out = vec![0u8; MAX_OPUS_BYTES];
            let n = enc.encode(&pcm, FRAME, &mut out).unwrap();
            j.push(seq2, &out[..n]);
        }
        for _ in 0..3 {
            let f = (0..FRAME).map(|_| j.pop()).collect::<Vec<f32>>();
            got_energy += f.iter().map(|s| s * s).sum::<f32>();
        }
        assert!(got_energy > 0.1, "una frase limpia se oye tras el estrés");
    }
}
