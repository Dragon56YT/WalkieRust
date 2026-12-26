//! WalkieRust Beta 0.11 — Fase 1: Debug Mode Foundation.
//! Buffer circular acotado, resumen de calidad y exportación saneada.
//! Coste 0 cuando el modo Debug está apagado (no se instancia ni se agenda).

#![allow(dead_code)]

use std::collections::VecDeque;

/// Capacidad máxima del histórico en memoria (180 s = 3 minutos a 1 Hz).
pub const RING_CAP: usize = 180;

#[derive(Clone, Debug, Default)]
pub struct DebugSample {
    pub timestamp_sec: u64,
    pub cpu_pct: f32,
    pub mem_ws_mb: f32,
    pub mem_priv_mb: f32,
    pub threads: u32,
    pub rtt_ms: f32,
    pub jitter_ms: f32,
    pub loss_pct: f32,
    pub opus_enc_us: u32,
    pub aec_us: u32,
    pub underruns_total: u32,
    pub overruns_total: u32,
}

pub struct DebugRing {
    cap: usize,
    items: VecDeque<DebugSample>,
}

impl DebugRing {
    pub fn new(cap: usize) -> Self {
        let cap = cap.max(1);
        Self {
            cap,
            items: VecDeque::with_capacity(cap.min(RING_CAP)),
        }
    }

    pub fn push(&mut self, sample: DebugSample) {
        if self.items.len() >= self.cap {
            self.items.pop_front();
        }
        self.items.push_back(sample);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn snapshot(&self) -> Vec<DebugSample> {
        self.items.iter().cloned().collect()
    }
}

#[derive(Clone, Debug)]
pub struct CallQualitySummary {
    pub duration_sec: u64,
    pub mean_rtt_ms: f32,
    pub max_rtt_ms: f32,
    pub mean_jitter_ms: f32,
    pub loss_pct: f32,
    pub underruns: u32,
    pub overruns: u32,
}

impl CallQualitySummary {
    /// El RTT NUNCA se presenta como latencia boca-a-oído.
    pub fn from_ring(ring: &DebugRing, duration_sec: u64) -> Self {
        if ring.is_empty() {
            return Self {
                duration_sec,
                mean_rtt_ms: 0.0,
                max_rtt_ms: 0.0,
                mean_jitter_ms: 0.0,
                loss_pct: 0.0,
                underruns: 0,
                overruns: 0,
            };
        }
        let n = ring.len() as f32;
        let mut rtt_sum = 0.0f32;
        let mut rtt_max = 0.0f32;
        let mut jitter_sum = 0.0f32;
        let mut loss_sum = 0.0f32;
        let mut underruns = 0u32;
        let mut overruns = 0u32;

        for s in &ring.items {
            rtt_sum += s.rtt_ms;
            if s.rtt_ms > rtt_max {
                rtt_max = s.rtt_ms;
            }
            jitter_sum += s.jitter_ms;
            loss_sum += s.loss_pct;
            underruns = s.underruns_total;
            overruns = s.overruns_total;
        }

        Self {
            duration_sec,
            mean_rtt_ms: rtt_sum / n,
            max_rtt_ms: rtt_max,
            mean_jitter_ms: jitter_sum / n,
            loss_pct: loss_sum / n,
            underruns,
            overruns,
        }
    }
}

/// Sanea una línea antes de escribirla en el informe exportado:
/// elimina enlaces `walkie://`, secuencias hex largas (claves/EndpointId) y saltos.
pub fn sanitize_report_line(raw: &str) -> String {
    let single = raw.replace(['\n', '\r'], " | ");
    let mut out = String::with_capacity(single.len());
    for token in single.split_whitespace() {
        let low = token.to_ascii_lowercase();
        if low.starts_with("walkie://") {
            out.push_str("walkie://[REDACTADO]");
        } else if token.len() >= 32 && token.chars().all(|c| c.is_ascii_hexdigit()) {
            out.push_str("[CLAVE-REDACTADA]");
        } else if low.starts_with("secret=")
            || low.starts_with("token=")
            || low.starts_with("key=")
            || low.starts_with("clave=")
        {
            let k = token.split('=').next().unwrap_or("key");
            out.push_str(k);
            out.push_str("=[REDACTADO]");
        } else {
            out.push_str(token);
        }
        out.push(' ');
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_acota_capacidad_y_summary_promedia() {
        let mut ring = DebugRing::new(2);
        ring.push(DebugSample {
            rtt_ms: 10.0,
            loss_pct: 0.0,
            underruns_total: 1,
            ..Default::default()
        });
        ring.push(DebugSample {
            rtt_ms: 20.0,
            loss_pct: 1.0,
            underruns_total: 3,
            ..Default::default()
        });
        ring.push(DebugSample {
            rtt_ms: 30.0,
            loss_pct: 2.0,
            underruns_total: 5,
            ..Default::default()
        });
        assert_eq!(ring.len(), 2);
        let s = CallQualitySummary::from_ring(&ring, 60);
        assert!((s.mean_rtt_ms - 25.0).abs() < 0.01);
        assert_eq!(s.underruns, 5);
    }

    #[test]
    fn sanea_claves_y_tickets() {
        let linea = "join walkie://abc123def clave 0123456789abcdef0123456789abcdef secret=XYZ";
        let limpia = sanitize_report_line(linea);
        assert!(!limpia.contains("abc123def"));
        assert!(!limpia.contains("0123456789abcdef"));
        assert!(!limpia.contains("XYZ"));
        assert!(limpia.contains("walkie://[REDACTADO]"));
        assert!(limpia.contains("[CLAVE-REDACTADA]"));
    }
}
