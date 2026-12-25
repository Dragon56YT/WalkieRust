// WalkieRust v.Dev: amigos y llamadas en grupo. Ver PLAN.md.
mod jitter;

use jitter::{boost_thread, Jitter};
use anyhow::{bail, Context, Result};
use bytes::Bytes;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use iroh::{endpoint::{presets, Connection}, Endpoint, EndpointId, SecretKey};
use std::{collections::{BTreeMap, HashMap, HashSet}, io::BufRead, path::PathBuf,
    sync::{Arc, Mutex}, time::{Duration, Instant}};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

const ALPN: &[u8] = b"walkierust/dev3";
const RATE: f64 = 24_000.0;
const CHUNK: usize = 120; // 5 ms
const MAX_PEOPLE: usize = 10;
const AUDIO: u8 = 0;
const PING: u8 = 1;
const PONG: u8 = 2;

type Buffers = Arc<Mutex<HashMap<EndpointId, Jitter>>>;
type Pings = Arc<Mutex<HashMap<EndpointId, f64>>>;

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

fn audio(tx: UnboundedSender<Vec<u8>>, buffers: Buffers) -> Result<(cpal::Stream, cpal::Stream)> {
    let host = cpal::default_host();
    let mic = host.default_input_device().context("no hay microfono")?;
    let speaker = host.default_output_device().context("no hay salida de audio")?;
    let in_cfg = mic.default_input_config()?;
    let out_cfg = speaker.default_output_config()?;
    if in_cfg.sample_format() != cpal::SampleFormat::F32 || out_cfg.sample_format() != cpal::SampleFormat::F32 {
        bail!("formato de audio no soportado (se esperaba f32)");
    }
    let ic = in_cfg.channels() as usize;
    let mut down = Resampler::new(in_cfg.sample_rate().0 as f64 / RATE);
    let mut chunk = vec![AUDIO, 0, 0, 0, 0];
    let mut seq = 0u32;
    let (mut in_boost, mut out_boost) = (false, false);
    let input = mic.build_input_stream(&in_cfg.config(), move |data: &[f32], _: &cpal::InputCallbackInfo| {
        if !in_boost { boost_thread(); in_boost = true; }
        for frame in data.chunks(ic) {
            down.push(frame.iter().sum::<f32>() / ic as f32, |s| {
                chunk.extend_from_slice(&((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes());
                if chunk.len() >= 5 + CHUNK * 2 {
                    chunk[1..5].copy_from_slice(&seq.to_le_bytes());
                    seq += 1;
                    let _ = tx.send(std::mem::replace(&mut chunk, vec![AUDIO, 0, 0, 0, 0]));
                }
            });
        }
    }, |e| eprintln!("error de micro: {e}"), None)?;
    let oc = out_cfg.channels() as usize;
    let mut up = Resampler::new(RATE / out_cfg.sample_rate().0 as f64);
    let output = speaker.build_output_stream(&out_cfg.config(), move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
        if !out_boost { boost_thread(); out_boost = true; }
        let mut all = buffers.lock().unwrap();
        for frame in data.chunks_mut(oc) {
            let v = up.pull(|| all.values_mut().map(|j| j.pop()).sum::<f32>().clamp(-1.0, 1.0));
            frame.fill(v);
        }
    }, |e| eprintln!("error de salida: {e}"), None)?;
    input.play()?;
    output.play()?;
    Ok((input, output))
}

enum Event {
    Line(String),
    In(Connection, String),
    Out(Connection),
    Joined(EndpointId),
    Left(EndpointId),
    Failed(EndpointId),
}

fn dial(endpoint: Endpoint, id: EndpointId, hello: String, tx: UnboundedSender<Event>) {
    tokio::spawn(async move {
        let result: Result<Connection> = async {
            let conn = endpoint.connect(id, ALPN).await?;
            let mut s = conn.open_uni().await?;
            s.write_all(hello.as_bytes()).await?;
            s.finish()?;
            Ok(conn)
        }.await;
        let _ = tx.send(match result { Ok(c) => Event::Out(c), Err(_) => Event::Failed(id) });
    });
}

fn listen(endpoint: Endpoint, tx: UnboundedSender<Event>) {
    tokio::spawn(async move {
        while let Some(incoming) = endpoint.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let result: Result<()> = async {
                    let conn = incoming.await?;
                    let mut r = conn.accept_uni().await?;
                    let hello = String::from_utf8(r.read_to_end(2048).await?)?;
                    let _ = tx.send(Event::In(conn, hello));
                    Ok(())
                }.await;
                if let Err(e) = result { eprintln!("llamada entrante fallida: {e}"); }
            });
        }
    });
}

