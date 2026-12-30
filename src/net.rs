//! Red: iroh (QUIC), saludos de control por stream fiable, chat, voz Opus,
//! ping con contador "te reciben", despedida (Q1) y nombre visible (N1).

use crate::audio::{AudioPkt, Ctl};
use crate::log;
pub use crate::protocol::{
    chat_bytes, decode_audio, decode_audio_end, decode_chat, decode_desk, decode_desk_end,
    decode_ping, decode_pong, encode_ping, encode_pong, parse_hello, Hello, ALPN, AUDIO, AUDIO_END,
    CHAT, DESK_AUDIO, DESK_AUDIO_END, FILE, PING, PONG, VIDEO_CAMERA, VIDEO_SCREEN, VIDEO_STOP,
};
use crate::state::Peers;
use anyhow::Result;
use bytes::Bytes;
use iroh::{
    endpoint::presets, endpoint::Connection, endpoint::IdleTimeout, endpoint::QuicTransportConfig,
    endpoint::RecvStream, endpoint::VarInt, Endpoint, EndpointId, SecretKey,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver as StdReceiver;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// Tope de lectura de un stream uni de control/chat (salvo archivos, que van
/// por su propio camino). Cubre el PEOR caso del chat: 2000 caracteres de
/// 4 bytes UTF-8 + cabecera = 8003 bytes. Antes era 4096 y los mensajes
/// largos se descartaban en silencio en el receptor (bug-hunt beta7, A-1).
pub const MAX_UNI_MSG: usize = 8200;

#[cfg(test)]
fn test_lookup() -> &'static iroh::address_lookup::memory::MemoryLookup {
    static L: OnceLock<iroh::address_lookup::memory::MemoryLookup> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// Origen monotónico único compartido por `ping_loop` y `conn_task`.
fn epoch_us() -> u64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed().as_micros() as u64
}

#[derive(Debug)]
pub enum ReplyKind {
    Reject,
    Busy,
    Version,
}

/// Eventos de red hacia la lógica.
pub enum NetEvent {
    DialedOk(EndpointId, Connection, u64),
    DialedFail(EndpointId),
    Incoming(EndpointId, Connection, Hello, u64),
    Reply(EndpointId, ReplyKind),
    Bye(EndpointId, u64),
    PeerName(EndpointId, String),
    Announce(EndpointId, EndpointId), // quien lo envía, nuevo invitado
    Chat(EndpointId, String),
    FileStream(EndpointId, RecvStream),
    Closed(EndpointId, u64),
}

pub struct Net {
    pub endpoint: Endpoint,
    pub me: EndpointId,
    pub events: UnboundedSender<NetEvent>,
    pub peers: Peers,
    tags: AtomicU64,
}

impl Net {
    pub async fn start(key: SecretKey, peers: Peers) -> Result<(Net, UnboundedReceiver<NetEvent>)> {
        // Perfil QUIC ultra-baja latencia y alta fluidez en voz y vídeo.
        let mut qcfg_builder = QuicTransportConfig::builder()
            .initial_rtt(Duration::from_millis(10))
            .keep_alive_interval(Duration::from_secs(3))
            .datagram_receive_buffer_size(Some(256 * 1024))
            .datagram_send_buffer_size(256 * 1024)
            .stream_receive_window(VarInt::from_u32(256 * 1024))
            .receive_window(VarInt::from_u32(512 * 1024))
            .allow_spin(false);
        if let Ok(idle) = IdleTimeout::try_from(Duration::from_secs(15)) {
            qcfg_builder = qcfg_builder.max_idle_timeout(Some(idle));
        }
        // Las pruebas usan solo la red local (sin repetidores ni DNS): así no
        // fallan por culpa de internet en GitHub Actions.
        #[cfg(test)]
        let base = Endpoint::builder(presets::Minimal)
            .relay_mode(iroh::RelayMode::Disabled)
            .address_lookup(test_lookup().clone());
        #[cfg(not(test))]
        let base = Endpoint::builder(presets::N0);
        let endpoint = base
            .secret_key(key)
            .alpns(vec![ALPN.to_vec()])
            .transport_config(qcfg_builder.build())
            .bind()
            .await?;
        #[cfg(test)]
        test_lookup().add_endpoint_info(endpoint.addr());
        // Conecta a los repetidores en segundo plano: arranque instantáneo.
        let ep_bg = endpoint.clone();
        tokio::spawn(async move {
            let online = tokio::time::timeout(Duration::from_secs(8), ep_bg.online()).await;
            if online.is_err() {
                log::warn("red: timeout conectando a repetidores (modo local posible)");
            } else {
                log::info("red: conectado a iroh (N0)");
            }
        });
        let (tx, rx) = unbounded_channel();
        Ok((
            Net {
                me: endpoint.id(),
                endpoint,
                events: tx,
                peers,
                tags: AtomicU64::new(1),
            },
            rx,
        ))
    }

