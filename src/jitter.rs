//! Buffer adaptativo por persona y prioridad del hilo de audio.
use std::collections::{BTreeMap, VecDeque};

const FRAME: usize = 120; // muestras = 5 ms
const MIN: usize = 2;
const MAX: usize = 16;

pub struct Jitter {
    frames: BTreeMap<u32, Vec<f32>>,
    current: VecDeque<f32>,
    next: u32,
    playing: bool,
    good: u32,
    over: u32,
    pub target: usize,
    pub cuts: u32,
}

impl Default for Jitter {
    fn default() -> Self {
        Self { frames: BTreeMap::new(), current: VecDeque::new(), next: 0, playing: false, good: 0, over: 0, target: 3, cuts: 0 }
    }
}

impl Jitter {
    pub fn push(&mut self, seq: u32, pcm: &[u8]) {
        if self.playing && seq < self.next {
            return; // llega tarde
        }
        let samples = pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / i16::MAX as f32).collect();
        self.frames.insert(seq, samples);
        // Atasco grande: saltar a lo reciente
        if self.frames.len() > self.target + 6 {
            while self.frames.len() > self.target {
                self.frames.pop_first();
            }
            self.next = self.frames.keys().next().copied().unwrap_or(self.next);
        }
    }

    pub fn pop(&mut self) -> f32 {
        if let Some(s) = self.current.pop_front() {
            return s;
        }
        if !self.playing {
            if self.frames.len() < self.target {
                return 0.0;
            }
            self.playing = true;
            self.next = self.frames.keys().next().copied().unwrap_or(0);
        }
        if let Some(f) = self.frames.remove(&self.next) {
            self.current.extend(f);
            self.good += 1;
        } else if self.frames.is_empty() {
            // Sin audio: rellenar de nuevo con algo mas de margen
            self.playing = false;
            self.target = (self.target + 1).min(MAX);
            self.cuts += 1;
            self.good = 0;
            return 0.0;
        } else {
            self.current.extend(std::iter::repeat(0.0).take(FRAME)); // paquete perdido
        }
        self.next += 1;
        // 5 s sin cortes: reducir margen
        if self.good >= 1000 {
            self.target = (self.target - 1).max(MIN);
            self.good = 0;
        }
        // Deriva de reloj: si sobra audio de forma continua, saltar una trama
        self.over = if self.frames.len() > self.target + 2 { self.over + 1 } else { 0 };
        if self.over > 100 {
            self.frames.remove(&self.next);
            self.next += 1;
            self.over = 0;
        }
        self.current.pop_front().unwrap_or(0.0)
    }
}

/// Pide a Windows prioridad "Pro Audio" (MMCSS) para el hilo actual.
pub fn boost_thread() {
    #[cfg(windows)]
    {
        #[link(name = "avrt")]
        extern "system" {
            fn AvSetMmThreadCharacteristicsW(task: *const u16, index: *mut u32) -> isize;
        }
        let task: Vec<u16> = "Pro Audio\0".encode_utf16().collect();
        let mut index = 0u32;
        unsafe { AvSetMmThreadCharacteristicsW(task.as_ptr(), &mut index) };
    }
}
