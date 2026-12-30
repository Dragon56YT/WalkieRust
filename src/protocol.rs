//! Protocolo de WalkieRust (Alfa 1): Opus 48 kHz mono en tramas de 10 ms,
//! fin de frase limpio, contador "te reciben" piggybacked en PONG, despedida
//! explícita (Q1) y miniperfil de nombre (N1).

use iroh::EndpointId;

pub const ALPN: &[u8] = b"walkierust/alfa1";

pub const AUDIO: u8 = 0;
pub const PING: u8 = 1;
pub const PONG: u8 = 2;
pub const CHAT: u8 = 3;
pub const AUDIO_END: u8 = 4;
pub const FILE: u8 = 5;

pub const SAMPLE_RATE: u32 = 48_000;
pub const AUDIO_FRAME_SAMPLES: usize = 480; // 10 ms a 48 kHz
pub const MAX_OPUS_BYTES: usize = 256; // sobra para 48 kbps @ 10 ms (~60 B)
pub const AUDIO_PACKET_MAX: usize = 5 + MAX_OPUS_BYTES; // [0, seq u32 LE, opus...]
pub const AUDIO_END_BYTES: usize = 5; // [4, last_seq u32 LE]
pub const PING_BYTES: usize = 9; // [1, timestamp u64 LE]
pub const PONG_BYTES: usize = 13; // [2, timestamp u64 LE, rx_audio_frames u32 LE]

// Beta 0.11 · Video y audio de escritorio (Fases 3–5). Tramas de vídeo por
// datagrama QUIC troceadas: la pérdida de un fragmento descarta el frame
// entero (se prefiere tirar el frame tardío a acumular retardo, §1).
pub const VIDEO_SCREEN: u8 = 6; // [6, lane 0, frame u16, frag u16, total u16, jpeg...]
pub const VIDEO_CAMERA: u8 = 7; // [7, lane 1, mismo formato]
pub const DESK_AUDIO: u8 = 8; // [8, seq u32 LE, opus...] (loopback de escritorio)
pub const DESK_AUDIO_END: u8 = 9; // [9, last_seq u32 LE] fin de frase del escritorio
pub const VIDEO_STOP: u8 = 10; // [10, lane u8] fin inmediato de pantalla o cámara
/// Cabecera del fragmento de vídeo: kind + lane + frame + frag + total = 8 B.
pub const VIDEO_FRAG_HDR: usize = 8;
/// Carga útil por fragmento: holgada bajo el MTU de QUIC (~1200 B) y los
/// repetidores de iroh. 1000 B → ~1,4 MB/s @ 15 fps y 72 fragmentos máx. por frame.
pub const VIDEO_FRAG_PAYLOAD: usize = 1000;
/// Tope de un frame JPEG comprimido (el que no quepa se tira y se cuenta).
pub const VIDEO_FRAME_MAX: usize = 512 * 1024;
/// Máximo de fragmentos por frame (512 KB / 1000 B, con margen).
pub const VIDEO_FRAG_MAX: usize = 576;

/// Identificador de carril de vídeo: 0 = pantalla compartida, 1 = cámara.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Lane {
    Screen = 0,
    Camera = 1,
}

impl Lane {
    pub fn kind(self) -> u8 {
        match self {
            Lane::Screen => VIDEO_SCREEN,
            Lane::Camera => VIDEO_CAMERA,
        }
    }
    pub fn from_kind(kind: u8) -> Option<Self> {
        match kind {
            VIDEO_SCREEN => Some(Lane::Screen),
            VIDEO_CAMERA => Some(Lane::Camera),
            _ => None,
        }
    }
    pub fn name_es(self) -> &'static str {
        match self {
            Lane::Screen => "pantalla",
            Lane::Camera => "cámara",
        }
    }
}

/// Empaqueta un datagrama de fragmento de vídeo:
/// `[kind, lane, frame u16 LE, frag u16 LE, total u16 LE, payload...]`.
/// Devuelve los bytes totales escritos en `pkt` (≥ 8 + payload.len()).
pub fn write_video_frag(
    pkt: &mut [u8],
    lane: Lane,
    frame: u16,
    idx: u16,
    total: u16,
    payload: &[u8],
) -> usize {
    pkt[0] = lane.kind();
    pkt[1] = lane as u8;
    pkt[2..4].copy_from_slice(&frame.to_le_bytes());
    pkt[4..6].copy_from_slice(&idx.to_le_bytes());
    pkt[6..8].copy_from_slice(&total.to_le_bytes());
    let n = payload.len().min(pkt.len().saturating_sub(VIDEO_FRAG_HDR));
    pkt[8..8 + n].copy_from_slice(&payload[..n]);
    VIDEO_FRAG_HDR + n
}

