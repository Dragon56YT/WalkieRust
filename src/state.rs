//! Tipos compartidos entre hilos: quién está en la llamada y utilidades atómicas.

use crate::jitter::Jitter;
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
    /// etiqueta de la conexión: distingue reconexiones de duplicados
    pub tag: u64,
    /// tramas de voz recibidas de este participante (se devuelven en PONG)
    pub rx_frames: u32,
    /// último contador de tramas mías que confirmó haber recibido en su PONG
    pub remote_rx_frames: u32,
    /// instante en que su `remote_rx_frames` avanzó por última vez
    pub remote_rx_at: Instant,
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
