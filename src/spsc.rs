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
        self.tail
            .load(Ordering::Relaxed)
            .wrapping_sub(self.head.load(Ordering::Relaxed))
    }

    /// Vacía el buffer en O(1) sin iterar muestra a muestra.
    pub fn clear(&self) {
        let t = self.tail.load(Ordering::Acquire);
        self.head.store(t, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spsc_mantiene_orden_y_descarta_cuando_lleno() {
        let q = Spsc::new(1024);
        // productor más rápido que consumidor: lleno y descartando
        let mut dropped = 0u64;
        let mut pushed = 0u64;
        for i in 0..200_000i32 {
            if !q.push(i as f32) {
                dropped += 1;
            } else {
                pushed += 1;
            }
            if i % 3 == 0 {
                // consumidor perezoso: solo 1 de cada 3
                let _ = q.pop();
            }
        }
        assert_eq!(pushed + dropped, 200_000, "contabilidad exacta");
        assert!(dropped > 0, "con este ritmo debe descartar algo");
        assert_eq!(q.len(), 1024, "al final queda LLENO (1 capacidad)");
        // lo que queda dentro sale EN ORDEN y sin huecos falsos
        let mut prev: Option<f32> = None;
        let mut n = 0;
        while let Some(v) = q.pop() {
            assert!(v.is_finite());
            if let Some(p) = prev {
                assert!(v > p, "orden FIFO estricto ({p} -> {v})");
            }
            prev = Some(v);
            n += 1;
        }
        assert_eq!(n, 1024, "sale EXACTAMENTE lo que len() decía");
        assert_eq!(q.len(), 0);
    }

    #[test]
    fn spsc_clear_vacia_en_o1() {
        let q = Spsc::new(64);
        for i in 0..64 {
            assert!(q.push(i as f32));
        }
        assert_eq!(q.len(), 64);
        q.clear();
        assert_eq!(q.len(), 0);
        assert!(q.pop().is_none());
        // y vuelve a funcionar tras el clear
        assert!(q.push(1.0));
        assert_eq!(q.pop(), Some(1.0));
    }

    #[test]
    fn spsc_wraparound_de_indices() {
        // capacidad 4: forzar muchas vueltas del índice (wrap de usize)
        let q = Spsc::new(4);
        for (expect, i) in (0..1000i32).enumerate() {
            assert!(q.push(i as f32), "cap 4 con consumo inmediato nunca llena");
            assert_eq!(q.pop(), Some(expect as f32));
        }
        assert_eq!(q.len(), 0);
    }
}