fn read_peer(conn: Connection, buffers: Buffers, pings: Pings, start: Instant, tx: UnboundedSender<Event>) {
    tokio::spawn(async move {
        let id = conn.remote_id();
        let mut heard = false;
        while let Ok(packet) = conn.read_datagram().await {
            match packet.first() {
                Some(&AUDIO) => {
                    if !heard { heard = true; let _ = tx.send(Event::Joined(id)); }
                    if packet.len() == 5 + CHUNK * 2 {
                        let seq = u32::from_le_bytes([packet[1], packet[2], packet[3], packet[4]]);
                        buffers.lock().unwrap().entry(id).or_default().push(seq, &packet[5..]);
                    }
                }
                Some(&PING) => {
                    let mut p = packet.to_vec();
                    p[0] = PONG;
                    let _ = conn.send_datagram(Bytes::from(p));
                }
                Some(&PONG) if packet.len() == 9 => {
                    let mut b = [0u8; 8];
                    b.copy_from_slice(&packet[1..]);
                    let ms = (start.elapsed().as_micros() as u64).saturating_sub(u64::from_le_bytes(b)) as f64 / 1000.0;
                    pings.lock().unwrap().insert(id, ms);
                }
                _ => {}
            }
        }
        let _ = tx.send(Event::Left(id));
    });
}

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("WalkieRust")
}

fn load_key() -> Result<SecretKey> {
    let path = data_dir().join("identidad.key");
    if path.exists() {
        let bytes: [u8; 32] = std::fs::read(&path)?.try_into().ok().context("identidad.key danado")?;
        return Ok(SecretKey::from_bytes(&bytes));
    }
    let key = SecretKey::generate();
    std::fs::create_dir_all(data_dir())?;
    std::fs::write(path, key.to_bytes())?;
    Ok(key)
}

fn load_friends() -> BTreeMap<String, EndpointId> {
    std::fs::read_to_string(data_dir().join("amigos.txt")).unwrap_or_default().lines()
        .filter_map(|l| { let (n, id) = l.split_once(' ')?; Some((n.to_string(), id.parse().ok()?)) })
        .collect()
}

fn save_friends(f: &BTreeMap<String, EndpointId>) -> Result<()> {
    let text: String = f.iter().map(|(n, id)| format!("{n} {id}\n")).collect();
    std::fs::write(data_dir().join("amigos.txt"), text)?;
    Ok(())
}

const HELP: &str = "Comandos:
  codigo                 tu codigo de amigo
  add CODIGO NOMBRE      anadir amigo (nombre sin espacios)
  borrar NOMBRE
  amigos
  llamar NOMBRE [NOMBRE...]
  s / n                  aceptar o rechazar
  ping
  colgar
  salir";

