//! Buffer circular de un productor y un consumidor (SPSC).
//! Sin bloqueos ni reservas de memoria: solo lecturas/escrituras atómicas.
//! Un único hilo (o callback) llama a `push`; otro distinto llama a `pop`.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct Spsc {
    slots: Box<[UnsafeCell<f32>]>,
    cap: usize,
    mask: usize,
    head: AtomicUsize, // avance del consumidor
    tail: AtomicUsize, // avance del productor
}

// La disciplina productor/consumidor garantiza que cada hueco se escribe
// solo desde el hilo productor y se lee solo desde el consumidor.
unsafe impl Send for Spsc {}
unsafe impl Sync for Spsc {}

impl Spsc {
    /// `cap` debe ser potencia de 2.
    pub fn new(cap: usize) -> Self {
        assert!(cap.is_power_of_two(), "capacidad debe ser potencia de 2");
        Self {
            slots: (0..cap).map(|_| UnsafeCell::new(0.0)).collect(),
            cap,
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// Añade una muestra. `false` si está lleno (se descarta).
    pub fn push(&self, v: f32) -> bool {
        let t = self.tail.load(Ordering::Relaxed);
        if t.wrapping_sub(self.head.load(Ordering::Acquire)) >= self.cap {
            return false;
        }
        unsafe { *self.slots.get(t & self.mask).unwrap().get() = v };
        self.tail.store(t.wrapping_add(1), Ordering::Release);
        true
    }

    /// Saca una muestra. `None` si está vacío.
    pub fn pop(&self) -> Option<f32> {
        let h = self.head.load(Ordering::Relaxed);
        if h == self.tail.load(Ordering::Acquire) {
            return None;
        }
        let v = unsafe { *self.slots.get(h & self.mask).unwrap().get() };
        self.head.store(h.wrapping_add(1), Ordering::Release);
        Some(v)
    }

    pub fn push_slice(&self, s: &[f32]) -> usize {
        let mut n = 0;
        for &v in s {
            if !self.push(v) {
                break;
            }
            n += 1;
        }
        n
    }

    pub fn len(&self) -> usize {
        self.tail.load(Ordering::Relaxed)
            .wrapping_sub(self.head.load(Ordering::Relaxed))
    }

    /// Vacía el buffer en O(1) sin iterar muestra a muestra.
    pub fn clear(&self) {
        let t = self.tail.load(Ordering::Acquire);
        self.head.store(t, Ordering::Release);
    }
}