/// Decodifica un datagrama de fragmento de vídeo (8 bytes de cabecera + payload).
pub fn decode_video_frag(p: &[u8]) -> Option<(u8, u16, u16, u16, &[u8])> {
    // `from_kind` valida de paso que el byte de tipo sea un carril válido
    let lane = Lane::from_kind(*p.first()?)?;
    if p.len() <= VIDEO_FRAG_HDR || p.len() > VIDEO_FRAG_HDR + VIDEO_FRAG_PAYLOAD {
        return None;
    }
    if p[1] != lane as u8 {
        return None;
    }
    let frame = u16::from_le_bytes([p[2], p[3]]);
    let idx = u16::from_le_bytes([p[4], p[5]]);
    let total = u16::from_le_bytes([p[6], p[7]]);
    if total == 0 || total > VIDEO_FRAG_MAX as u16 || idx >= total {
        return None;
    }
    Some((lane as u8, frame, idx, total, &p[8..]))
}

/// Señal de fin inmediato de vídeo (pantalla o cámara): `[10, lane]`.
pub fn encode_video_stop(lane: Lane) -> [u8; 2] {
    [VIDEO_STOP, lane as u8]
}

pub fn decode_video_stop(p: &[u8]) -> Option<Lane> {
    if p.len() == 2 && p[0] == VIDEO_STOP {
        match p[1] {
            0 => Some(Lane::Screen),
            1 => Some(Lane::Camera),
            _ => None,
        }
    } else {
        None
    }
}

/// Codifica audio de escritorio en el mismo formato que la voz pero con kind 8.
pub fn encode_desk_into(out: &mut [u8; AUDIO_PACKET_MAX], seq: u32, opus: &[u8]) -> usize {
    let n = opus.len().min(MAX_OPUS_BYTES);
    out[0] = DESK_AUDIO;
    out[1..5].copy_from_slice(&seq.to_le_bytes());
    out[5..5 + n].copy_from_slice(&opus[..n]);
    5 + n
}

pub fn decode_desk(p: &[u8]) -> Option<(u32, &[u8])> {
    if p.len() > 5 && p.len() <= AUDIO_PACKET_MAX && p[0] == DESK_AUDIO {
        let seq = u32::from_le_bytes([p[1], p[2], p[3], p[4]]);
        Some((seq, &p[5..]))
    } else {
        None
    }
}

pub fn encode_desk_end(last_seq: u32) -> [u8; AUDIO_END_BYTES] {
    let mut b = [0u8; AUDIO_END_BYTES];
    b[0] = DESK_AUDIO_END;
    b[1..5].copy_from_slice(&last_seq.to_le_bytes());
    b
}

pub fn decode_desk_end(p: &[u8]) -> Option<u32> {
    if p.len() == AUDIO_END_BYTES && p[0] == DESK_AUDIO_END {
        Some(u32::from_le_bytes([p[1], p[2], p[3], p[4]]))
    } else {
        None
    }
}

/// Saludo inicial o aviso de control por stream uni fiable.
#[derive(Debug, PartialEq, Eq)]
pub enum Hello {
    Invite(Vec<EndpointId>), // el anfitrión invita a esta malla
    Join,                    // me uno (invitado, malla o reconexión)
    Reject,                  // R1: rechazada
    Busy,                    // B1: ocupado
    Version,                 // V1: versión incompatible
    Bye,                     // Q1: colgar normal (no es caída)
    Name(String),            // N1 <nombre>: miniperfil visible
    RoomJoin {
        secret_hex: String,
        name: String,
    }, // W1 <hex> <nombre>
    RoomAccept {
        host: EndpointId,
        members: Vec<EndpointId>,
    }, // W2 <host> <lista>
    RoomLocked,              // W3: sala cerrada/llena/límite de peticiones
    Kick,                    // K1: expulsado por el anfitrión
    HostTransfer(EndpointId), // H1 <nuevo_host>
    FriendReq(String),       // F1 <nombre>: solicitud de amigo dentro de la llamada
    FriendAck(String),       // F2 <nombre>: solicitud de amigo aceptada
    Probe,                   // P1: sonda «¿quién está?» (responder P2 y nada más)
    ProbeAck,                // P2: respuesta a la sonda
    Unknown,
}