    fn next_tag(&self) -> u64 {
        self.tags.fetch_add(1, Ordering::Relaxed)
    }

    /// Llama a alguien: abre conexión y envía el saludo por stream fiable.
    pub fn dial(&self, id: EndpointId, hello: String, my_name: String) -> u64 {
        let tag = self.next_tag();
        let ep = self.endpoint.clone();
        let ev = self.events.clone();
        let peers = self.peers.clone();
        tokio::spawn(async move {
            let result: Result<Connection> = async {
                let conn = ep.connect(id, ALPN).await?;
                let mut s = conn.open_uni().await?;
                s.write_all(hello.as_bytes()).await?;
                s.finish()?;
                if !my_name.is_empty() {
                    if let Ok(mut ns) = conn.open_uni().await {
                        let _ = ns.write_all(format!("N1 {my_name}").as_bytes()).await;
                        let _ = ns.finish();
                    }
                }
                Ok(conn)
            }
            .await;
            match result {
                Ok(c) => {
                    let _ = ev.send(NetEvent::DialedOk(id, c.clone(), tag));
                    conn_task(c, id, tag, ev, peers);
                }
                Err(e) => {
                    let short: String = id.to_string().chars().take(8).collect();
                    let err_txt = format!("{e}");
                    if err_txt.to_lowercase().contains("alpn") {
                        log::warn(&format!("red: {short} usa otra versión de WalkieRust"));
                        let _ = ev.send(NetEvent::Reply(id, ReplyKind::Version));
                    } else {
                        log::warn(&format!("red: fallo al conectar con {short}: {err_txt}"));
                        let _ = ev.send(NetEvent::DialedFail(id));
                    }
                }
            }
        });
        tag
    }

    /// Escribe en un stream uni de una conexión ya abierta.
    pub fn uni_write(conn: &Connection, payload: Vec<u8>) {
        let c = conn.clone();
        tokio::spawn(async move {
            if let Ok(mut s) = c.open_uni().await {
                let _ = s.write_all(&payload).await;
                let _ = s.finish();
            }
        });
    }

    /// Envía el nombre visible (miniperfil) a una conexión.
    pub fn send_name(conn: &Connection, name: &str) {
        let clean = name.trim();
        if !clean.is_empty() {
            Self::uni_write(conn, format!("N1 {clean}").into_bytes());
        }
    }

    /// Avisa a los demás de que entra alguien nuevo (malla en curso).
    pub fn announce(conns: &[Connection], new: EndpointId) {
        for c in conns {
            Self::uni_write(c, format!("A1 {new}").into_bytes());
        }
    }

    /// Envía chat a todos los de la llamada.
    pub fn send_chat(conns: &[Connection], text: &str) {
        let payload = chat_bytes(text);
        for c in conns {
            Self::uni_write(c, payload.clone());
        }
    }