async fn run() -> Result<()> {
    println!("WalkieRust v.Dev {} - EN DESARROLLO. Usad cascos.\nConectando...", env!("CARGO_PKG_VERSION"));
    let endpoint = Endpoint::builder(presets::N0)
        .secret_key(load_key()?).alpns(vec![ALPN.to_vec()]).bind().await?;
    endpoint.online().await;
    let me = endpoint.id();
    let mut friends = load_friends();
    println!("Tu codigo de amigo:\n{me}\n\n{HELP}");

    let (tx, mut events) = unbounded_channel();
    let (mic_tx, mut mic_rx) = unbounded_channel::<Vec<u8>>();
    let lines = tx.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let _ = lines.send(Event::Line(line));
        }
    });
    listen(endpoint.clone(), tx.clone());

    let buffers: Buffers = Default::default();
    let pings: Pings = Default::default();
    let start = Instant::now();
    let mut peers: HashMap<EndpointId, Connection> = HashMap::new();
    let mut allowed: HashSet<EndpointId> = HashSet::new();
    let mut early: HashMap<EndpointId, Connection> = HashMap::new();
    let mut ringing: Option<(Connection, Vec<EndpointId>)> = None;
    let mut streams = None;
    let mut timer = tokio::time::interval(Duration::from_secs(2));
    // La voz sale por su propia tarea, sin esperar a la consola
    let live: Arc<Mutex<Vec<Connection>>> = Default::default();
    let targets = live.clone();
    tokio::spawn(async move {
        while let Some(packet) = mic_rx.recv().await {
            let packet = Bytes::from(packet);
            for c in targets.lock().unwrap().iter() { let _ = c.send_datagram(packet.clone()); }
        }
    });

    loop {
        let mut join: Vec<Connection> = Vec::new();
        tokio::select! {
            _ = timer.tick() => {
                let mut p = vec![PING];
                p.extend_from_slice(&(start.elapsed().as_micros() as u64).to_le_bytes());
                for c in peers.values() { let _ = c.send_datagram(Bytes::from(p.clone())); }
            }
            Some(event) = events.recv() => {
                let name = |id: &EndpointId| friends.iter().find(|(_, v)| *v == id)
                    .map(|(n, _)| n.clone()).unwrap_or_else(|| id.to_string()[..8].to_string());
                match event {
                    Event::Out(c) => {
                        if allowed.contains(&c.remote_id()) { join.push(c) } else { c.close(0u32.into(), b"fin") }
                    }
                    Event::In(c, hello) => {
                        let id = c.remote_id();
                        let known = friends.values().any(|v| *v == id);
                        if hello == "J" && allowed.contains(&id) {
                            join.push(c);
                        } else if hello == "J" && known {
                            early.insert(id, c);
                        } else if let (true, true, Some(list)) =
                            (known, peers.is_empty() && ringing.is_none(), hello.strip_prefix("I "))
                        {
                            let members = list.split(',').filter_map(|s| s.parse().ok()).take(MAX_PEOPLE).collect();
                            println!("\x07{} te llama. Escribe s o n.", name(&id));
                            ringing = Some((c, members));
                        } else {
                            c.close(0u32.into(), b"no");
                        }
                    }
                    Event::Joined(id) => println!("{} esta en la llamada.", name(&id)),
                    Event::Failed(id) => println!("No se pudo conectar con {}.", name(&id)),
                    Event::Left(id) => {
                        if peers.remove(&id).is_some() {
                            buffers.lock().unwrap().remove(&id);
                            println!("{} ha salido.", name(&id));
                            if peers.is_empty() {
                                streams = None;
                                allowed.clear();
                                println!("Llamada terminada.");
                            }
                        }
                    }
                    Event::Line(line) => {
                        let words: Vec<&str> = line.split_whitespace().collect();
                        match words.as_slice() {
                            ["codigo"] => println!("{me}"),
                            ["add", code, n] => match code.parse::<EndpointId>() {
                                Ok(id) => { friends.insert(n.to_string(), id); save_friends(&friends)?; println!("Anadido."); }
                                Err(_) => println!("Codigo no valido."),
                            },
                            ["borrar", n] => { friends.remove(*n); save_friends(&friends)?; }
                            ["amigos"] => friends.keys().for_each(|n| println!("- {n}")),
                            ["llamar", names @ ..] if !names.is_empty() => {
                                let ids: Vec<EndpointId> = names.iter().filter_map(|n| friends.get(*n).copied()).collect();
                                if !allowed.is_empty() || ringing.is_some() {
                                    println!("Primero cuelga o responde.");
                                } else if ids.len() != names.len() || ids.len() >= MAX_PEOPLE {
                                    println!("Revisa los nombres (maximo 9 amigos).");
                                } else {
                                    allowed = ids.iter().copied().collect();
                                    let list: Vec<String> = ids.iter().chain([&me]).map(|i| i.to_string()).collect();
                                    for id in ids { dial(endpoint.clone(), id, format!("I {}", list.join(",")), tx.clone()); }
                                    println!("Llamando...");
                                }
                            }
                            ["s"] => if let Some((c, members)) = ringing.take() {
                                allowed = members.iter().copied().filter(|m| *m != me).collect();
                                allowed.insert(c.remote_id());
                                // Entre invitados, conecta el de id menor
                                for m in &allowed {
                                    if *m != c.remote_id() && me.as_bytes() < m.as_bytes() {
                                        dial(endpoint.clone(), *m, "J".into(), tx.clone());
                                    }
                                }
                                for (id, e) in early.drain() {
                                    if allowed.contains(&id) { join.push(e) }
                                }
                                join.push(c);
                            },
                            ["n"] => if let Some((c, _)) = ringing.take() { c.close(0u32.into(), b"no"); },
                            ["ping"] => for (id, ms) in pings.lock().unwrap().iter() {
                                if peers.contains_key(id) {
                                    let (buf, cuts) = buffers.lock().unwrap().get(id).map(|j| (j.target * 5, j.cuts)).unwrap_or_default();
                                    println!("{}: ping {ms:.0} ms, buffer {buf} ms, cortes {cuts}", name(id));
                                }
                            },
                            ["colgar"] => {
                                for (_, c) in peers.drain() { c.close(0u32.into(), b"fin"); }
                                allowed.clear();
                                early.clear();
                                buffers.lock().unwrap().clear();
                                streams = None;
                                println!("Has colgado.");
                            }
                            ["salir"] => break,
                            _ => println!("{HELP}"),
                        }
                    }
                }
            }
        }
        for c in join {
            read_peer(c.clone(), buffers.clone(), pings.clone(), start, tx.clone());
            peers.insert(c.remote_id(), c);
            if streams.is_none() {
                match audio(mic_tx.clone(), buffers.clone()) {
                    Ok(s) => streams = Some(s),
                    Err(e) => println!("ERROR de audio: {e:#}"),
                }
            }
        }
        *live.lock().unwrap() = peers.values().cloned().collect();
    }
    endpoint.close().await;
    Ok(())
}

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        println!("\nERROR: {e:#}\nPulsa Enter para salir.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
}
