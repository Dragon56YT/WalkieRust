// Walkie, fase 1: voz entre dos PCs y medida de latencia. Ver PLAN.md.
use anyhow::{bail, Context, Result};
use bytes::Bytes;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use iroh::{endpoint::presets, Endpoint, EndpointId};
use std::{collections::VecDeque, io::stdin, sync::{Arc, Mutex}, time::{Duration, Instant}};

const ALPN: &[u8] = b"walkie/0";
const RATE: f64 = 24_000.0;
const CHUNK: usize = 120; // 5 ms
const MAX_BUFFER: usize = 1920; // 80 ms
const AUDIO: u8 = 0;
const PING: u8 = 1;
const PONG: u8 = 2;

/// Remuestreo lineal. step = frecuencia de entrada / frecuencia de salida
struct Resampler { step: f64, pos: f64, last: f32, cur: f32 }
impl Resampler {
    fn new(step: f64) -> Self { Self { step, pos: 0.0, last: 0.0, cur: 0.0 } }
    fn push(&mut self, s: f32, mut out: impl FnMut(f32)) {
        while self.pos < 1.0 {
            out(self.last + (s - self.last) * self.pos as f32);
            self.pos += self.step;
        }
        self.pos -= 1.0;
        self.last = s;
    }
    fn pull(&mut self, mut next: impl FnMut() -> f32) -> f32 {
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

async fn run() -> Result<()> {
    println!("WALKIE (fase 1). Usad cascos.\nConectando...");
    let endpoint = Endpoint::builder(presets::N0).alpns(vec![ALPN.to_vec()]).bind().await?;
    endpoint.online().await;
    println!("\nTu codigo:\n{}\n", endpoint.id());
    println!("Pega el codigo de tu amigo y pulsa Enter (o Enter vacio para esperar su llamada):");
    let mut line = String::new();
    stdin().read_line(&mut line)?;
    let conn = if line.trim().is_empty() {
        println!("Esperando llamada...");
        endpoint.accept().await.context("conexion cerrada")?.await?
    } else {
        let id: EndpointId = line.trim().parse().context("codigo no valido")?;
        println!("Llamando...");
        endpoint.connect(id, ALPN).await?
    };

    let host = cpal::default_host();
    let mic = host.default_input_device().context("no hay microfono")?;
    let speaker = host.default_output_device().context("no hay salida de audio")?;
    let in_cfg = mic.default_input_config()?;
    let out_cfg = speaker.default_output_config()?;
    if in_cfg.sample_format() != cpal::SampleFormat::F32 || out_cfg.sample_format() != cpal::SampleFormat::F32 {
        bail!("formato de audio no soportado todavia (se esperaba f32)");
    }

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let in_channels = in_cfg.channels() as usize;
    let mut down = Resampler::new(in_cfg.sample_rate().0 as f64 / RATE);
    let mut chunk = vec![AUDIO];
    let input = mic.build_input_stream(
        &in_cfg.config(),
        move |data: &[f32], _: &cpal::InputCallbackInfo| {
            for frame in data.chunks(in_channels) {
                let mono = frame.iter().sum::<f32>() / in_channels as f32;
                down.push(mono, |s| {
                    let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                    chunk.extend_from_slice(&v.to_le_bytes());
                    if chunk.len() > CHUNK * 2 {
                        let _ = tx.send(std::mem::replace(&mut chunk, vec![AUDIO]));
                    }
                });
            }
        },
        |e| eprintln!("error de micro: {e}"),
        None,
    )?;

    let buffer = Arc::new(Mutex::new(VecDeque::<f32>::new()));
    let play = buffer.clone();
    let out_channels = out_cfg.channels() as usize;
    let mut up = Resampler::new(RATE / out_cfg.sample_rate().0 as f64);
    let output = speaker.build_output_stream(
        &out_cfg.config(),
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            let mut q = play.lock().unwrap();
            for frame in data.chunks_mut(out_channels) {
                let v = up.pull(|| q.pop_front().unwrap_or(0.0));
                frame.fill(v);
            }
        },
        |e| eprintln!("error de salida: {e}"),
        None,
    )?;
    input.play()?;
    output.play()?;
    println!("En llamada. Cierra la ventana para colgar.");

    let start = Instant::now();
    let mut ping = tokio::time::interval(Duration::from_secs(3));
    loop {
        tokio::select! {
            Some(packet) = rx.recv() => { let _ = conn.send_datagram(Bytes::from(packet)); }
            _ = ping.tick() => {
                let mut p = vec![PING];
                p.extend_from_slice(&(start.elapsed().as_micros() as u64).to_le_bytes());
                let _ = conn.send_datagram(Bytes::from(p));
            }
            packet = conn.read_datagram() => {
                let packet = packet.context("se ha cortado la llamada")?;
                match packet.first() {
                    Some(&AUDIO) => {
                        let mut q = buffer.lock().unwrap();
                        q.extend(packet[1..].chunks_exact(2)
                            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / i16::MAX as f32));
                        while q.len() > MAX_BUFFER { q.pop_front(); }
                    }
                    Some(&PING) => {
                        let mut p = packet.to_vec();
                        p[0] = PONG;
                        let _ = conn.send_datagram(Bytes::from(p));
                    }
                    Some(&PONG) if packet.len() == 9 => {
                        let sent = u64::from_le_bytes(packet[1..9].try_into()?);
                        let ms = (start.elapsed().as_micros() as u64).saturating_sub(sent) as f64 / 1000.0;
                        println!("Ping: {ms:.0} ms");
                    }
                    _ => {}
                }
            }
        }
    }
}

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        println!("\nERROR: {e:#}");
    }
    println!("Pulsa Enter para salir.");
    let _ = stdin().read_line(&mut String::new());
}