    /// Escucha conexiones entrantes.
    pub fn listen(&self) {
        let ep = self.endpoint.clone();
        let ev = self.events.clone();
        let peers = self.peers.clone();
        let tags = Arc::new(AtomicU64::new(
            self.tags.load(Ordering::Relaxed) + 1_000_000,
        ));
        tokio::spawn(async move {
            let err_state: Arc<std::sync::Mutex<Option<(String, Instant, u32)>>> =
                Arc::new(std::sync::Mutex::new(None));
            while let Some(incoming) = ep.accept().await {
                let ev = ev.clone();
                let peers = peers.clone();
                let err_state = err_state.clone();
                let tag = tags.fetch_add(1, Ordering::Relaxed);
                tokio::spawn(async move {
                    match incoming.await {
                        Ok(conn) => {
                            let id = conn.remote_id();
                            match conn.accept_uni().await {
                                Ok(mut r) => match r.read_to_end(MAX_UNI_MSG).await {
                                    Ok(hello) => {
                                        if hello.first() == Some(&CHAT) {
                                            if let Some(text) = decode_chat(&hello) {
                                                let _ = ev.send(NetEvent::Chat(id, text));
                                            }
                                        } else {
                                            let _ = ev.send(NetEvent::Incoming(
                                                id,
                                                conn.clone(),
                                                parse_hello(&hello),
                                                tag,
                                            ));
                                        }
                                        conn_task(conn, id, tag, ev.clone(), peers.clone());
                                    }
                                    Err(e) => {
                                        log::warn(&format!("saludo entrante fallido: {e}"));
                                    }
                                },
                                Err(e) => {
                                    log::warn(&format!("stream entrante fallido: {e}"));
                                }
                            }
                        }
                        Err(e) => {
                            let msg = format!("{e}");
                            let now = Instant::now();
                            let mut st = err_state.lock().unwrap();
                            match &mut *st {
                                Some((prev, at, count))
                                    if *prev == msg && at.elapsed() < Duration::from_secs(60) =>
                                {
                                    *count += 1;
                                }
                                _ => {
                                    if let Some((_, _, count)) = st.take() {
                                        if count > 0 {
                                            log::warn(&format!(
                                                "llamadas entrantes fallidas repetidas: {count} veces"
                                            ));
                                        }
                                    }
                                    log::warn(&format!("llamada entrante fallida: {msg}"));
                                    *st = Some((msg, now, 0));
                                }
                            }
                        }
                    }
                });
            }
        });
    }
}