const B32_ALPHA: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn b32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 8 / 5 + 1);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32_ALPHA[((acc >> bits) & 0x1F) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(B32_ALPHA[((acc << (5 - bits)) & 0x1F) as usize] as char);
    }
    out
}

fn b32_val(c: u8) -> Option<u32> {
    let u = c.to_ascii_uppercase();
    B32_ALPHA.iter().position(|&x| x == u).map(|p| p as u32)
}

fn b32_decode(s: &str, expected_len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(expected_len);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for b in s.bytes() {
        let v = b32_val(b)?;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    if out.len() == expected_len {
        Some(out)
    } else {
        None
    }
}

pub fn secret_to_hex(secret: &[u8; 16]) -> String {
    let mut s = String::with_capacity(32);
    for b in secret {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

pub fn hex_to_secret(hex: &str) -> Option<[u8; 16]> {
    let h = hex.trim();
    if h.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Genera un ticket compacto `walkie://<base32>` (48 bytes = EndpointId + secreto 16 B).
pub fn format_room_ticket(host: &EndpointId, secret: &[u8; 16]) -> String {
    let mut raw = [0u8; 48];
    raw[..32].copy_from_slice(host.as_bytes());
    raw[32..].copy_from_slice(secret);
    format!("walkie://{}", b32_encode(&raw))
}

/// Decodifica un ticket `walkie://...` (acepta mayúsculas, minúsculas y espacios alrededor).
pub fn parse_room_ticket(input: &str) -> Option<(EndpointId, [u8; 16])> {
    let t = input.trim();
    let body = t
        .strip_prefix("walkie://")
        .or_else(|| t.strip_prefix("WALKIE://"))?;
    let body: String = body
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    let raw = b32_decode(&body, 48)?;
    let host_bytes: [u8; 32] = raw[..32].try_into().ok()?;
    let host = EndpointId::from_bytes(&host_bytes).ok()?;
    let secret: [u8; 16] = raw[32..].try_into().ok()?;
    Some((host, secret))
}

/// Comparación en tiempo constante para validar secretos de sala.
pub fn ct_eq_16(a: &[u8; 16], b: &[u8; 16]) -> bool {
    let mut diff = 0u8;
    for i in 0..16 {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// Código visual corto (SAS) derivado con BLAKE3 de ambos `EndpointId` ordenados.
/// Idéntico en ambos PCs (0 paquetes extra): sirve para verificar que no hay suplantación.
pub fn sas_code(a: &EndpointId, b: &EndpointId) -> String {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut h = blake3::Hasher::new();
    h.update(b"walkierust-sas-v1");
    if ab <= bb {
        h.update(ab);
        h.update(bb);
    } else {
        h.update(bb);
        h.update(ab);
    }
    let out = h.finalize();
    let x = out.as_bytes();
    format!("{:02X}{:02X}·{:02X}{:02X}", x[0], x[1], x[2], x[3])
}

/// Comparación segura ante desbordamiento de `u32` (RFC 1982).
/// Devuelve `true` si `a` es estrictamente anterior a `b`.
#[inline]
pub fn seq_lt(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

/// Codifica un paquete Opus en buffer fijo `[0, seq u32 LE, opus_bytes...]`
/// sin reservar memoria en heap. Devuelve la longitud total escrita.
pub fn encode_opus_into(out: &mut [u8; AUDIO_PACKET_MAX], seq: u32, opus: &[u8]) -> usize {
    let n = opus.len().min(MAX_OPUS_BYTES);
    out[0] = AUDIO;
    out[1..5].copy_from_slice(&seq.to_le_bytes());
    out[5..5 + n].copy_from_slice(&opus[..n]);
    5 + n
}

/// Decodifica un datagrama de audio `[0, seq u32 LE, opus_bytes...]`.
pub fn decode_audio(p: &[u8]) -> Option<(u32, &[u8])> {
    if p.len() > 5 && p.len() <= AUDIO_PACKET_MAX && p[0] == AUDIO {
        let seq = u32::from_le_bytes([p[1], p[2], p[3], p[4]]);
        Some((seq, &p[5..]))
    } else {
        None
    }
}

/// Marca de fin de frase (PTT soltado / pausa por voz).
pub fn encode_audio_end(last_seq: u32) -> [u8; AUDIO_END_BYTES] {
    let mut b = [0u8; AUDIO_END_BYTES];
    b[0] = AUDIO_END;
    b[1..5].copy_from_slice(&last_seq.to_le_bytes());
    b
}

pub fn decode_audio_end(p: &[u8]) -> Option<u32> {
    if p.len() == AUDIO_END_BYTES && p[0] == AUDIO_END {
        Some(u32::from_le_bytes([p[1], p[2], p[3], p[4]]))
    } else {
        None
    }
}

pub fn encode_ping(ts_us: u64) -> [u8; PING_BYTES] {
    let mut b = [0u8; PING_BYTES];
    b[0] = PING;
    b[1..9].copy_from_slice(&ts_us.to_le_bytes());
    b
}

pub fn decode_ping(p: &[u8]) -> Option<u64> {
    if p.len() == PING_BYTES && p[0] == PING {
        let mut ts = [0u8; 8];
        ts.copy_from_slice(&p[1..9]);
        Some(u64::from_le_bytes(ts))
    } else {
        None
    }
}

/// PONG lleva incluido `rx_frames`: cuántas tramas de voz he recibido de ti (0 paquetes extra).
pub fn encode_pong(ts_us: u64, rx_frames: u32) -> [u8; PONG_BYTES] {
    let mut b = [0u8; PONG_BYTES];
    b[0] = PONG;
    b[1..9].copy_from_slice(&ts_us.to_le_bytes());
    b[9..13].copy_from_slice(&rx_frames.to_le_bytes());
    b
}

pub fn decode_pong(p: &[u8]) -> Option<(u64, u32)> {
    if p.len() == PONG_BYTES && p[0] == PONG {
        let mut ts = [0u8; 8];
        ts.copy_from_slice(&p[1..9]);
        let rx = u32::from_le_bytes([p[9], p[10], p[11], p[12]]);
        Some((u64::from_le_bytes(ts), rx))
    } else {
        None
    }
}

pub fn parse_hello(b: &[u8]) -> Hello {
    let s = String::from_utf8_lossy(b);
    if let Some(list) = s.strip_prefix("I1 ") {
        let ids = list
            .split(',')
            .filter_map(|t| t.trim().parse().ok())
            .collect();
        Hello::Invite(ids)
    } else if let Some(name) = s.strip_prefix("N1 ") {
        let clean: String = name.trim().chars().take(32).collect();
        if clean.is_empty() {
            Hello::Unknown
        } else {
            Hello::Name(clean)
        }
    } else if let Some(rest) = s.strip_prefix("W1 ") {
        let rest = rest.trim();
        let (hex, name) = match rest.split_once(' ') {
            Some((h, n)) => (h.trim(), n.trim()),
            None => (rest, "Invitado"),
        };
        if hex_to_secret(hex).is_some() {
            let clean: String = name.chars().take(32).collect();
            Hello::RoomJoin {
                secret_hex: hex.to_ascii_lowercase(),
                name: if clean.is_empty() {
                    "Invitado".into()
                } else {
                    clean
                },
            }
        } else {
            Hello::Unknown
        }
    } else if let Some(rest) = s.strip_prefix("W2 ") {
        let mut parts = rest.trim().splitn(2, ' ');
        if let Some(host) = parts.next().and_then(|h| h.parse::<EndpointId>().ok()) {
            let members = parts
                .next()
                .map(|list| {
                    list.split(',')
                        .filter_map(|t| t.trim().parse().ok())
                        .collect()
                })
                .unwrap_or_default();
            Hello::RoomAccept { host, members }
        } else {
            Hello::Unknown
        }
    } else if let Some(id_str) = s.strip_prefix("H1 ") {
        match id_str.trim().parse::<EndpointId>() {
            Ok(id) => Hello::HostTransfer(id),
            Err(_) => Hello::Unknown,
        }
    } else if let Some(name) = s.strip_prefix("F1 ") {
        let clean: String = name.trim().chars().take(32).collect();
        Hello::FriendReq(if clean.is_empty() {
            "Amigo".into()
        } else {
            clean
        })
    } else if let Some(name) = s.strip_prefix("F2 ") {
        let clean: String = name.trim().chars().take(32).collect();
        Hello::FriendAck(if clean.is_empty() {
            "Amigo".into()
        } else {
            clean
        })
    } else {
        match s.trim() {
            "J1" => Hello::Join,
            "R1" => Hello::Reject,
            "B1" => Hello::Busy,
            "V1" => Hello::Version,
            "Q1" => Hello::Bye,
            "W3" => Hello::RoomLocked,
            "K1" => Hello::Kick,
            "P1" => Hello::Probe,
            "P2" => Hello::ProbeAck,
            _ => Hello::Unknown,
        }
    }
}

/// Un mensaje de chat viaja en stream fiable: `[3][longitud u16 LE][texto UTF-8]`.
pub fn chat_bytes(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let len = bytes.len().min(u16::MAX as usize);
    let mut v = Vec::with_capacity(3 + len);
    v.push(CHAT);
    v.extend_from_slice(&(len as u16).to_le_bytes());
    v.extend_from_slice(&bytes[..len]);
    v
}

pub fn decode_chat(b: &[u8]) -> Option<String> {
    if b.len() < 3 || b[0] != CHAT {
        return None;
    }
    let n = u16::from_le_bytes([b[1], b[2]]) as usize;
    if b.len() == 3 + n {
        String::from_utf8(b[3..].to_vec()).ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    #[test]
    fn opus_packet_roundtrip() {
        let payload = [0xAA, 0xBB, 0xCC, 0x11, 0x22];
        let mut buf = [0u8; AUDIO_PACKET_MAX];
        let len = encode_opus_into(&mut buf, 77, &payload);
        assert_eq!(len, 10);
        let (seq, got) = decode_audio(&buf[..len]).expect("debe decodificar");
        assert_eq!(seq, 77);
        assert_eq!(got, &payload);
    }

    #[test]
    fn audio_rejects_bad_length_or_kind() {
        assert!(decode_audio(&[AUDIO, 0, 0, 0, 0]).is_none());
        assert!(decode_audio(&[PING, 1, 2, 3, 4, 5, 6]).is_none());
    }

    #[test]
    fn audio_end_roundtrip() {
        let pkt = encode_audio_end(u32::MAX - 2);
        assert_eq!(decode_audio_end(&pkt), Some(u32::MAX - 2));
        assert!(decode_audio_end(&[AUDIO_END, 1, 2]).is_none());
    }

    #[test]
    fn ping_and_pong_with_rx_counter_roundtrip() {
        let ts = 123_456_789_012u64;
        let ping = encode_ping(ts);
        assert_eq!(decode_ping(&ping), Some(ts));
        let pong = encode_pong(ts, 4242);
        assert_eq!(decode_pong(&pong), Some((ts, 4242)));
        assert!(decode_pong(&ping).is_none());
    }

    #[test]
    fn chat_roundtrip_and_invalid() {
        let b = chat_bytes("hola 🌍");
        assert_eq!(decode_chat(&b).as_deref(), Some("hola 🌍"));
        assert!(decode_chat(&b[..b.len() - 1]).is_none());
        let mut wrong_type = b.clone();
        wrong_type[0] = AUDIO;
        assert!(decode_chat(&wrong_type).is_none());
    }

    #[test]
    fn hello_parsing_includes_bye_and_name() {
        let id1 = SecretKey::generate().public();
        let id2 = SecretKey::generate().public();
        let raw = format!("I1 {id1}, {id2}");
        assert_eq!(parse_hello(raw.as_bytes()), Hello::Invite(vec![id1, id2]));
        assert_eq!(parse_hello(b"J1"), Hello::Join);
        assert_eq!(parse_hello(b"R1\n"), Hello::Reject);
        assert_eq!(parse_hello(b"B1"), Hello::Busy);
        assert_eq!(parse_hello(b"V1"), Hello::Version);
        assert_eq!(parse_hello(b"Q1"), Hello::Bye);
        assert_eq!(
            parse_hello("N1 Alejandro".as_bytes()),
            Hello::Name("Alejandro".into())
        );
        assert_eq!(parse_hello(b"N1   "), Hello::Unknown);
        assert_eq!(parse_hello(b"W3"), Hello::RoomLocked);
        assert_eq!(parse_hello(b"K1"), Hello::Kick);
        assert_eq!(
            parse_hello(format!("H1 {id1}").as_bytes()),
            Hello::HostTransfer(id1)
        );
        assert_eq!(
            parse_hello(format!("W2 {id1} {id1},{id2}").as_bytes()),
            Hello::RoomAccept {
                host: id1,
                members: vec![id1, id2]
            }
        );
        let sec = [0xABu8; 16];
        let hex = secret_to_hex(&sec);
        assert_eq!(
            parse_hello(format!("W1 {hex} Pepe").as_bytes()),
            Hello::RoomJoin {
                secret_hex: hex,
                name: "Pepe".into()
            }
        );
        assert_eq!(parse_hello(b"F1 Maria"), Hello::FriendReq("Maria".into()));
        assert_eq!(parse_hello(b"F2 Lucas"), Hello::FriendAck("Lucas".into()));
        assert_eq!(parse_hello(b"P1"), Hello::Probe);
        assert_eq!(parse_hello(b"P2"), Hello::ProbeAck);
        assert_eq!(parse_hello(b"XX"), Hello::Unknown);
    }

    #[test]
    fn room_ticket_roundtrip_and_ct_eq() {
        let id = SecretKey::generate().public();
        let secret = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        let ticket = format_room_ticket(&id, &secret);
        assert!(ticket.starts_with("walkie://"));
        assert!(!ticket.contains('I') && !ticket.contains('O') && !ticket.contains('L'));
        let (got_id, got_sec) = parse_room_ticket(&ticket).expect("ticket válido");
        assert_eq!(got_id, id);
        assert!(ct_eq_16(&got_sec, &secret));
        assert!(!ct_eq_16(&got_sec, &[0u8; 16]));
        // Case-insensitive + whitespace tolerant
        assert_eq!(
            parse_room_ticket(&format!("  {}  ", ticket.to_lowercase())),
            Some((id, secret))
        );
        assert!(parse_room_ticket("walkie://INVALIDO").is_none());
    }

    #[test]
    fn seq_lt_handles_wraparound() {
        assert!(seq_lt(0, 1));
        assert!(!seq_lt(5, 5));
        assert!(!seq_lt(10, 5));
        assert!(seq_lt(u32::MAX, 0));
        assert!(seq_lt(u32::MAX - 5, 3));
        assert!(!seq_lt(3, u32::MAX - 5));
    }

    #[test]
    fn sas_code_is_symmetric_and_unique() {
        let a = SecretKey::generate().public();
        let b = SecretKey::generate().public();
        let c = SecretKey::generate().public();
        let s_ab = sas_code(&a, &b);
        let s_ba = sas_code(&b, &a);
        let s_ac = sas_code(&a, &c);
        assert_eq!(s_ab, s_ba);
        assert_eq!(s_ab.len(), 4 + 2 + 4); // "XXXX·XXXX" (· son 2 bytes UTF-8)
        assert_ne!(s_ab, s_ac);
    }

    /// PRNG determinista (xorshift32) para el fuzzing-lite: reproducible y sin
    /// dependencias nuevas. Solo entra basura; solo se comprueba que NINGÚN
    /// parser entre en pánico ni cuelgue (longitudes y valores son libres).
    fn prng(seed: &mut u32) -> u32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        *seed
    }

    #[test]
    fn fuzz_lite_parsers_nunca_entran_en_panico() {
        let mut seed = 0x1234_5678u32;
        // 1) tickets de sala y secretos hex malformados
        for _ in 0..20_000 {
            let n = (prng(&mut seed) % 80) as usize;
            let junk: String = (0..n)
                .map(|_| (prng(&mut seed) % 0x7Fu32) as u8 as char)
                .collect();
            let _ = parse_room_ticket(&format!("walkie://{junk}"));
            let _ = parse_room_ticket(&junk);
            let _ = hex_to_secret(&junk);
            let _ = parse_hello(junk.as_bytes());
            let _ = decode_chat(junk.as_bytes());
            let _ = decode_audio(junk.as_bytes());
            let _ = decode_audio_end(junk.as_bytes());
            let _ = decode_ping(junk.as_bytes());
            let _ = decode_pong(junk.as_bytes());
        }
        // 2) bytes absolutamente arbitrarios (incluye controles y UTF-8 roto)
        for _ in 0..20_000 {
            let n = (prng(&mut seed) % 64) as usize;
            let junk: Vec<u8> = (0..n).map(|_| (prng(&mut seed) & 0xFF) as u8).collect();
            let _ = parse_hello(&junk);
            let _ = decode_chat(&junk);
            let _ = decode_audio(&junk);
            let _ = decode_audio_end(&junk);
            let _ = decode_ping(&junk);
            let _ = decode_pong(&junk);
            // sanitize recibe texto UTF-8 roto vía lossy
            let _ = crate::xfer::sanitize_filename(&String::from_utf8_lossy(&junk));
        }
        // 3) longitudes extremas de cabecera de chat (u16 mentiroso)
        let big = vec![CHAT, 0xFF, 0xFF, b'x'];
        assert!(decode_chat(&big).is_none());
    }
}