/// Lee todo lo que llega por una conexión: voz Opus, fin de frase, ping/pong y streams uni.
fn conn_task(
    conn: Connection,
    id: EndpointId,
    tag: u64,
    ev: UnboundedSender<NetEvent>,
    peers: Peers,
) {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                d = conn.read_datagram() => {
                    match d {
                        Ok(p) => handle_datagram(&p, id, &conn, &peers),
                        Err(_) => break,
                    }
                }
                u = conn.accept_uni() => {
                    match u {
                        Ok(mut s) => {
                            let mut tag_byte = [0u8; 1];
                            match s.read_exact(&mut tag_byte).await {
                                Ok(()) if tag_byte[0] == FILE => {
                                    // Stream de archivo/imagen: se despacha aparte sin bloquear voz ni ping.
                                    let _ = ev.send(NetEvent::FileStream(id, s));
                                    continue;
                                }
                                Ok(()) => {}
                                Err(_) => continue,
                            }
                            let rest = match s.read_to_end(MAX_UNI_MSG).await {
                                Ok(r) => r,
                                Err(_) => continue,
                            };
                            let mut b = Vec::with_capacity(1 + rest.len());
                            b.push(tag_byte[0]);
                            b.extend_from_slice(&rest);
                            if b.first() == Some(&CHAT) {
                                if let Some(text) = decode_chat(&b) {
                                    let _ = ev.send(NetEvent::Chat(id, text));
                                }
                            } else if let Some(new) = String::from_utf8_lossy(&b).strip_prefix("A1 ") {
                                if let Ok(new) = new.trim().parse::<EndpointId>() {
                                    let _ = ev.send(NetEvent::Announce(id, new));
                                }
                            } else {
                                match parse_hello(&b) {
                                    Hello::Join => {
                                        let _ = ev.send(NetEvent::Incoming(id, conn.clone(), Hello::Join, tag));
                                    }
                                    Hello::Invite(ids) => {
                                        let _ = ev.send(NetEvent::Incoming(id, conn.clone(), Hello::Invite(ids), tag));
                                    }
                                    Hello::Reject => { let _ = ev.send(NetEvent::Reply(id, ReplyKind::Reject)); }
                                    Hello::Busy => { let _ = ev.send(NetEvent::Reply(id, ReplyKind::Busy)); }
                                    Hello::Version => { let _ = ev.send(NetEvent::Reply(id, ReplyKind::Version)); }
                                    Hello::Bye => { let _ = ev.send(NetEvent::Bye(id, tag)); }
                                    Hello::Name(name) => { let _ = ev.send(NetEvent::PeerName(id, name)); }
                                    other => {
                                        let _ = ev.send(NetEvent::Incoming(id, conn.clone(), other, tag));
                                    }
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
        }
        let _ = ev.send(NetEvent::Closed(id, tag));
    });
}

fn handle_datagram(p: &Bytes, id: EndpointId, conn: &Connection, peers: &Peers) {
    match p.first() {
        Some(&AUDIO) => {
            if let Some((seq, opus)) = decode_audio(p) {
                if let Some(peer) = peers.lock().unwrap().get_mut(&id) {
                    peer.rx_frames = peer.rx_frames.wrapping_add(1);
                    peer.jitter.push(seq, opus);
                }
            } else {
                crate::diag::event(&format!("rx_audio_bad len={}", p.len()));
            }
        }
        Some(&AUDIO_END) => {
            if let Some(last_seq) = decode_audio_end(p) {
                if let Some(peer) = peers.lock().unwrap().get_mut(&id) {
                    peer.jitter.mark_end(last_seq);
                }
            }
        }
        // Beta 0.11 · Fase 4: vídeo por datagrama (pantalla o cámara). El
        // reensamblado es barato (memcpy) y la decodificación JPEG pasa a su
        // propio hilo — el hilo de red NUNCA decodifica (la voz manda).
        Some(&VIDEO_SCREEN) | Some(&VIDEO_CAMERA) => {
            crate::video::rx_datagram(p, peers, id);
        }
        Some(&VIDEO_STOP) => {
            crate::video::rx_stop(p, peers, id);
        }
        // Beta 0.11 · Fase 5: audio de escritorio — jitter PROPIO por
        // participante, independiente del de voz (§1.5).
        Some(&DESK_AUDIO) => {
            if let Some((seq, opus)) = decode_desk(p) {
                if let Some(peer) = peers.lock().unwrap().get_mut(&id) {
                    peer.desk.push(seq, opus);
                    peer.desk_rx = peer.desk_rx.wrapping_add(1);
                }
            }
        }
        Some(&DESK_AUDIO_END) => {
            if let Some(last_seq) = decode_desk_end(p) {
                if let Some(peer) = peers.lock().unwrap().get_mut(&id) {
                    peer.desk.mark_end(last_seq);
                }
            }
        }
        Some(&PING) => {
            if let Some(ts) = decode_ping(p) {
                let rx_frames = peers
                    .lock()
                    .unwrap()
                    .get(&id)
                    .map(|peer| peer.rx_frames)
                    .unwrap_or(0);
                let pong = encode_pong(ts, rx_frames);
                let _ = conn.send_datagram(Bytes::copy_from_slice(&pong));
            }
        }
        Some(&PONG) => {
            if let Some((sent_us, remote_rx)) = decode_pong(p) {
                let ms = epoch_us().saturating_sub(sent_us) as f64 / 1000.0;
                if let Some(peer) = peers.lock().unwrap().get_mut(&id) {
                    peer.ping = ms;
                    if remote_rx != peer.remote_rx_frames {
                        peer.remote_rx_frames = remote_rx;
                        peer.remote_rx_at = Instant::now();
                    }
                }
            }
        }
        _ => {}
    }
}

/// Tipo de ruta sin exponer direcciones IP (para el informe y diagnóstico).
pub fn peer_route(conn: &Connection) -> &'static str {
    let mut has_direct = false;
    let mut has_relay = false;
    let paths = conn.paths();
    for path in &paths {
        if path.is_selected() {
            if path.is_ip() {
                has_direct = true;
            } else if path.is_relay() {
                has_relay = true;
            }
        }
    }
    if has_direct {
        "directo"
    } else if has_relay {
        "repetidor"
    } else {
        "desconocida"
    }
}

/// Hilo de prioridad máxima que reparte voz Opus sin retener `peers.lock()` ni clonar en llamadas 1:1.
pub fn voice_thread(peers: Peers, ctl: Arc<Ctl>, rx: StdReceiver<AudioPkt>) {
    crate::jitter::boost_net_thread();
    let mut conns: Vec<Connection> = Vec::with_capacity(10);
    let mut last_send_err: Option<Instant> = None;
    while let Ok(pkt) = rx.recv() {
        let bytes = match pkt {
            AudioPkt::Frame { buf, len } => Bytes::copy_from_slice(&buf[..len]),
            AudioPkt::End(buf) => Bytes::copy_from_slice(&buf),
        };
        conns.clear();
        {
            let g = peers.lock().unwrap();
            for p in g.values() {
                conns.push(p.conn.clone());
            }
        }
        let n = conns.len();
        if n == 0 {
            continue;
        }
        let mut bytes_opt = Some(bytes);
        for (idx, c) in conns.iter().enumerate() {
            let payload = if idx + 1 == n {
                bytes_opt.take().unwrap()
            } else {
                bytes_opt.as_ref().unwrap().clone()
            };
            let len = payload.len();
            match c.send_datagram(payload) {
                Ok(()) => {
                    ctl.tx_net_ok.fetch_add(1, Ordering::Relaxed);
                }
                Err(e) => {
                    ctl.tx_net_err.fetch_add(1, Ordering::Relaxed);
                    let should_log = last_send_err
                        .map(|t| t.elapsed() >= Duration::from_secs(3))
                        .unwrap_or(true);
                    if should_log {
                        last_send_err = Some(Instant::now());
                        let msg = format!("red: send_datagram fallo (len={len}): {e}");
                        log::warn(&msg);
                        crate::diag::event(&msg);
                    }
                }
            }
        }
    }
}

/// Ping cada 1 s (13 B/s: detecta ruta directa y pérdida el doble de rápido).
pub fn ping_loop(peers: Peers) {
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(Duration::from_secs(1));
        loop {
            timer.tick().await;
            let raw = encode_ping(epoch_us());
            let b = Bytes::copy_from_slice(&raw);
            let conns: Vec<Connection> = {
                let g = peers.lock().unwrap();
                g.values().map(|p| p.conn.clone()).collect()
            };
            for c in conns {
                let _ = c.send_datagram(b.clone());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jitter::Jitter;
    use crate::protocol::{encode_opus_into, AUDIO_FRAME_SAMPLES, AUDIO_PACKET_MAX};
    use crate::state::Peer;
    use rusty_opus::{Application, OpusEncoder};
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[test]
    fn chat_peor_caso_cabe_en_el_tope_uni() {
        // Regresión A-1 (bug-hunt beta7): el mensaje de chat más grande posible
        // (2000 caracteres de 4 bytes) debe caber en el tope de read_to_end.
        let txt: String = "\u{1F600}".repeat(2000);
        let b = chat_bytes(&txt);
        assert_eq!(b.len(), 3 + 8000, "2000 caracteres de 4 bytes + cabecera");
        assert!(
            b.len() <= MAX_UNI_MSG,
            "el chat máximo debe caber en el tope de read_to_end"
        );
        assert_eq!(decode_chat(&b).as_deref(), Some(txt.as_str()));
    }

    #[test]
    fn iroh_datagram_opus_roundtrip_and_pong_rx() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let k1 = SecretKey::generate();
            let k2 = SecretKey::generate();
            let id1 = k1.public();
            let id2 = k2.public();
            let p1: Peers = Arc::new(Mutex::new(HashMap::new()));
            let p2: Peers = Arc::new(Mutex::new(HashMap::new()));

            let (n1, mut rx1) = Net::start(k1, p1.clone()).await.unwrap();
            let (n2, mut rx2) = Net::start(k2, p2.clone()).await.unwrap();
            n1.listen();
            n2.listen();

            // Esperar a que ambos conecten por relay/directo en el test
            tokio::time::sleep(Duration::from_secs(2)).await;

            // N1 llama a N2 con I1
            let tag1 = n1.dial(id2, format!("I1 {id1},{id2}"), "PC1".into());
            let c1 = match tokio::time::timeout(Duration::from_secs(10), rx1.recv())
                .await
                .expect("dial ok timeout")
                .unwrap()
            {
                NetEvent::DialedOk(_, c, _) => c,
                _ => panic!("esperaba DialedOk"),
            };

            let c2 = loop {
                match tokio::time::timeout(Duration::from_secs(10), rx2.recv())
                    .await
                    .expect("incoming timeout")
                    .unwrap()
                {
                    NetEvent::Incoming(_, c, Hello::Invite(_), t) => break (c, t),
                    _ => continue,
                }
            };

            p1.lock().unwrap().insert(
                id2,
                Peer {
                    name: "PC2".into(),
                    conn: c1.clone(),
                    jitter: Jitter::default(),
                    ping: 0.0,
                    volume: 1.0,
                    muted: false,
                    level: 0.0,
                    joined: Instant::now(),
                    leveler: Default::default(),
                    tag: tag1,
                    rx_frames: 0,
                    remote_rx_frames: 0,
                    remote_rx_at: Instant::now(),
                    solo: false,
                    video: crate::video::PeerVideo::default(),
                    desk: Jitter::default(),
                    desk_rx: 0,
                },
            );
            p2.lock().unwrap().insert(
                id1,
                Peer {
                    name: "PC1".into(),
                    conn: c2.0.clone(),
                    jitter: Jitter::default(),
                    ping: 0.0,
                    volume: 1.0,
                    muted: false,
                    level: 0.0,
                    joined: Instant::now(),
                    leveler: Default::default(),
                    tag: c2.1,
                    rx_frames: 0,
                    remote_rx_frames: 0,
                    remote_rx_at: Instant::now(),
                    solo: false,
                    video: crate::video::PeerVideo::default(),
                    desk: Jitter::default(),
                    desk_rx: 0,
                },
            );

            // Codificar 20 tramas reales Opus 48 kHz 10 ms y enviar por c1 -> c2
            let mut enc = OpusEncoder::new(48_000, 1, Application::Voip).unwrap();
            enc.bitrate_bps = 48_000;
            enc.complexity = 5;
            enc.use_inband_fec = true;
            enc.packet_loss_perc = 5;
            enc.use_dtx = true;

            let mut pcm = [0.0f32; AUDIO_FRAME_SAMPLES];
            let mut opus_out = [0u8; AUDIO_PACKET_MAX];
            let mut pkt_buf = [0u8; AUDIO_PACKET_MAX];
            let max_dg = c1.max_datagram_size();
            eprintln!("MAX_DG={max_dg:?}");

            // También probar `voice_thread` real con un canal mpsc
            let ctl_tx = Arc::new(Ctl::new(0, 0.0, 0.6));
            let (vtx, vrx) = std::sync::mpsc::channel();
            let p1_vt = p1.clone();
            let ctl_vt = ctl_tx.clone();
            let vt_handle = std::thread::spawn(move || voice_thread(p1_vt, ctl_vt, vrx));

            for seq in 0u32..20 {
                for (i, s) in pcm.iter_mut().enumerate() {
                    *s = ((seq as usize * AUDIO_FRAME_SAMPLES + i) as f32
                        * 440.0
                        * std::f32::consts::TAU
                        / 48_000.0)
                        .sin()
                        * 0.3;
                }
                let n = enc.encode(&pcm, AUDIO_FRAME_SAMPLES, &mut opus_out).unwrap();
                let len = encode_opus_into(&mut pkt_buf, seq, &opus_out[..n]);
                vtx.send(AudioPkt::Frame { buf: pkt_buf, len }).unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            drop(vtx);
            let _ = vt_handle.join();

            // Enviar PING y esperar PONG con remote_rx_frames
            let ping = encode_ping(epoch_us());
            c1.send_datagram(Bytes::copy_from_slice(&ping)).unwrap();
            tokio::time::sleep(Duration::from_millis(500)).await;

            let rx2_count = p2.lock().unwrap().get(&id1).unwrap().rx_frames;
            let remote_rx1 = p1.lock().unwrap().get(&id2).unwrap().remote_rx_frames;
            let ping1 = p1.lock().unwrap().get(&id2).unwrap().ping;
            let tx_ok = ctl_tx.tx_net_ok.load(Ordering::Relaxed);
            let tx_err = ctl_tx.tx_net_err.load(Ordering::Relaxed);
            eprintln!("tx_ok={tx_ok} tx_err={tx_err} rx2_count={rx2_count} remote_rx1={remote_rx1} ping1={ping1:.1}ms");
            assert_eq!(tx_ok, 20, "voice_thread debe enviar los 20 paquetes");
            assert_eq!(tx_err, 0, "no debe haber errores send_datagram");
            assert!(rx2_count > 0, "el receptor debe recibir tramas Opus");
            assert!(remote_rx1 > 0, "PONG debe confirmar tramas recibidas");
            assert!(ping1 > 0.0, "ping debe ser > 0 ms");
        });
    }
}
