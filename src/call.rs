//! Lógica de llamadas: invitar, aceptar, malla completa, reconexión,
//! avisos claros y chat. La lógica no depende de la interfaz.

use crate::audio::Ctl;
use crate::friends::{downloads_dir, Friend, NamedPreset, ProbeInfo, Store};
use crate::jitter::Jitter;
use crate::log;
use crate::msg::{self, Action, UiEvent};
use crate::net::{self, Hello, Net, NetEvent, ReplyKind};
use crate::protocol;
use crate::sounds::Snd;
use crate::state::{set_f32, Leveler, Peer, Peers, Recon};
use iroh::{endpoint::Connection, EndpointId};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender as StdSender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;

pub const MAX_PEOPLE: usize = 10;
const MAX_ROOM_REQS: usize = 5;

const DIAL_TIMEOUT: Duration = Duration::from_secs(45); // alineado con el timbre
const RING_TIMEOUT: Duration = Duration::from_secs(45); // sin aceptar
const ROOM_REQ_TIMEOUT: Duration = Duration::from_secs(60); // peticiones de sala
const HOST_GRACE: Duration = Duration::from_secs(30); // gracia si el anfitrión se cae
const RECON_WINDOW: Duration = Duration::from_secs(30);
const RECON_RETRY: Duration = Duration::from_secs(2);
const WAITING_TIMEOUT: Duration = Duration::from_secs(30); // aviso de 2ª llamada en curso
const PROBE_TIMEOUT: Duration = Duration::from_secs(5); // sonda «¿quién está?»

/// Entrada pendiente de respuesta: conexión guardada (con su tag), plazo y propósito
/// (0 invitar · 1 unirse/malla · 2 entrar a sala).
type Pending = (Option<(Connection, u64)>, Instant, u8);

pub struct Ctx {
    pub net: Net,
    pub net_rx: UnboundedReceiver<NetEvent>,
    pub action_rx: UnboundedReceiver<Action>,
    pub ui: StdSender<UiEvent>,
    pub peers: Peers,
    pub recon: Recon,
    pub probes: crate::friends::Probes, // sonda «¿quién está?» (en memoria)
    pub store: Arc<Mutex<Store>>,
    pub ctl: Arc<Ctl>,
    pub snd: Arc<Snd>,
    pub hot: StdSender<crate::hotkeys::HotCmd>,
    pub shutdown_done: Option<std::sync::mpsc::Sender<()>>,
}

#[derive(PartialEq, Clone, Copy)]
enum Phase {
    Idle,    // nada
    Ringing, // me están llamando
    Calling, // he llamado, espero respuesta
    Active,  // en llamada
}

struct State {
    phase: Phase,
    ringing: Option<(EndpointId, Connection, Vec<EndpointId>, u64, Instant)>,
    /// aviso de 2ª llamada mientras estás en otra (Beta 6 QoL)
    waiting_in: Option<(EndpointId, Connection, Vec<EndpointId>, u64, Instant)>,
    /// sondas «¿quién está?» en vuelo (Beta 6 QoL)
    probe_pending: HashMap<EndpointId, Instant>,
    /// pendiente de respuesta: conexión guardada + plazo + propósito
    pending: HashMap<EndpointId, Pending>,
    early: HashMap<EndpointId, (Connection, u64)>, // "J1" que llega antes de aceptar
    allowed: HashSet<EndpointId>,
    // Beta 2: salas con código y solicitudes de amigo
    room_host: Option<EndpointId>,
    room_secret: Option<[u8; 16]>,
    room_locked: bool,
    room_reqs: HashMap<EndpointId, (Connection, u64, String, Instant)>,
    room_awaiting: Option<(EndpointId, Connection, u64, Instant)>,
    host_grace_until: Option<Instant>,
    friend_reqs_in: HashMap<EndpointId, String>,
    cancels: crate::xfer::CancelMap,
    pending_files: crate::xfer::PendingMap,
    dirty: bool,
    // Beta 0.11 · Fases 3–5: transmisiones activas PROPIAS. Al colgar o
    // salir se sueltan aquí (Drop → stop → los hilos liberan captura y
    // encoders YA: nada sigue emitiendo por detrás, §1.8).
    share_screen: Option<crate::video::ShareCtl>,
    share_camera: Option<crate::video::ShareCtl>,
    share_desk: Option<crate::loopback::DeskCtl>,
}

fn fresh_secret() -> [u8; 16] {
    let bytes = iroh::SecretKey::generate().to_bytes();
    let mut out = [0u8; 16];
    out.copy_from_slice(&bytes[..16]);
    out
}

fn copy_to_clipboard(ctx: &Ctx, text: &str, ok_note: &str) {
    match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
        Ok(()) => notify(ctx, ok_note),
        Err(e) => notify(ctx, &format!("No pude copiar: {e}")),
    }
}

fn emit_room_info(ctx: &Ctx, st: &State) {
    let active = st.room_host.is_some();
    let is_host = st.room_host == Some(ctx.net.me);
    let code = if is_host {
        st.room_secret
            .as_ref()
            .map(|sec| protocol::format_room_ticket(&ctx.net.me, sec))
            .unwrap_or_default()
    } else {
        String::new()
    };
    ui(
        ctx,
        UiEvent::RoomInfo {
            active,
            is_host,
            locked: st.room_locked,
            code,
        },
    );
}

fn emit_room_reqs(ctx: &Ctx, st: &State) {
    let mut items: Vec<(Instant, String, String)> = st
        .room_reqs
        .iter()
        .map(|(id, (_, _, name, deadline))| (*deadline, id.to_string(), name.clone()))
        .collect();
    items.sort_by_key(|(d, _, _)| *d);
    ui(
        ctx,
        UiEvent::RoomReqs(items.into_iter().map(|(_, id, name)| (id, name)).collect()),
    );
}

fn emit_friend_reqs(ctx: &Ctx, st: &State) {
    let mut items: Vec<(String, String)> = st
        .friend_reqs_in
        .iter()
        .map(|(id, name)| (id.to_string(), name.clone()))
        .collect();
    items.sort_by(|a, b| a.1.cmp(&b.1));
    ui(ctx, UiEvent::FriendReqs(items));
}

fn add_unique_friend(store: &mut Store, id: &EndpointId, desired_name: &str) -> bool {
    let id_str = id.to_string();
    if store.friends.iter().any(|f| f.id == id_str) {
        return false;
    }
    let base = {
        let trimmed: String = desired_name.trim().chars().take(32).collect();
        if trimmed.is_empty() {
            id_str.chars().take(8).collect()
        } else {
            trimmed
        }
    };
    let mut name = base.clone();
    let mut n = 2u32;
    while store.friends.iter().any(|f| f.name == name) {
        name = format!("{base} ({n})");
        n += 1;
    }
    store.friends.push(Friend {
        id: id_str,
        name,
        volume: 1.0,
        muted: false,
        fav: false,
        last_seen: 0,
        selected: false,
    });
    store.sort_friends();
    let _ = store.save();
    true
}

fn set_peer_name_if_not_friend(ctx: &Ctx, id: &EndpointId, remote_name: &str) {
    let clean: String = remote_name.trim().chars().take(32).collect();
    if clean.is_empty() {
        return;
    }
    let is_friend = ctx.store.lock().unwrap().friend(id).is_some();
    if !is_friend {
        if let Some(p) = ctx.peers.lock().unwrap().get_mut(id) {
            p.name = clean;
        }
    }
}

fn reset_room_state(ctx: &Ctx, st: &mut State, emit_ui: bool) {
    for (_, (conn, _, _, _)) in st.room_reqs.drain() {
        reply_and_close(conn, b"W3");
    }
    if let Some((_, conn, _, _)) = st.room_awaiting.take() {
        close_conn(&conn);
    }
    st.room_host = None;
    st.room_secret = None;
    st.room_locked = false;
    st.host_grace_until = None;
    st.friend_reqs_in.clear();
    if emit_ui {
        ui(
            ctx,
            UiEvent::RoomInfo {
                active: false,
                is_host: false,
                locked: false,
                code: String::new(),
            },
        );
        ui(ctx, UiEvent::RoomReqs(Vec::new()));
        ui(ctx, UiEvent::FriendReqs(Vec::new()));
        ui(ctx, UiEvent::RoomAwaiting(false, String::new()));
    }
}

fn ui(ctx: &Ctx, e: UiEvent) {
    let _ = ctx.ui.send(e);
}

fn notify(ctx: &Ctx, text: &str) {
    crate::diag::event(&format!("nota: {text}")); // TEMP-TEST
    ui(ctx, UiEvent::Note(text.into(), false));
}

/// Beta 0.11 · Fases 3–5: refleja en la interfaz qué se está transmitiendo
/// (pantalla/cámara/escritorio) y con qué fuente.
fn push_share_state(ctx: &Ctx, st: &State) {
    let src = crate::video::STATS
        .src_screen
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    ui(
        ctx,
        UiEvent::ShareState {
            screen: st.share_screen.is_some(),
            camera: st.share_camera.is_some(),
            desk: st.share_desk.is_some(),
            src,
        },
    );
}

/// Resolución 0..4 → límite (ancho, alto) de captura (§1.3).
fn res_max(res: u8) -> (u32, u32) {
    match res.min(4) {
        0 => (854, 480),
        1 => (1280, 720),
        2 => (1920, 1080),
        3 => (2560, 1440),
        _ => (3840, 2160),
    }
}

/// Calidad 0..2 → calidad JPEG (60/72/85).
fn quality_of(q: u8) -> u8 {
    match q.min(2) {
        0 => 60,
        1 => 72,
        _ => 85,
    }
}

/// Cierre limpio de la aplicación: manda `Q1` (despedida) a todos los pares
/// activos, pendientes y timbre entrante, y espera hasta 350 ms a que salga por QUIC.
async fn shutdown_cleanly(ctx: &Ctx, st: &mut State) {
    // Beta 0.11 · Fases 3–5: al cerrar la app con una transmisión activa se
    // para TODO primero (pantalla, cámara, escritorio) — nada sigue emitiendo
    // por detrás del cierre (prueba exigida por la especificación).
    if st.share_screen.take().is_some() {
        crate::capture::set_exclude_self(false);
    }
    st.share_camera.take();
    st.share_desk.take();
    let mut conns: Vec<Connection> = ctx
        .peers
        .lock()
        .unwrap()
        .drain()
        .map(|(_, p)| p.conn)
        .collect();
    for (_, (c, _, _)) in st.pending.drain() {
        if let Some((conn, _)) = c {
            conns.push(conn);
        }
    }
    for (_, (c, _)) in st.early.drain() {
        conns.push(c);
    }
    if let Some((_, c, ..)) = st.ringing.take() {
        conns.push(c);
    }
    if let Some((_, c, ..)) = st.waiting_in.take() {
        conns.push(c);
    }
    st.probe_pending.clear();
    for (_, tx) in st.pending_files.lock().unwrap().drain() {
        let _ = tx.send(crate::xfer::IncomingDecision::Reject);
    }
    for (_, (c, _, _, _)) in st.room_reqs.drain() {
        conns.push(c);
    }
    if let Some((_, c, _, _)) = st.room_awaiting.take() {
        conns.push(c);
    }
    st.room_host = None;
    st.room_secret = None;
    st.room_locked = false;
    st.host_grace_until = None;
    st.friend_reqs_in.clear();
    st.allowed.clear();
    ctx.recon.lock().unwrap().clear();
    st.phase = Phase::Idle;
    ctx.ctl.in_call.store(false, Ordering::Relaxed);
    ctx.ctl.ringing.store(false, Ordering::Relaxed);
    ctx.ctl.hold.store(false, Ordering::Relaxed);
    ctx.ctl.ptt.store(false, Ordering::Relaxed);
    ctx.ctl.wake_ctl();

    if !conns.is_empty() {
        crate::diag::event(&format!(
            "shutdown: enviando Q1 a {} conexion(es)",
            conns.len()
        ));
        let mut tasks = Vec::with_capacity(conns.len());
        for conn in conns {
            tasks.push(tokio::spawn(async move {
                if let Ok(mut s) = conn.open_uni().await {
                    let _ = s.write_all(b"Q1").await;
                    let _ = s.finish();
                    let _ = tokio::time::timeout(Duration::from_millis(250), s.stopped()).await;
                }
                conn.close(0u32.into(), b"fin");
            }));
        }
        let _ = tokio::time::timeout(Duration::from_millis(350), async {
            for t in tasks {
                let _ = t.await;
            }
        })
        .await;
    }
}

fn quick_diag(ctx: &Ctx) {
    let in_rate = ctx.ctl.in_rate.load(Ordering::Relaxed);
    let out_rate = ctx.ctl.out_rate.load(Ordering::Relaxed);
    let (n_peers, summary) = {
        let g = ctx.peers.lock().unwrap();
        let s = g
            .values()
            .map(|p| {
                format!(
                    "{}: {}, {:.0} ms, buf {} ms, cortes {}",
                    p.name,
                    net::peer_route(&p.conn),
                    p.ping,
                    p.jitter.target * 10,
                    p.jitter.cuts
                )
            })
            .collect::<Vec<_>>()
            .join(" | ");
        (g.len(), s)
    };
    let (ws_mb, priv_mb) = log::process_mem_mb();
    let msg = if n_peers == 0 {
        format!(
            "Audio {in_rate}/{out_rate} Hz · RAM {ws_mb:.1}/{priv_mb:.1} MB · sin llamada activa"
        )
    } else {
        format!("Audio {in_rate}/{out_rate} Hz · RAM {ws_mb:.1}/{priv_mb:.1} MB · {summary}")
    };
    notify(ctx, &msg);
}
fn save_mic_preset(ctx: &Ctx, mutate: impl FnOnce(&mut Store)) {
    let mut s = ctx.store.lock().unwrap();
    mutate(&mut s);
    let key = s
        .settings
        .input
        .clone()
        .unwrap_or_else(|| "predeterminado".into());
    let preset = crate::friends::MicPreset {
        threshold: s.settings.threshold,
        mic_gain: s.settings.mic_gain,
        ns_level: s.settings.ns_level,
        ns_mix: s.settings.ns_mix,
        aec: s.settings.aec,
    };
    s.settings.per_mic.insert(key, preset);
}

fn my_name(ctx: &Ctx) -> String {
    ctx.store
        .lock()
        .unwrap()
        .settings
        .my_name
        .trim()
        .to_string()
}

fn name_for(ctx: &Ctx, id: &EndpointId) -> String {
    ctx.store.lock().unwrap().name_for(id)
}

/// Lista con todos los de la malla (yo incluido) para las invitaciones.
fn member_list(ctx: &Ctx, st: &State) -> String {
    let mut ids: Vec<String> = vec![ctx.net.me.to_string()];
    ids.extend(st.allowed.iter().map(|i| i.to_string()));
    ids.join(",")
}

fn close_conn(conn: &Connection) {
    conn.close(0u32.into(), b"fin");
}

/// Abre o mantiene la ventana de reconexión de `id` SIN alargarla si ya
/// estaba abierta. Devuelve `true` solo cuando la ventana es NUEVA.
///
/// Antes, cada reintento fallido (o su timeout) hacía `insert(id, (now,
/// now+30))` y por tanto REINICIABA el plazo: con un par que no vuelve, la
/// llamada se reconectaba para siempre, el aviso «reintentando 30 s…» se
/// repetía sin parar y la llamada no terminaba nunca (bug-hunt beta7, C-2).
fn recon_open_map(
    map: &mut std::collections::HashMap<EndpointId, (Instant, Instant)>,
    id: EndpointId,
    now: Instant,
) -> bool {
    let end = map
        .get(&id)
        .map(|(_, e)| *e)
        .filter(|e| *e > now)
        .unwrap_or(now + RECON_WINDOW);
    let is_new = !map.contains_key(&id);
    map.insert(id, (now, end));
    is_new
}

/// Envía una respuesta breve de control (`R1`, `B1`) y espera un instante a que
/// salga por la conexión antes de cerrarla.
fn reply_and_close(conn: Connection, msg: &'static [u8]) {
    tokio::spawn(async move {
        if let Ok(mut s) = conn.open_uni().await {
            let _ = s.write_all(msg).await;
            let _ = s.finish();
            let _ = tokio::time::timeout(Duration::from_millis(250), s.stopped()).await;
        }
        conn.close(0u32.into(), b"fin");
    });
}

/// Envía despedida limpia (`Q1`) y espera brevemente a que salga antes de cerrar.
fn bye_and_close(conn: Connection) {
    reply_and_close(conn, b"Q1");
}

fn insert_peer(ctx: &Ctx, id: EndpointId, conn: Connection, tag: u64) {
    // Una sola foto del almacén (nombre/volumen + presencia local): antes eran
    // dos tomas de lock seguidas por cada par que entraba (auditoría beta7).
    let (name, vol, muted) = {
        let mut s = ctx.store.lock().unwrap();
        let data = match s.friend(&id) {
            Some(f) => (f.name.clone(), f.volume, f.muted),
            None => (s.name_for(&id), 1.0, false),
        };
        // Presencia local (Beta 5): acabamos de saber de él con certeza.
        s.touch_friend(&id);
        data
    };
    let notify_name = name.clone();
    let mut peers = ctx.peers.lock().unwrap();
    if let Some(old) = peers.get(&id) {
        if old.tag != tag {
            // ya hay una conexión viva con esta persona; la nueva sobra
            close_conn(&conn);
            return;
        }
        peers.insert(
            id,
            Peer {
                name,
                conn: conn.clone(),
                jitter: Jitter::default(),
                ping: 0.0,
                volume: vol,
                muted,
                level: 0.0,
                joined: Instant::now(),
                leveler: Leveler::new(),
                tag,
                rx_frames: 0,
                remote_rx_frames: 0,
                remote_rx_at: Instant::now(),
                solo: false,
                video: Default::default(),
                desk: Jitter::default(),
                desk_rx: 0,
            },
        );
        return;
    }
    ctx.recon.lock().unwrap().remove(&id);
    peers.insert(
        id,
        Peer {
            name,
            conn: conn.clone(),
            jitter: Jitter::default(),
            ping: 0.0,
            volume: vol,
            muted,
            level: 0.0,
            joined: Instant::now(),
            leveler: Leveler::new(),
            tag,
            rx_frames: 0,
            remote_rx_frames: 0,
            remote_rx_at: Instant::now(),
            solo: false,
            video: Default::default(),
            desk: Jitter::default(),
            desk_rx: 0,
        },
    );
    drop(peers);
    let me_name = my_name(ctx);
    if !me_name.is_empty() {
        net::Net::send_name(&conn, &me_name);
    }
    if ctx.ctl.join_leave_sounds.load(Ordering::Relaxed) {
        ctx.snd.join();
    }
    notify(ctx, &format!("{notify_name} está en la llamada."));
}

/// Todo a Idle: envía despedida (`Q1`), cierra conexiones, vacía estado y avisa a la interfaz.
fn end_call(ctx: &Ctx, st: &mut State, note: &str) {
    // Volver a la última llamada con un clic (Beta 5): apuntar a quién se
    // llamó (presentes + invitados), sin guardar nada más.
    // Una sala en la que no se llegó a entrar no cuenta como «última llamada».
    let never_joined = st.phase != Phase::Active && st.room_host.is_some_and(|h| h != ctx.net.me);
    if !never_joined {
        let mut ids: Vec<String> = ctx
            .peers
            .lock()
            .unwrap()
            .keys()
            .chain(st.allowed.iter())
            .filter(|id| **id != ctx.net.me)
            .map(|id| id.to_string())
            .collect();
        ids.sort();
        ids.dedup();
        if !ids.is_empty() {
            let mut s = ctx.store.lock().unwrap();
            s.push_recent(ids);
            let _ = s.save();
            ui(ctx, UiEvent::Recents);
        }
    }
    for (_, p) in ctx.peers.lock().unwrap().drain() {
        bye_and_close(p.conn);
    }
    for (_, (c, _, _)) in st.pending.drain() {
        if let Some((conn, _)) = c {
            bye_and_close(conn);
        }
    }
    for (_, (c, _)) in st.early.drain() {
        close_conn(&c);
    }
    if let Some((_, c, ..)) = st.ringing.take() {
        close_conn(&c);
        ui(ctx, UiEvent::Incoming(false, String::new(), 0));
    }
    if let Some((_, c, ..)) = st.waiting_in.take() {
        close_conn(&c);
        ui(ctx, UiEvent::WaitingIn(false, String::new()));
    }
    st.probe_pending.clear();
    ui(ctx, UiEvent::Probing(false));
    for (_, tx) in st.pending_files.lock().unwrap().drain() {
        let _ = tx.send(crate::xfer::IncomingDecision::Reject);
    }
    st.allowed.clear();
    // Beta 0.11 · Fases 3–5: colgar detiene TODAS las transmisiones propias
    // (pantalla, cámara y audio de escritorio) — línea roja de privacidad:
    // nada sigue emitiendo una vez fuera de la llamada.
    if st.share_screen.take().is_some() {
        crate::capture::set_exclude_self(false);
    }
    st.share_camera.take();
    st.share_desk.take();
    ui(
        ctx,
        UiEvent::ShareState {
            screen: false,
            camera: false,
            desk: false,
            src: String::new(),
        },
    );
    reset_room_state(ctx, st, true);
    ctx.recon.lock().unwrap().clear();
    st.phase = Phase::Idle;
    ctx.ctl.in_call.store(false, Ordering::Relaxed);
    ctx.ctl.ringing.store(false, Ordering::Relaxed);
    ctx.ctl.deafened.store(false, Ordering::Relaxed);
    // La espera y el PTT (toggle) no deben filtrarse a la SIGUIENTE llamada.
    ctx.ctl.hold.store(false, Ordering::Relaxed);
    ctx.ctl.ptt.store(false, Ordering::Relaxed);
    ctx.ctl.wake_ctl();
    ctx.snd.ring_off();
    ui(ctx, UiEvent::CallEnded);
    ui(ctx, UiEvent::Screen(0));
    ui(ctx, UiEvent::ChatCleared);
    ui(ctx, UiEvent::Status("Listo.".into()));
    if !note.is_empty() {
        notify(ctx, note);
    }
}

/// Llama a los ids indicados, o invítalos a la llamada en curso.
fn call_ids(ctx: &Ctx, st: &mut State, ids: &[EndpointId]) {
    let ids: Vec<EndpointId> = ids.iter().copied().filter(|id| *id != ctx.net.me).collect();
    if ids.is_empty() {
        notify(
            ctx,
            "Elige primero a un amigo (no puedes llamarte a ti mismo).",
        );
        return;
    }
    let in_call = ctx.peers.lock().unwrap().len() + 1;
    if ids.len() + in_call > MAX_PEOPLE {
        notify(ctx, &format!("Máximo {MAX_PEOPLE} personas en llamada."));
        return;
    }
    let mid_call = st.phase == Phase::Calling || st.phase == Phase::Active;
    if !mid_call {
        st.allowed = ids.iter().copied().collect();
        st.phase = Phase::Calling;
        ctx.ctl.deafened.store(false, Ordering::Relaxed);
        ctx.ctl.in_call.store(true, Ordering::Relaxed);
        ctx.ctl.wake_ctl();
        ui(ctx, UiEvent::CallStarted);
        ui(ctx, UiEvent::Screen(1));
        ui(ctx, UiEvent::Status("Llamando…".into()));
    }
    let list = member_list(ctx, st);
    let conns: Vec<Connection> = ctx
        .peers
        .lock()
        .unwrap()
        .values()
        .map(|p| p.conn.clone())
        .collect();
    for id in &ids {
        // Evitar volver a marcar si ya está dentro o esperando respuesta.
        if ctx.peers.lock().unwrap().contains_key(id) || st.pending.contains_key(id) {
            continue;
        }
        if mid_call && !st.allowed.contains(id) {
            st.allowed.insert(*id);
            if !conns.is_empty() {
                net::Net::announce(&conns, *id);
                let who = name_for(ctx, id);
                notify(ctx, &format!("Invitando a {who}…"));
            }
        }
        net::Net::dial(&ctx.net, *id, format!("I1 {list}"), my_name(ctx));
        st.pending
            .insert(*id, (None, Instant::now() + DIAL_TIMEOUT, 0));
    }
}

/// Acepta la llamada que está sonando.
fn accept(ctx: &Ctx, st: &mut State) {
    let Some((inviter, conn, members, tag, _)) = st.ringing.take() else {
        return;
    };
    ctx.snd.ring_off();
    ctx.ctl.ringing.store(false, Ordering::Relaxed);
    ctx.ctl.deafened.store(false, Ordering::Relaxed);
    ctx.ctl.in_call.store(true, Ordering::Relaxed);
    ctx.ctl.wake_ctl();
    // Avisar al que llama por la MISMA conexión de que hemos aceptado.
    // Sin este `J1`, el llamante se quedaba en `Phase::Calling` tirando todo el audio
    // y cortando la llamada por timeout a los 45 s.
    net::Net::uni_write(&conn, b"J1".to_vec());
    st.allowed = members
        .iter()
        .copied()
        .filter(|m| *m != ctx.net.me)
        .collect();
    st.allowed.insert(inviter);
    insert_peer(ctx, inviter, conn, tag);
    // Entre invitados conecta el de id menor con los mayores (malla completa)
    let mut targets: Vec<EndpointId> = st.allowed.iter().copied().collect();
    targets.sort();
    for m in targets {
        if m != inviter && ctx.net.me < m {
            net::Net::dial(&ctx.net, m, "J1".into(), my_name(ctx));
            st.pending
                .insert(m, (None, Instant::now() + DIAL_TIMEOUT, 1));
        }
    }
    for (id, (c, t)) in st.early.drain() {
        if st.allowed.contains(&id) {
            insert_peer(ctx, id, c, t);
        } else {
            close_conn(&c);
        }
    }
    st.phase = Phase::Active;
    ui(ctx, UiEvent::CallStarted);
    ui(ctx, UiEvent::Screen(1));
    ui(ctx, UiEvent::Incoming(false, String::new(), 0));
    ui(ctx, UiEvent::Status("En llamada.".into()));
}

pub async fn run(mut ctx: Ctx) -> anyhow::Result<()> {
    let _ = ctx.ui.send(UiEvent::MyCode(ctx.net.me.to_string()));
    let _ = ctx.ui.send(UiEvent::Status("Listo.".into()));
    ctx.net.listen();
    net::ping_loop(ctx.peers.clone());

    let mut st = State {
        phase: Phase::Idle,
        ringing: None,
        waiting_in: None,
        probe_pending: HashMap::new(),
        pending: HashMap::new(),
        early: HashMap::new(),
        allowed: HashSet::new(),
        room_host: None,
        room_secret: None,
        room_locked: false,
        room_reqs: HashMap::new(),
        room_awaiting: None,
        host_grace_until: None,
        friend_reqs_in: HashMap::new(),
        cancels: Arc::new(Mutex::new(HashMap::new())),
        pending_files: Arc::new(Mutex::new(HashMap::new())),
        dirty: false,
        share_screen: None,
        share_camera: None,
        share_desk: None,
    };
    let mut ticker = tokio::time::interval(Duration::from_millis(500));

    loop {
        tokio::select! {
            a = ctx.action_rx.recv() => {
                let Some(a) = a else { break };
                if matches!(a, Action::Shutdown) {
                    // Volcar los ajustes pendientes antes de salir: sin esto, un cambio
                    // hecho justo antes de cerrar (p. ej. borrar un amigo) podía perderse
                    // si aún no había pasado el tick de 500 ms que guarda `dirty`.
                    if st.dirty {
                        st.dirty = false;
                        if let Err(e) = ctx.store.lock().unwrap().save() {
                            log::error(&format!("no se pudo guardar al cerrar: {e:#}"));
                        }
                    }
                    shutdown_cleanly(&ctx, &mut st).await;
                    if let Some(done) = ctx.shutdown_done.take() {
                        let _ = done.send(());
                    }
                    break;
                }
                handle_action(&ctx, &mut st, a);
            }
            e = ctx.net_rx.recv() => {
                let Some(e) = e else { break };
                handle_event(&ctx, &mut st, e);
            }
            _ = ticker.tick() => {
                handle_tick(&ctx, &mut st);
            }
        }
    }
    Ok(())
}

fn handle_action(ctx: &Ctx, st: &mut State, a: Action) {
    match a {
        Action::AddFriend(code, name) => {
            let name = name.trim().to_string();
            let code = code.trim().to_string();
            if name.is_empty() || code.is_empty() {
                notify(ctx, "Escribe el código y el nombre.");
                return;
            }
            match code.parse::<EndpointId>() {
                Ok(id) => {
                    if id == ctx.net.me {
                        notify(
                            ctx,
                            "Ese es tu propio código. Pásaselo a un amigo para que te añada.",
                        );
                        return;
                    }
                    let mut s = ctx.store.lock().unwrap();
                    if s.friends.iter().any(|f| f.name == name) {
                        drop(s);
                        notify(ctx, "Ya tienes un amigo con ese nombre.");
                        return;
                    }
                    if s.friends.iter().any(|f| f.id == id.to_string()) {
                        drop(s);
                        notify(ctx, "Ese código ya está en tu lista.");
                        return;
                    }
                    s.friends.push(Friend {
                        id: id.to_string(),
                        name: name.clone(),
                        volume: 1.0,
                        muted: false,
                        fav: false,
                        last_seen: 0,
                        selected: false,
                    });
                    s.sort_friends();
                    let _ = s.save();
                    drop(s);
                    ui(ctx, UiEvent::Friends);
                    ui(ctx, UiEvent::ClearAddInputs);
                    notify(ctx, "Añadido.");
                }
                Err(_) => notify(ctx, "El código no es válido."),
            }
        }
        Action::RemoveFriend(name) => {
            ctx.store.lock().unwrap().friends.retain(|f| f.name != name);
            st.dirty = true;
            ui(ctx, UiEvent::Friends);
        }
        Action::RenameFriend(old, new) => {
            let new = new.trim().to_string();
            if new.is_empty() {
                return;
            }
            let mut s = ctx.store.lock().unwrap();
            if let Some(f) = s.friends.iter_mut().find(|f| f.name == old) {
                f.name = new;
                s.sort_friends();
                let _ = s.save();
            }
            drop(s);
            ui(ctx, UiEvent::Friends);
        }
        Action::SelectFriend(i) => {
            let mut s = ctx.store.lock().unwrap();
            if let Some(f) = s.friends.get_mut(i) {
                f.selected = !f.selected;
            }
            drop(s);
            ui(ctx, UiEvent::Friends);
        }
        Action::CreateGroup(name) => {
            let name = name.trim().to_string();
            if name.is_empty() {
                notify(ctx, "Ponle un nombre al grupo.");
                return;
            }
            let mut s = ctx.store.lock().unwrap();
            let members: Vec<String> = s
                .friends
                .iter()
                .filter(|f| f.selected)
                .map(|f| f.id.clone())
                .collect();
            if members.is_empty() {
                drop(s);
                notify(ctx, "Marca a los amigos del grupo.");
                return;
            }
            s.groups.retain(|g| g.name != name);
            s.groups.push(crate::friends::Group {
                name: name.clone(),
                members,
            });
            let _ = s.save();
            drop(s);
            ui(ctx, UiEvent::Groups);
            notify(ctx, "Grupo guardado.");
        }
        Action::DeleteGroup(name) => {
            ctx.store.lock().unwrap().groups.retain(|g| g.name != name);
            st.dirty = true;
            ui(ctx, UiEvent::Groups);
        }
        Action::CallSelection => {
            if st.phase == Phase::Ringing {
                notify(ctx, "Contesta o rechaza la llamada que te llega.");
                return;
            }
            let ids: Vec<EndpointId> = {
                let s = ctx.store.lock().unwrap();
                s.friends
                    .iter()
                    .filter(|f| f.selected)
                    .filter_map(|f| f.id.parse().ok())
                    .collect()
            };
            call_ids(ctx, st, &ids);
        }
        Action::CallFriend(name) => {
            if st.phase == Phase::Ringing {
                notify(ctx, "Contesta o rechaza la llamada que te llega.");
                return;
            }
            let id_opt: Option<EndpointId> = {
                let s = ctx.store.lock().unwrap();
                s.friends
                    .iter()
                    .find(|f| f.name == name)
                    .and_then(|f| f.id.parse().ok())
            };
            if let Some(id) = id_opt {
                call_ids(ctx, st, &[id]);
            }
        }
        Action::CallGroup(name) => {
            if st.phase == Phase::Ringing {
                notify(ctx, "Contesta o rechaza la llamada que te llega.");
                return;
            }
            let ids: Vec<EndpointId> = {
                let s = ctx.store.lock().unwrap();
                s.groups
                    .iter()
                    .find(|g| g.name == name)
                    .map(|g| g.members.iter().filter_map(|m| m.parse().ok()).collect())
                    .unwrap_or_default()
            };
            call_ids(ctx, st, &ids);
        }
        Action::Accept => {
            if st.phase == Phase::Ringing {
                accept(ctx, st);
            }
        }
        Action::Reject => {
            if let Some((id, conn, _, _, _)) = st.ringing.take() {
                reply_and_close(conn, b"R1");
                for (_, (ec, _)) in st.early.drain() {
                    close_conn(&ec);
                }
                ctx.snd.ring_off();
                ctx.ctl.ringing.store(false, Ordering::Relaxed);
                ctx.ctl.wake_ctl();
                st.phase = Phase::Idle;
                let who = name_for(ctx, &id);
                ui(ctx, UiEvent::Incoming(false, String::new(), 0));
                notify(ctx, &format!("Has rechazado a {who}."));
            }
        }
        Action::Hangup => {
            if st.phase == Phase::Ringing {
                handle_action(ctx, st, Action::Reject);
                return;
            }
            end_call(ctx, st, "Has colgado.");
        }
        Action::SendChat(text) => {
            if st.phase != Phase::Active {
                notify(ctx, "El chat solo funciona en llamada.");
                return;
            }
            let mut text = text.trim().to_string();
            if text.is_empty() {
                return;
            }
            if text.chars().count() > 2000 {
                text = text.chars().take(2000).collect();
                notify(ctx, "Texto recortado a 2000 caracteres.");
            }
            let conns: Vec<Connection> = ctx
                .peers
                .lock()
                .unwrap()
                .values()
                .map(|p| p.conn.clone())
                .collect();
            net::Net::send_chat(&conns, &text);
            ui(
                ctx,
                UiEvent::Chat {
                    from: "yo".into(),
                    text,
                    mine: true,
                },
            );
        }
        Action::CopyText(t) => copy_to_clipboard(ctx, &t, "Copiado."),
        Action::SetFriendVolume(id, v) => {
            let v = v.clamp(0.0, 2.0);
            {
                let mut s = ctx.store.lock().unwrap();
                if let Some(f) = s.friends.iter_mut().find(|f| f.id == id.to_string()) {
                    f.volume = v;
                }
                st.dirty = true;
            }
            if let Some(p) = ctx.peers.lock().unwrap().get_mut(&id) {
                p.volume = v;
            }
        }
        Action::ToggleFriendMute(id) => {
            {
                let mut s = ctx.store.lock().unwrap();
                if let Some(f) = s.friends.iter_mut().find(|f| f.id == id.to_string()) {
                    f.muted = !f.muted;
                }
                st.dirty = true;
            }
            if let Some(p) = ctx.peers.lock().unwrap().get_mut(&id) {
                p.muted = !p.muted;
            }
        }
        Action::ToggleMicMute => {
            let was = ctx.ctl.mic_muted.fetch_xor(true, Ordering::Relaxed);
            let now_muted = !was;
            ctx.snd.mute_cue(now_muted);
            let mut s = ctx.store.lock().unwrap();
            s.settings.last_mic_muted = now_muted;
            if s.settings.remember_mute {
                st.dirty = true;
            }
        }
        Action::ToggleDeafen => {
            let was = ctx.ctl.deafened.fetch_xor(true, Ordering::Relaxed);
            ctx.snd.deafen_cue(!was);
        }
        Action::SetMicMode(m) => {
            ctx.ctl.mode.store(m.min(2), Ordering::Relaxed);
            ctx.store.lock().unwrap().settings.mic_mode = m.min(2);
            st.dirty = true;
        }
        Action::SetThreshold(v) => {
            let v = v.clamp(0.0, 1.0);
            {
                let mut s = ctx.store.lock().unwrap();
                s.settings.threshold = v;
                let key = s
                    .settings
                    .input
                    .clone()
                    .unwrap_or_else(|| "predeterminado".into());
                let preset = crate::friends::MicPreset {
                    threshold: s.settings.threshold,
                    mic_gain: s.settings.mic_gain,
                    ns_level: s.settings.ns_level,
                    ns_mix: s.settings.ns_mix,
                    aec: s.settings.aec,
                };
                s.settings.per_mic.insert(key, preset);
            }
            set_f32(&ctx.ctl.threshold, v * v * 0.25);
            st.dirty = true;
        }
        Action::SetMyName(name) => {
            let clean: String = name.trim().chars().take(32).collect();
            ctx.store.lock().unwrap().settings.my_name = clean.clone();
            st.dirty = true;
            if !clean.is_empty() {
                let conns: Vec<Connection> = ctx
                    .peers
                    .lock()
                    .unwrap()
                    .values()
                    .map(|p| p.conn.clone())
                    .collect();
                for c in conns {
                    net::Net::send_name(&c, &clean);
                }
            }
        }
        Action::SetAec(on) => {
            crate::diag::event(&format!("aec_toggle={on}")); // TEMP-TEST
            ctx.ctl.aec.store(on, Ordering::Relaxed);
            save_mic_preset(ctx, |s| s.settings.aec = on);
            st.dirty = true;
        }
        Action::SetNsLevel(lvl) => {
            let lvl = lvl.min(3);
            ctx.ctl.ns_level.store(lvl, Ordering::Relaxed);
            save_mic_preset(ctx, |s| s.settings.ns_level = lvl);
            st.dirty = true;
        }
        Action::SetNsMix(v) => {
            let v = v.clamp(0.0, 1.0);
            set_f32(&ctx.ctl.ns_mix, v);
            save_mic_preset(ctx, |s| s.settings.ns_mix = v);
            st.dirty = true;
        }
        Action::SetMicGain(v) => {
            let v = v.clamp(0.0, 2.0);
            set_f32(&ctx.ctl.mic_gain, v);
            save_mic_preset(ctx, |s| s.settings.mic_gain = v);
            st.dirty = true;
        }
        Action::SetMasterVol(v) => {
            let v = v.clamp(0.0, 2.0);
            set_f32(&ctx.ctl.master_vol, v);
            ctx.store.lock().unwrap().settings.master_vol = v;
            st.dirty = true;
        }
        Action::SetDnd(on) => {
            ctx.ctl.dnd.store(on, Ordering::Relaxed);
            ctx.store.lock().unwrap().settings.dnd = on;
            st.dirty = true;
            if on {
                notify(ctx, "No molestar activado.");
            } else {
                notify(ctx, "No molestar desactivado.");
            }
        }
        Action::SetPttTail(ms) => {
            let ms = ms.min(400);
            ctx.ctl.ptt_tail_ms.store(ms, Ordering::Relaxed);
            ctx.store.lock().unwrap().settings.ptt_tail_ms = ms;
            st.dirty = true;
        }
        Action::CaptureHotkey(which) => {
            let _ = ctx.hot.send(crate::hotkeys::HotCmd::Capture(which));
        }
        Action::ClearHotkey(which) => {
            let _ = ctx.hot.send(crate::hotkeys::HotCmd::Clear(which));
        }
        Action::SetDevices(input, output) => {
            let applied_preset = {
                let mut s = ctx.store.lock().unwrap();
                let changed_mic = s.settings.input != input;
                s.settings.input = input.clone();
                s.settings.output = output;
                let preset = if changed_mic {
                    let key = input.unwrap_or_else(|| "predeterminado".into());
                    s.settings.per_mic.get(&key).cloned()
                } else {
                    None
                };
                if let Some(ref p) = preset {
                    s.settings.threshold = p.threshold;
                    s.settings.mic_gain = p.mic_gain;
                    s.settings.ns_level = p.ns_level;
                    s.settings.ns_mix = p.ns_mix;
                    s.settings.aec = p.aec;
                }
                let _ = s.save();
                preset
            };
            if let Some(p) = applied_preset {
                set_f32(&ctx.ctl.threshold, p.threshold * p.threshold * 0.25);
                set_f32(&ctx.ctl.mic_gain, p.mic_gain.clamp(0.0, 2.0));
                ctx.ctl.ns_level.store(p.ns_level.min(3), Ordering::Relaxed);
                set_f32(&ctx.ctl.ns_mix, p.ns_mix.clamp(0.0, 1.0));
                ctx.ctl.aec.store(p.aec, Ordering::Relaxed);
                ui(ctx, UiEvent::SettingsReset);
                notify(ctx, "Ajustes guardados de este micrófono aplicados.");
            }
        }
        Action::ToggleMicTest => {
            let now_on = !ctx.ctl.test.fetch_xor(true, Ordering::Relaxed);
            crate::diag::event(&format!("prueba_micro={now_on}")); // TEMP-TEST
            ctx.ctl.wake_ctl();
        }
        Action::SetSounds(v) => {
            let v = v.clamp(0.0, 1.0);
            ctx.store.lock().unwrap().settings.sounds = v;
            set_f32(&ctx.ctl.sounds, v);
            st.dirty = true;
        }
        Action::SetTestLoss(pct) => {
            ctx.ctl.test_loss_pct.store(pct.min(30), Ordering::Relaxed);
        }
        Action::QuickDiag => quick_diag(ctx),
        Action::SaveReport => save_report(ctx),
        // ---- Beta 0.11 · Modo Debug (laboratorio técnico) ----
        Action::SetDebugMode(on) => {
            crate::diag::set_enabled(on);
            notify(
                ctx,
                if on {
                    "Modo Debug activo: panel en Ajustes → Avanzado → Diagnóstico."
                } else {
                    "Modo Debug apagado: 0 hilos, 0 buffers y 0 consultas extra."
                },
            );
        }
        Action::SetDebugSummary(on) => {
            ctx.store.lock().unwrap().settings.dbg_auto_summary = on;
            st.dirty = true;
        }
        Action::ExportDebugReport => match crate::diag::export_report() {
            Ok(path) => notify(
                ctx,
                &format!("Informe debug guardado en Descargas: {}", path.display()),
            ),
            Err(e) => {
                log::error(&format!("no pude guardar el informe debug: {e}"));
                notify(ctx, &format!("No pude guardar el informe debug: {e}"));
            }
        },
        Action::ResetDiagStats => {
            crate::diag::reset_stats();
            notify(ctx, "Estadísticas de la sesión reiniciadas.");
        }
        // ---- Beta 0.11 · Fase 2: Sidetone (monitorización local de micro) ----
        Action::SetSide(on) => {
            ctx.ctl.side.store(on, Ordering::Relaxed);
            ctx.store.lock().unwrap().settings.side = on;
            st.dirty = true;
            crate::diag::event(&format!("sidetone={on}"));
            if on {
                notify(
                    ctx,
                    "Monitorización de micro activa (local, sin red). Con ALTAVOCES puede realimentar: baja el volumen o usa auriculares.",
                );
            }
        }
        Action::SetSideVol(v) => {
            let v = v.clamp(0.0, 2.0);
            set_f32(&ctx.ctl.side_vol, v);
            ctx.store.lock().unwrap().settings.side_vol = v;
            st.dirty = true;
        }
        Action::SetSideCallOnly(only) => {
            ctx.ctl.side_call_only.store(only, Ordering::Relaxed);
            ctx.store.lock().unwrap().settings.side_call_only = only;
            st.dirty = true;
        }
        // ---- Beta 0.11 · Fases 3–5: pantalla, cámara y audio de escritorio ----
        Action::ShareScreen(spec) => {
            if st.phase != Phase::Active {
                notify(ctx, "Entra en una llamada para compartir la pantalla.");
                return;
            }
            // una sola pantalla por llamada: la anterior se para YA (§1.7)
            st.share_screen.take();
            let target = match spec.kind {
                0 => crate::capture::ShareTarget::Monitor(spec.id as u32),
                1 => crate::capture::ShareTarget::Window(spec.id),
                2 => crate::capture::ShareTarget::Region {
                    x: spec.x,
                    y: spec.y,
                    w: spec.w.max(64),
                    h: spec.h.max(48),
                },
                _ => crate::capture::ShareTarget::TestPattern,
            };
            let (max_w, max_h) = res_max(spec.res);
            match crate::video::share(
                ctx.peers.clone(),
                target,
                crate::protocol::Lane::Screen,
                spec.fps.clamp(1, 60),
                max_w,
                max_h,
                quality_of(spec.quality),
            ) {
                Ok(ctl) => {
                    st.share_screen = Some(ctl);
                    // §1.1 «excluir WalkieRust de la captura»: al compartir
                    // pantalla, nuestra propia ventana se excluye (si el ajuste
                    // lo permite) para no enseñar los controles de la llamada.
                    let exclude = ctx.store.lock().unwrap().settings.share_exclude;
                    if exclude {
                        crate::capture::set_exclude_self(true);
                    }
                    // recordar la última configuración usada (§1.3)
                    {
                        let mut s = ctx.store.lock().unwrap();
                        s.settings.share_res = spec.res.min(4);
                        s.settings.share_fps = spec.fps.clamp(1, 60);
                        s.settings.share_quality = spec.quality.min(2);
                        st.dirty = true;
                    }
                    push_share_state(ctx, st);
                }
                Err(e) => {
                    let msg = format!("no pude empezar a compartir: {e:#}");
                    log::error(&msg);
                    notify(ctx, &msg);
                    push_share_state(ctx, st);
                }
            }
        }
        Action::StopShare(lane) => {
            if lane == 0 {
                if st.share_screen.take().is_some() {
                    crate::capture::set_exclude_self(false);
                }
            } else {
                st.share_camera.take();
            }
            push_share_state(ctx, st);
        }
        Action::ShareCamera(spec) => {
            if st.phase != Phase::Active {
                notify(ctx, "Entra en una llamada para encender la cámara.");
                return;
            }
            st.share_camera.take(); // una sola cámara: la anterior se apaga ya
            match crate::video::share(
                ctx.peers.clone(),
                crate::capture::ShareTarget::Camera(spec.dev),
                crate::protocol::Lane::Camera,
                spec.fps.clamp(1, 30),
                spec.w,
                spec.h,
                quality_of(spec.quality),
            ) {
                Ok(ctl) => st.share_camera = Some(ctl),
                Err(e) => {
                    let msg = format!("no pude encender la cámara: {e:#}");
                    log::error(&msg);
                    notify(ctx, &msg);
                }
            }
            push_share_state(ctx, st);
        }
        Action::RefreshShareList => {
            let mut srcs: Vec<msg::ShareSrc> = Vec::new();
            for m in crate::capture::list_monitors() {
                let title = if m.primary {
                    format!("{} · principal", m.name)
                } else {
                    m.name.clone()
                };
                srcs.push(msg::ShareSrc {
                    kind: 0,
                    id: m.idx as u64,
                    title,
                    w: m.w,
                    h: m.h,
                });
            }
            for w in crate::capture::list_windows() {
                srcs.push(msg::ShareSrc {
                    kind: 1,
                    id: w.id,
                    title: w.title.clone(),
                    w: w.w,
                    h: w.h,
                });
            }
            srcs.push(msg::ShareSrc {
                kind: 3, // 3 = TestPattern (2 es Region en ShareScreen)
                id: 0,
                title: "Patrón de prueba (diagnóstico)".into(),
                w: 640,
                h: 360,
            });
            ui(ctx, UiEvent::ShareList(srcs));
            let cams: Vec<msg::CamDev> = crate::capture::list_cameras()
                .into_iter()
                .map(|c| msg::CamDev {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    caps: c.caps.clone(),
                })
                .collect();
            ui(ctx, UiEvent::CamList(cams));
        }
        Action::ToggleDesk => {
            if st.phase != Phase::Active {
                notify(
                    ctx,
                    "Entra en una llamada para compartir el audio del escritorio.",
                );
                return;
            }
            if st.share_desk.is_some() {
                st.share_desk.take();
                push_share_state(ctx, st);
                return;
            }
            match crate::loopback::share_desk(ctx.peers.clone()) {
                Ok(ctl) => {
                    st.share_desk = Some(ctl);
                    notify(
                        ctx,
                        "Audio del escritorio activo. Con ALTAVOCES los demás se oirían a sí mismos por tu escritorio: mejor con auriculares.",
                    );
                    push_share_state(ctx, st);
                }
                Err(e) => {
                    let msg = format!("audio de escritorio: {e:#}");
                    log::error(&msg.clone());
                    notify(ctx, &msg);
                }
            }
        }
        Action::SetDeskVol(v) => {
            let v = v.clamp(0.0, 2.0);
            set_f32(&ctx.ctl.desk_vol, v);
            ctx.store.lock().unwrap().settings.desk_vol = v;
            st.dirty = true;
        }
        Action::SetDeskMuted(on) => {
            ctx.ctl.desk_muted.store(on, Ordering::Relaxed);
            ctx.store.lock().unwrap().settings.desk_muted = on;
            st.dirty = true;
        }
        Action::SetShareExclude(on) => {
            ctx.store.lock().unwrap().settings.share_exclude = on;
            st.dirty = true;
            crate::diag::event(&format!("captura: excluir-ventana-propia={on}"));
        }
        Action::TogglePeerCam(id) => {
            let changed = if let Some(p) = ctx.peers.lock().unwrap().get_mut(&id) {
                p.video.cam_hidden = !p.video.cam_hidden;
                p.video.camera.gen = p.video.camera.gen.wrapping_add(1);
                true
            } else {
                false
            };
            if changed {
                crate::video::signal_picture();
            }
        }
        Action::ExportBackup => export_backup(ctx),
        Action::ImportBackup => import_backup(ctx),
        // ---- Beta 2: salas con código y solicitudes de amigo ----
        Action::CreateRoom => {
            if st.phase != Phase::Idle {
                if st.room_host == Some(ctx.net.me) {
                    if let Some(sec) = &st.room_secret {
                        let ticket = protocol::format_room_ticket(&ctx.net.me, sec);
                        copy_to_clipboard(ctx, &ticket, "Código de sala copiado.");
                    }
                } else {
                    notify(ctx, "Termina primero la llamada actual.");
                }
                return;
            }
            let sec = fresh_secret();
            let ticket = protocol::format_room_ticket(&ctx.net.me, &sec);
            st.phase = Phase::Active;
            st.room_host = Some(ctx.net.me);
            st.room_secret = Some(sec);
            st.room_locked = false;
            st.host_grace_until = None;
            st.allowed.clear();
            ctx.ctl.deafened.store(false, Ordering::Relaxed);
            ctx.ctl.in_call.store(true, Ordering::Relaxed);
            ctx.ctl.wake_ctl();
            ui(ctx, UiEvent::CallStarted);
            ui(ctx, UiEvent::Screen(1));
            ui(
                ctx,
                UiEvent::Status("Sala creada (esperando invitados).".into()),
            );
            emit_room_info(ctx, st);
            copy_to_clipboard(
                ctx,
                &ticket,
                "Sala creada y código copiado al portapapeles.",
            );
        }
        Action::RegenerateRoomCode => {
            if st.room_host != Some(ctx.net.me) || st.phase != Phase::Active {
                return;
            }
            let sec = fresh_secret();
            let ticket = protocol::format_room_ticket(&ctx.net.me, &sec);
            st.room_secret = Some(sec);
            emit_room_info(ctx, st);
            copy_to_clipboard(ctx, &ticket, "Código regenerado y copiado.");
        }
        Action::ToggleRoomLock => {
            if st.room_host != Some(ctx.net.me) || st.phase != Phase::Active {
                return;
            }
            st.room_locked = !st.room_locked;
            emit_room_info(ctx, st);
            notify(
                ctx,
                if st.room_locked {
                    "Sala bloqueada: no entran nuevos invitados."
                } else {
                    "Sala desbloqueada."
                },
            );
        }
        Action::JoinRoom(ticket_str) => {
            if st.phase != Phase::Idle {
                notify(ctx, "Sal primero de la llamada actual.");
                return;
            }
            let Some((host, sec)) = protocol::parse_room_ticket(&ticket_str) else {
                notify(
                    ctx,
                    "Código de sala no válido (debe empezar por walkie://).",
                );
                return;
            };
            if host == ctx.net.me {
                notify(ctx, "Ese código pertenece a tu propia sala.");
                return;
            }
            let name = {
                let n = my_name(ctx);
                if n.is_empty() {
                    "Invitado".into()
                } else {
                    n
                }
            };
            let sec_hex = protocol::secret_to_hex(&sec);
            st.phase = Phase::Calling;
            st.room_host = Some(host);
            st.room_secret = None;
            st.room_locked = false;
            st.allowed.clear();
            st.allowed.insert(host);
            net::Net::dial(&ctx.net, host, format!("W1 {sec_hex} {name}"), name);
            st.pending
                .insert(host, (None, Instant::now() + ROOM_REQ_TIMEOUT, 2));
            ui(
                ctx,
                UiEvent::RoomAwaiting(true, "Esperando aprobación del anfitrión…".into()),
            );
            ui(
                ctx,
                UiEvent::Status("Solicitando entrada a la sala…".into()),
            );
            notify(ctx, "Solicitud enviada. Esperando al anfitrión…");
        }
        Action::PasteAndJoin => {
            let txt = match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                Ok(t) => t,
                Err(_) => {
                    notify(ctx, "No pude leer el portapapeles.");
                    return;
                }
            };
            let trimmed = txt.trim();
            if protocol::parse_room_ticket(trimmed).is_some() {
                handle_action(ctx, st, Action::JoinRoom(trimmed.to_string()));
            } else if trimmed.parse::<EndpointId>().is_ok() {
                ui(ctx, UiEvent::FillAddCode(trimmed.to_string()));
                notify(ctx, "Código de amigo pegado: ponle nombre y pulsa AÑADIR.");
            } else {
                notify(
                    ctx,
                    "El portapapeles no tiene un código de sala ni de amigo válido.",
                );
            }
        }
        Action::ApproveRoomReq(id) => {
            if st.room_host != Some(ctx.net.me) || st.phase != Phase::Active {
                return;
            }
            let Some((conn, tag, guest_name, _)) = st.room_reqs.remove(&id) else {
                return;
            };
            if ctx.peers.lock().unwrap().len() + 1 >= MAX_PEOPLE {
                reply_and_close(conn, b"B1");
                emit_room_reqs(ctx, st);
                notify(ctx, &format!("Sala llena (máximo {MAX_PEOPLE} personas)."));
                return;
            }
            st.allowed.insert(id);
            let existing: Vec<Connection> = ctx
                .peers
                .lock()
                .unwrap()
                .values()
                .map(|p| p.conn.clone())
                .collect();
            if !existing.is_empty() {
                net::Net::announce(&existing, id);
            }
            let list = member_list(ctx, st);
            net::Net::uni_write(&conn, format!("W2 {} {list}", ctx.net.me).into_bytes());
            insert_peer(ctx, id, conn, tag);
            set_peer_name_if_not_friend(ctx, &id, &guest_name);
            emit_room_reqs(ctx, st);
            ui(ctx, UiEvent::Status("En sala.".into()));
            notify(ctx, &format!("{guest_name} ha entrado en la sala."));
        }
        Action::RejectRoomReq(id) => {
            if st.room_host != Some(ctx.net.me) {
                return;
            }
            if let Some((conn, _, name, _)) = st.room_reqs.remove(&id) {
                reply_and_close(conn, b"R1");
                emit_room_reqs(ctx, st);
                notify(ctx, &format!("Has rechazado a {name}."));
            }
        }
        Action::KickPeer(id) => {
            if st.room_host != Some(ctx.net.me) {
                return;
            }
            st.allowed.remove(&id);
            st.pending.remove(&id);
            st.friend_reqs_in.remove(&id);
            ctx.recon.lock().unwrap().remove(&id);
            if let Some(p) = ctx.peers.lock().unwrap().remove(&id) {
                reply_and_close(p.conn, b"K1");
                ctx.snd.leave();
                notify(ctx, &format!("Has expulsado a {}.", p.name));
            }
            emit_friend_reqs(ctx, st);
        }
        Action::TransferHost(id) => {
            if st.room_host != Some(ctx.net.me) || st.phase != Phase::Active {
                return;
            }
            let target_name = {
                let g = ctx.peers.lock().unwrap();
                g.get(&id).map(|p| p.name.clone())
            };
            let Some(who) = target_name else {
                return;
            };
            for (_, (conn, _, _, _)) in st.room_reqs.drain() {
                reply_and_close(conn, b"W3");
            }
            st.room_host = Some(id);
            st.room_secret = None;
            st.room_locked = false;
            let conns: Vec<Connection> = ctx
                .peers
                .lock()
                .unwrap()
                .values()
                .map(|p| p.conn.clone())
                .collect();
            for c in conns {
                net::Net::uni_write(&c, format!("H1 {id}").into_bytes());
            }
            emit_room_reqs(ctx, st);
            emit_room_info(ctx, st);
            notify(ctx, &format!("{who} es ahora el anfitrión."));
        }
        Action::SendFriendReq(id) => {
            let conn = {
                let g = ctx.peers.lock().unwrap();
                g.get(&id).map(|p| p.conn.clone())
            };
            let Some(conn) = conn else {
                return;
            };
            if ctx.store.lock().unwrap().friend(&id).is_some() {
                notify(ctx, "Ya tenéis guardado a este amigo.");
                return;
            }
            let name = {
                let n = my_name(ctx);
                if n.is_empty() {
                    "Amigo".into()
                } else {
                    n
                }
            };
            net::Net::uni_write(&conn, format!("F1 {name}").into_bytes());
            notify(ctx, "Solicitud de amigo enviada.");
        }
        Action::AcceptFriendReq(id) => {
            let Some(req_name) = st.friend_reqs_in.remove(&id) else {
                return;
            };
            let added = {
                let mut s = ctx.store.lock().unwrap();
                add_unique_friend(&mut s, &id, &req_name)
            };
            if added {
                ui(ctx, UiEvent::Friends);
            }
            if let Some(conn) = ctx.peers.lock().unwrap().get(&id).map(|p| p.conn.clone()) {
                let name = {
                    let n = my_name(ctx);
                    if n.is_empty() {
                        "Amigo".into()
                    } else {
                        n
                    }
                };
                net::Net::uni_write(&conn, format!("F2 {name}").into_bytes());
            }
            emit_friend_reqs(ctx, st);
            notify(ctx, &format!("{req_name} añadido a tus amigos."));
        }
        Action::DeclineFriendReq(id) => {
            if st.friend_reqs_in.remove(&id).is_some() {
                emit_friend_reqs(ctx, st);
            }
        }
        // ---- Beta 3: utilidades, imágenes y archivos P2P ----
        Action::SetPreventSleep(on) => {
            ctx.ctl.prevent_sleep.store(on, Ordering::Relaxed);
            ctx.store.lock().unwrap().settings.prevent_sleep = on;
            st.dirty = true;
            ctx.ctl.wake_ctl();
        }
        Action::SetRememberMute(on) => {
            let muted_now = ctx.ctl.mic_muted.load(Ordering::Relaxed);
            let mut s = ctx.store.lock().unwrap();
            s.settings.remember_mute = on;
            s.settings.last_mic_muted = muted_now;
            st.dirty = true;
        }
        Action::SetMaxFileMb(mb) => {
            let clamped = mb.clamp(1, 2048);
            ctx.store.lock().unwrap().settings.max_file_mb = clamped;
            st.dirty = true;
            let label = if clamped >= 1024 {
                format!("{} GB", clamped / 1024)
            } else {
                format!("{clamped} MB")
            };
            notify(ctx, &format!("Límite de archivos: {label}."));
        }
        Action::TestOutputTone => {
            ctx.ctl.tone_seq.fetch_add(1, Ordering::Relaxed);
            ctx.ctl.wake_ctl();
            notify(ctx, "Reproduciendo tono de prueba…");
        }
        Action::SendClipboardImage => {
            if st.phase != Phase::Active {
                notify(ctx, "Solo puedes enviar imágenes dentro de una llamada.");
                return;
            }
            let conns: Vec<Connection> = ctx
                .peers
                .lock()
                .unwrap()
                .values()
                .map(|p| p.conn.clone())
                .collect();
            if conns.is_empty() {
                notify(ctx, "Nadie conectado todavía para recibir la imagen.");
                return;
            }
            let max_bytes = ctx
                .store
                .lock()
                .unwrap()
                .settings
                .max_file_mb
                .clamp(1, 2048) as u64
                * 1024
                * 1024;
            let img = match arboard::Clipboard::new().and_then(|mut c| c.get_image()) {
                Ok(i) => i,
                Err(_) => {
                    notify(ctx, "No hay ninguna imagen en el portapapeles.");
                    return;
                }
            };
            let w = img.width as u32;
            let h = img.height as u32;
            match crate::xfer::encode_rgba_to_png(w, h, &img.bytes) {
                Ok(png_bytes) => {
                    let name = format!("captura_{}.png", log::ymd_hms(log::now_secs()));
                    crate::xfer::spawn_send_bytes(
                        name,
                        "image".into(),
                        png_bytes,
                        conns,
                        max_bytes,
                        ctx.ui.clone(),
                        st.cancels.clone(),
                    );
                }
                Err(e) => notify(ctx, &format!("No pude convertir la imagen: {e}")),
            }
        }
        Action::PickAndSendFile => {
            if st.phase != Phase::Active {
                notify(ctx, "Solo puedes enviar archivos dentro de una llamada.");
                return;
            }
            let conns: Vec<Connection> = ctx
                .peers
                .lock()
                .unwrap()
                .values()
                .map(|p| p.conn.clone())
                .collect();
            if conns.is_empty() {
                notify(ctx, "Nadie conectado todavía para recibir el archivo.");
                return;
            }
            let max_bytes = ctx
                .store
                .lock()
                .unwrap()
                .settings
                .max_file_mb
                .clamp(1, 2048) as u64
                * 1024
                * 1024;
            let ui_tx = ctx.ui.clone();
            let cancels = st.cancels.clone();
            let handle = tokio::runtime::Handle::current();
            tokio::task::spawn_blocking(move || {
                if let Some(path) = crate::xfer::pick_file_dialog() {
                    let _guard = handle.enter();
                    crate::xfer::spawn_send_file(path, conns, max_bytes, ui_tx, cancels);
                }
            });
        }
        Action::CancelTransfer(id) => {
            if let Some(flag) = st.cancels.lock().unwrap().get(&id) {
                flag.store(true, Ordering::Relaxed);
            }
        }
        Action::RespondFileOffer(id, choice) => {
            let dec = match choice {
                0 => crate::xfer::IncomingDecision::AcceptDefault,
                1 => crate::xfer::IncomingDecision::SaveAs,
                _ => crate::xfer::IncomingDecision::Reject,
            };
            if let Some(tx) = st.pending_files.lock().unwrap().remove(&id) {
                let _ = tx.send(dec);
            }
        }
        Action::OpenFile(path) => {
            if !path.is_empty() {
                crate::xfer::open_file(std::path::Path::new(&path));
            }
        }
        Action::SaveFileAs(src, default_name) => {
            let ui_tx = ctx.ui.clone();
            tokio::task::spawn_blocking(move || {
                let src_p = std::path::Path::new(&src);
                if !src_p.exists() {
                    let _ = ui_tx.send(UiEvent::Note(
                        "El archivo ya no existe en su ruta original.".into(),
                        false,
                    ));
                    return;
                }
                if let Some(dst) = crate::xfer::pick_save_path_dialog(&default_name) {
                    match std::fs::copy(src_p, &dst) {
                        Ok(_) => {
                            let _ = ui_tx.send(UiEvent::Note(
                                format!("Copia guardada en {}", dst.display()),
                                false,
                            ));
                        }
                        Err(e) => {
                            let _ = ui_tx
                                .send(UiEvent::Note(format!("No se pudo guardar: {e}"), false));
                        }
                    }
                }
            });
        }
        Action::PreviewImage(path) => {
            let ui_tx = ctx.ui.clone();
            tokio::task::spawn_blocking(move || {
                let p = std::path::Path::new(&path);
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("imagen")
                    .to_string();
                match crate::xfer::load_preview_rgb(p, 1600) {
                    Some((w, h, rgb)) => {
                        let _ = ui_tx.send(UiEvent::ImagePreview { name, w, h, rgb });
                    }
                    None => {
                        // Formato no PNG/JPEG: abrir en el visor de Windows
                        crate::xfer::open_file(p);
                    }
                }
            });
        }
        Action::OpenDownloadsFolder => {
            crate::xfer::open_folder(&crate::xfer::received_dir());
        }
        // ---- Beta 4: preferencias MAREA, silenciar todos, overlay y bandeja ----
        Action::MuteAllPeers(muted) => {
            let mut g = ctx.peers.lock().unwrap();
            for p in g.values_mut() {
                p.muted = muted;
            }
            drop(g);
            notify(
                ctx,
                if muted {
                    "Todos los participantes silenciados en local."
                } else {
                    "Audio de todos reactivado."
                },
            );
        }
        Action::SetConfirmLeave(on) => {
            ctx.store.lock().unwrap().settings.confirm_leave = on;
            st.dirty = true;
        }
        Action::SetJoinLeaveSounds(on) => {
            ctx.ctl.join_leave_sounds.store(on, Ordering::Relaxed);
            ctx.store.lock().unwrap().settings.join_leave_sounds = on;
            st.dirty = true;
        }
        Action::SetMuteNotesInCall(on) => {
            ctx.ctl.mute_notes_in_call.store(on, Ordering::Relaxed);
            ctx.store.lock().unwrap().settings.mute_notes_in_call = on;
            st.dirty = true;
        }
        Action::SetCloseToTray(on) => {
            ctx.store.lock().unwrap().settings.close_to_tray = on;
            st.dirty = true;
        }
        Action::SetOverlayEnabled(on) => {
            ctx.ctl.overlay_enabled.store(on, Ordering::Relaxed);
            ctx.store.lock().unwrap().settings.overlay_enabled = on;
            st.dirty = true;
            ui(ctx, UiEvent::OverlayOn(on)); // sincroniza el toggle en Ajustes (y bandeja)
            if !on {
                crate::overlay::update(crate::overlay::OverlayState::default());
            }
        }
        Action::SetShowTooltips(on) => {
            ctx.store.lock().unwrap().settings.show_tooltips = on;
            st.dirty = true;
        }
        Action::SetChatPrefs(open, width) => {
            let mut s = ctx.store.lock().unwrap();
            s.settings.chat_open = open;
            s.settings.chat_width = width.clamp(220.0, 460.0);
            st.dirty = true;
        }
        Action::ResetSettings => {
            let (my_name, ptt_k, mute_k, deaf_k) = {
                let s = ctx.store.lock().unwrap();
                (
                    s.settings.my_name.clone(),
                    s.settings.ptt_key.clone(),
                    s.settings.mute_key.clone(),
                    s.settings.deafen_key.clone(),
                )
            };
            let def = crate::friends::Stored {
                my_name,
                ptt_key: ptt_k,
                mute_key: mute_k,
                deafen_key: deaf_k,
                ..Default::default()
            };
            ctx.ctl.mode.store(def.mic_mode, Ordering::Relaxed);
            ctx.ctl.aec.store(def.aec, Ordering::Relaxed);
            ctx.ctl.ns_level.store(def.ns_level, Ordering::Relaxed);
            set_f32(&ctx.ctl.ns_mix, def.ns_mix);
            set_f32(&ctx.ctl.mic_gain, def.mic_gain);
            set_f32(&ctx.ctl.master_vol, def.master_vol);
            ctx.ctl.dnd.store(def.dnd, Ordering::Relaxed);
            ctx.ctl
                .ptt_tail_ms
                .store(def.ptt_tail_ms, Ordering::Relaxed);
            set_f32(&ctx.ctl.threshold, def.threshold * def.threshold * 0.25);
            set_f32(&ctx.ctl.sounds, def.sounds);
            ctx.ctl
                .prevent_sleep
                .store(def.prevent_sleep, Ordering::Relaxed);
            ctx.ctl
                .join_leave_sounds
                .store(def.join_leave_sounds, Ordering::Relaxed);
            ctx.ctl
                .overlay_enabled
                .store(def.overlay_enabled, Ordering::Relaxed);
            ctx.ctl
                .mute_notes_in_call
                .store(def.mute_notes_in_call, Ordering::Relaxed);
            ctx.ctl.side.store(def.side, Ordering::Relaxed);
            set_f32(&ctx.ctl.side_vol, def.side_vol);
            ctx.ctl
                .side_call_only
                .store(def.side_call_only, Ordering::Relaxed);
            set_f32(&ctx.ctl.desk_vol, def.desk_vol);
            ctx.ctl.desk_muted.store(def.desk_muted, Ordering::Relaxed);
            ctx.ctl.auto_level.store(def.auto_level, Ordering::Relaxed);
            ctx.store.lock().unwrap().settings = def;
            st.dirty = true;
            crate::overlay::update(crate::overlay::OverlayState::default());
            ui(ctx, UiEvent::SettingsReset);
            notify(
                ctx,
                "Ajustes restablecidos (tus amigos y nombre se conservan).",
            );
        }
        Action::PttDown => {
            ctx.ctl.ptt.store(true, Ordering::Relaxed);
            ctx.ctl.ptt_by_key.store(false, Ordering::Relaxed);
        }
        Action::PttUp => ctx.ctl.ptt.store(false, Ordering::Relaxed),
        // ---- Beta 5 QoL ----
        Action::Redial(index) => {
            if st.phase == Phase::Ringing {
                notify(ctx, "Contesta o rechaza la llamada que te llega.");
                return;
            }
            let ids: Vec<EndpointId> = {
                let s = ctx.store.lock().unwrap();
                match s.settings.recent.get(index) {
                    Some(r) => r.ids.iter().filter_map(|i| i.parse().ok()).collect(),
                    None => Vec::new(),
                }
            };
            if ids.is_empty() {
                notify(ctx, "Esa llamada reciente ya no está disponible.");
                return;
            }
            let who: String = {
                let s = ctx.store.lock().unwrap();
                ids.iter()
                    .map(|id| s.name_for(id))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            notify(ctx, &format!("Volviendo a llamar a {who}…"));
            call_ids(ctx, st, &ids);
        }
        Action::SetAutoLevel(on) => {
            ctx.ctl.auto_level.store(on, Ordering::Relaxed);
            let mut s = ctx.store.lock().unwrap();
            s.settings.auto_level = on;
            let _ = s.save();
        }
        Action::SetPttToggle(on) => {
            if on {
                // al activar el modo alternativo se parte de micro cerrado
                ctx.ctl.ptt.store(false, Ordering::Relaxed);
            }
            let mut s = ctx.store.lock().unwrap();
            s.settings.ptt_toggle = on;
            let _ = s.save();
        }
        Action::ToggleFriendFav(name) => {
            {
                let mut s = ctx.store.lock().unwrap();
                let Some(f) = s.friends.iter_mut().find(|f| f.name == name) else {
                    return;
                };
                f.fav = !f.fav;
                s.sort_friends();
                let _ = s.save();
            }
            ui(ctx, UiEvent::Friends);
        }
        Action::SaveWindowState(w, h, x, y) => {
            let mut s = ctx.store.lock().unwrap();
            s.settings.win_w = w;
            s.settings.win_h = h;
            s.settings.win_x = x;
            s.settings.win_y = y;
            let _ = s.save();
        }
        Action::Shutdown => {}
        // ---- Beta 6 QoL ----
        Action::ToggleHold => {
            let was = ctx.ctl.hold.fetch_xor(true, Ordering::Relaxed);
            ctx.snd.deafen_cue(!was);
            notify(
                ctx,
                if was {
                    "De vuelta en la llamada."
                } else {
                    "Llamada EN ESPERA: no oyes ni transmites (conexión viva)."
                },
            );
        }
        Action::ToggleSolo(id) => {
            let mut g = ctx.peers.lock().unwrap();
            let target = g.get(&id).map(|p| !p.solo).unwrap_or(false);
            for q in g.values_mut() {
                q.solo = false;
            }
            if let Some(p) = g.get_mut(&id) {
                p.solo = target;
            }
            drop(g);
            if target {
                notify(
                    ctx,
                    &format!(
                        "Escuchando SOLO a {} (los demás bajan).",
                        name_for(ctx, &id)
                    ),
                );
            }
        }
        Action::AnswerWaiting => {
            let Some((id, conn, members, tag, _)) = st.waiting_in.take() else {
                return;
            };
            ui(ctx, UiEvent::WaitingIn(false, String::new()));
            if st.phase != Phase::Idle {
                end_call(ctx, st, "Cambiando a la nueva llamada…");
            }
            st.ringing = Some((id, conn, members, tag, Instant::now()));
            st.phase = Phase::Ringing;
            accept(ctx, st);
        }
        Action::RejectWaiting => {
            if let Some((id, conn, ..)) = st.waiting_in.take() {
                reply_and_close(conn, b"B1");
                ui(ctx, UiEvent::WaitingIn(false, String::new()));
                notify(ctx, &format!("Has rechazado a {}.", name_for(ctx, &id)));
            }
        }
        Action::SetAlwaysOnTop(on) => {
            ctx.store.lock().unwrap().settings.always_on_top = on;
            st.dirty = true;
            crate::ui::apply_topmost(on);
            ui(ctx, UiEvent::TopmostOn(on));
        }
        Action::SetGamingMode(on) => {
            ctx.store.lock().unwrap().settings.gaming_mode = on;
            st.dirty = true;
        }
        Action::EditGroup(old, new, members) => {
            let ok = {
                let mut s = ctx.store.lock().unwrap();
                let ok = s.edit_group(&old, &new, members);
                if ok {
                    let _ = s.save();
                }
                ok
            };
            ui(ctx, UiEvent::Groups);
            notify(
                ctx,
                if ok {
                    "Grupo guardado."
                } else {
                    "No pude guardar el grupo (¿nombre repetido o sin miembros?)."
                },
            );
        }
        Action::ProbePresence => probe_all(ctx, st),
        Action::ApplyPreset(name) => apply_preset(ctx, st, &name),
        Action::SavePreset(name) => {
            let clean: String = name.trim().chars().take(24).collect();
            if clean.is_empty() {
                notify(ctx, "Ponle un nombre al preset.");
                return;
            }
            let names = {
                let mut s = ctx.store.lock().unwrap();
                let p = NamedPreset {
                    mic_mode: s.settings.mic_mode,
                    threshold: s.settings.threshold,
                    ns_level: s.settings.ns_level,
                    ns_mix: s.settings.ns_mix,
                    aec: s.settings.aec,
                    mic_gain: s.settings.mic_gain,
                    master_vol: s.settings.master_vol,
                    sounds: s.settings.sounds,
                    auto_level: s.settings.auto_level,
                    name: clean.clone(),
                };
                s.settings.presets.retain(|p| p.name != clean);
                s.settings.presets.push(p);
                let _ = s.save();
                s.settings
                    .presets
                    .iter()
                    .map(|p| p.name.clone())
                    .collect::<Vec<_>>()
            };
            ui(ctx, UiEvent::Presets(names));
            notify(ctx, &format!("Preset «{clean}» guardado."));
        }
        Action::DeletePreset(name) => {
            let names = {
                let mut s = ctx.store.lock().unwrap();
                s.settings.presets.retain(|p| p.name != name);
                let _ = s.save();
                s.settings
                    .presets
                    .iter()
                    .map(|p| p.name.clone())
                    .collect::<Vec<_>>()
            };
            ui(ctx, UiEvent::Presets(names));
            notify(ctx, &format!("Preset «{name}» borrado."));
        }
        Action::ResetCategory(cat) => reset_category(ctx, st, cat),
        Action::SetOverlayCfg(corner, alpha, scale, monitor, ping, names, autohide) => {
            {
                let mut s = ctx.store.lock().unwrap();
                s.settings.ov_corner = corner.min(3);
                s.settings.ov_alpha = alpha.clamp(40, 255);
                s.settings.ov_scale = scale.min(2);
                s.settings.ov_monitor = monitor.min(1);
                s.settings.ov_show_ping = ping;
                s.settings.ov_show_names = names;
                s.settings.ov_autohide = autohide;
                let _ = s.save();
            }
            crate::overlay::set_cfg(crate::overlay::OverlayCfg::from_settings(
                corner, alpha, scale, monitor, ping, names,
            ));
        }
        Action::FinishWizard => {
            ctx.store.lock().unwrap().settings.first_run_done = true;
            st.dirty = true;
        }
        Action::RestartWizard => {
            ui(ctx, UiEvent::WizardOpen);
        }
        Action::SetLang(lang) => {
            let norm = if lang.eq_ignore_ascii_case("es") {
                "es"
            } else {
                "en"
            };
            ctx.store.lock().unwrap().settings.lang = norm.to_string();
            st.dirty = true;
        }
    }
}

fn handle_event(ctx: &Ctx, st: &mut State, e: NetEvent) {
    match e {
        NetEvent::DialedOk(id, conn, tag) => {
            // Sonda «¿quién está?»: la conexión debe QUEDAR VIVA para que llegue
            // el P2 del remoto; la cierran el propio P2 o su cierre (Closed).
            // Cerrarla aquí mataba la respuesta en vuelo y la sonda podía marcar
            // «no conectado» a gente en línea (hallado en la auditoría beta7).
            if st.probe_pending.contains_key(&id) {
                return;
            }
            let purpose = st.pending.get(&id).map(|(_, _, p)| *p);
            match purpose {
                Some(0) => {
                    if let Some(entry) = st.pending.get_mut(&id) {
                        entry.0 = Some((conn, tag));
                    }
                }
                Some(2) => {
                    let deadline = Instant::now() + ROOM_REQ_TIMEOUT;
                    if let Some(entry) = st.pending.get_mut(&id) {
                        entry.0 = Some((conn.clone(), tag));
                        entry.1 = deadline;
                    }
                    st.room_awaiting = Some((id, conn, tag, deadline));
                }
                Some(1) => {
                    st.pending.remove(&id);
                    if st.phase == Phase::Active && st.allowed.contains(&id) {
                        insert_peer(ctx, id, conn, tag);
                        if st.room_host == Some(id) {
                            st.host_grace_until = None;
                        }
                    } else {
                        close_conn(&conn);
                    }
                }
                _ => close_conn(&conn), // invitación caducada, etc.
            }
        }
        NetEvent::DialedFail(id) => {
            if st.probe_pending.contains_key(&id) {
                probe_done(ctx, st, &id, false, 0);
                return;
            }
            let was_room_join = st.pending.get(&id).is_some_and(|(_, _, p)| *p == 2)
                || st.room_awaiting.as_ref().is_some_and(|(h, ..)| *h == id);
            st.pending.remove(&id);
            if was_room_join {
                reset_room_state(ctx, st, true);
                end_call(ctx, st, "No se pudo conectar con la sala.");
                return;
            }
            let who = name_for(ctx, &id);
            if st.phase == Phase::Active {
                // La ventana NO se reinicia en cada fallo: se conserva el plazo
                // original y solo se avisa la primera vez (bug-hunt beta7, C-2).
                let is_new = {
                    let mut r = ctx.recon.lock().unwrap();
                    recon_open_map(&mut r, id, Instant::now())
                };
                if is_new {
                    notify(ctx, &format!("Sin conexión con {who}; reintentando 30 s…"));
                }
            } else {
                notify(ctx, &format!("No se pudo conectar con {who}."));
                if st.phase == Phase::Calling
                    && st.pending.is_empty()
                    && ctx.peers.lock().unwrap().is_empty()
                {
                    end_call(ctx, st, "No se pudo llamar.");
                }
            }
        }
        NetEvent::Incoming(id, conn, hello, tag) => match hello {
            Hello::Invite(members) => {
                let known = {
                    let mut s = ctx.store.lock().unwrap();
                    if s.friend(&id).is_some() {
                        // Presencia local (Beta 5): nos acaba de llamar → está conectado.
                        s.touch_friend(&id);
                        true
                    } else {
                        false
                    }
                };
                if !known {
                    close_conn(&conn);
                    notify(ctx, "Llamada de un desconocido: rechazada.");
                } else if ctx.ctl.dnd.load(Ordering::Relaxed) {
                    reply_and_close(conn, b"B1");
                    let who = name_for(ctx, &id);
                    log::info(&format!("llamada de {who} silenciada por No molestar"));
                } else if st.phase == Phase::Idle {
                    if members.len() > MAX_PEOPLE {
                        reply_and_close(conn, b"B1");
                    } else {
                        st.ringing = Some((id, conn, members, tag, Instant::now()));
                        st.phase = Phase::Ringing;
                        ctx.ctl.ringing.store(true, Ordering::Relaxed);
                        ctx.ctl.wake_ctl();
                        ctx.snd.ring_on();
                        let count = st
                            .ringing
                            .as_ref()
                            .map(|(_, _, m, _, _)| m.len())
                            .unwrap_or(0);
                        let who = name_for(ctx, &id);
                        ui(ctx, UiEvent::Incoming(true, who, count));
                    }
                } else if st.phase == Phase::Active || st.phase == Phase::Calling {
                    // Beta 6 QoL: aviso de llamada en espera — alguien te llama
                    // mientras estás en llamada; decides sin perder la actual.
                    if members.len() > MAX_PEOPLE {
                        reply_and_close(conn, b"B1");
                    } else if st.waiting_in.is_none() {
                        st.waiting_in = Some((id, conn, members, tag, Instant::now()));
                        let who = name_for(ctx, &id);
                        ui(ctx, UiEvent::WaitingIn(true, who.clone()));
                        notify(ctx, &format!("{who} te llama mientras estás en llamada."));
                    } else {
                        reply_and_close(conn, b"B1");
                    }
                } else {
                    reply_and_close(conn, b"B1");
                }
            }
            Hello::Join => {
                let known = ctx.store.lock().unwrap().friend(&id).is_some();
                let vouched_by_invite = st
                    .ringing
                    .as_ref()
                    .is_some_and(|(_, _, members, _, _)| members.contains(&id));
                if (st.phase == Phase::Active || st.phase == Phase::Calling)
                    && st.allowed.contains(&id)
                {
                    if let Some((Some((old, old_tag)), _, _)) = st.pending.remove(&id) {
                        // No cerrar la conexión si es la MISMA que acaba de mandar J1 al aceptar.
                        if old_tag != tag {
                            close_conn(&old);
                        }
                    }
                    insert_peer(ctx, id, conn, tag);
                    if st.room_host == Some(id) {
                        st.host_grace_until = None;
                    }
                    if st.phase == Phase::Calling {
                        st.phase = Phase::Active;
                        ui(ctx, UiEvent::Status("En llamada.".into()));
                    }
                } else if (known || vouched_by_invite)
                    && (st.phase == Phase::Ringing || st.phase == Phase::Idle)
                {
                    // La conexión anterior en `early` se cierra al reemplazarla:
                    // antes se descartaba sin cerrar y su tarea seguía viva hasta
                    // el timeout de inactividad (bug-hunt beta7, M-1).
                    if let Some((old, _)) = st.early.insert(id, (conn, tag)) {
                        close_conn(&old);
                    }
                } else {
                    close_conn(&conn);
                }
            }
            Hello::RoomJoin { secret_hex, name } => {
                if st.room_host != Some(ctx.net.me) || st.phase != Phase::Active || st.room_locked {
                    reply_and_close(conn, b"W3");
                    return;
                }
                let Some(expected) = st.room_secret.as_ref() else {
                    reply_and_close(conn, b"W3");
                    return;
                };
                let Some(got) = protocol::hex_to_secret(&secret_hex) else {
                    reply_and_close(conn, b"W3");
                    return;
                };
                if !protocol::ct_eq_16(expected, &got) {
                    reply_and_close(conn, b"W3");
                    return;
                }
                if ctx.peers.lock().unwrap().len() + 1 >= MAX_PEOPLE {
                    reply_and_close(conn, b"B1");
                    return;
                }
                if ctx.peers.lock().unwrap().contains_key(&id) {
                    close_conn(&conn);
                    return;
                }
                if !st.room_reqs.contains_key(&id) && st.room_reqs.len() >= MAX_ROOM_REQS {
                    reply_and_close(conn, b"W3");
                    return;
                }
                if let Some((old_conn, ..)) = st.room_reqs.insert(
                    id,
                    (conn, tag, name.clone(), Instant::now() + ROOM_REQ_TIMEOUT),
                ) {
                    close_conn(&old_conn);
                }
                emit_room_reqs(ctx, st);
                notify(ctx, &format!("{name} quiere entrar en la sala."));
            }
            Hello::RoomAccept { host, members } => {
                let waiting_match = st.room_awaiting.as_ref().is_some_and(|(h, ..)| *h == id)
                    || st.pending.get(&id).is_some_and(|(_, _, p)| *p == 2);
                if !waiting_match {
                    close_conn(&conn);
                    return;
                }
                st.pending.remove(&id);
                st.room_awaiting = None;
                st.room_host = Some(host);
                st.room_secret = None;
                st.room_locked = false;
                st.host_grace_until = None;
                st.allowed = members.into_iter().filter(|m| *m != ctx.net.me).collect();
                st.allowed.insert(id);
                st.allowed.insert(host);
                ctx.ctl.deafened.store(false, Ordering::Relaxed);
                ctx.ctl.in_call.store(true, Ordering::Relaxed);
                ctx.ctl.wake_ctl();
                insert_peer(ctx, id, conn, tag);
                let mut targets: Vec<EndpointId> = st.allowed.iter().copied().collect();
                targets.sort();
                for m in targets {
                    if m != id && ctx.net.me < m && !ctx.peers.lock().unwrap().contains_key(&m) {
                        net::Net::dial(&ctx.net, m, "J1".into(), my_name(ctx));
                        st.pending
                            .insert(m, (None, Instant::now() + DIAL_TIMEOUT, 1));
                    }
                }
                for (eid, (c, t)) in st.early.drain() {
                    if st.allowed.contains(&eid) {
                        insert_peer(ctx, eid, c, t);
                    } else {
                        close_conn(&c);
                    }
                }
                st.phase = Phase::Active;
                ui(ctx, UiEvent::RoomAwaiting(false, String::new()));
                ui(ctx, UiEvent::CallStarted);
                ui(ctx, UiEvent::Screen(1));
                ui(ctx, UiEvent::Status("En sala.".into()));
                emit_room_info(ctx, st);
            }
            Hello::RoomLocked => {
                let waiting_match = st.room_awaiting.as_ref().is_some_and(|(h, ..)| *h == id)
                    || st.pending.get(&id).is_some_and(|(_, _, p)| *p == 2);
                if waiting_match {
                    st.pending.remove(&id);
                    end_call(ctx, st, "Sala cerrada, llena o código no válido.");
                } else {
                    close_conn(&conn);
                }
            }
            Hello::Kick => {
                if st.room_host == Some(id) && st.phase == Phase::Active {
                    end_call(ctx, st, "El anfitrión te ha expulsado de la sala.");
                }
            }
            Hello::HostTransfer(new_host) => {
                if st.room_host != Some(id) || st.phase != Phase::Active {
                    return;
                }
                st.room_host = Some(new_host);
                st.host_grace_until = None;
                if new_host == ctx.net.me {
                    st.room_secret = Some(fresh_secret());
                    st.room_locked = false;
                    emit_room_info(ctx, st);
                    notify(ctx, "Ahora eres el anfitrión de la sala.");
                } else {
                    st.room_secret = None;
                    st.room_locked = false;
                    emit_room_info(ctx, st);
                    let who = name_for(ctx, &new_host);
                    notify(ctx, &format!("{who} es ahora el anfitrión."));
                }
            }
            Hello::FriendReq(name) => {
                if !ctx.peers.lock().unwrap().contains_key(&id) {
                    return;
                }
                if ctx.store.lock().unwrap().friend(&id).is_some() {
                    return;
                }
                st.friend_reqs_in.insert(id, name.clone());
                emit_friend_reqs(ctx, st);
                notify(ctx, &format!("{name} quiere añadirte como amigo."));
            }
            Hello::FriendAck(name) => {
                if !ctx.peers.lock().unwrap().contains_key(&id) {
                    return;
                }
                let added = {
                    let mut s = ctx.store.lock().unwrap();
                    add_unique_friend(&mut s, &id, &name)
                };
                if added {
                    ui(ctx, UiEvent::Friends);
                    notify(ctx, &format!("{name} aceptó tu solicitud de amigo."));
                }
            }
            Hello::Probe => {
                // sonda «¿quién está?»: contestar P2 y cerrar (0 estado, 0 notificaciones)
                reply_and_close(conn, b"P2");
            }
            Hello::ProbeAck => {
                if let Some(t0) = st.probe_pending.get(&id) {
                    let ms = t0.elapsed().as_millis().min(999) as u16;
                    probe_done(ctx, st, &id, true, ms);
                }
                close_conn(&conn);
            }
            _ => close_conn(&conn), // versión vieja y otros: se cierra
        },
        NetEvent::Reply(id, kind) => {
            let was_room_join = st.room_awaiting.as_ref().is_some_and(|(h, ..)| *h == id)
                || st.pending.get(&id).is_some_and(|(_, _, p)| *p == 2);
            let who = name_for(ctx, &id);
            st.pending.remove(&id);
            if was_room_join {
                let msg = match kind {
                    ReplyKind::Reject => "El anfitrión rechazó tu entrada a la sala.",
                    ReplyKind::Busy => "La sala está llena.",
                    ReplyKind::Version => "El anfitrión usa otra versión: actualizad los dos.",
                };
                end_call(ctx, st, msg);
                return;
            }
            match kind {
                ReplyKind::Reject => notify(ctx, &format!("{who} ha rechazado la llamada.")),
                ReplyKind::Busy => notify(ctx, &format!("{who} está ocupado.")),
                ReplyKind::Version => {
                    notify(ctx, &format!("{who} usa otra versión: actualizad los dos."))
                }
            }
            if st.phase == Phase::Calling
                && st.pending.is_empty()
                && ctx.peers.lock().unwrap().is_empty()
            {
                end_call(ctx, st, "Llamada fallida.");
            }
        }
        NetEvent::Bye(id, tag) => {
            // Despedida limpia: colgar NO se trata como caída ni lanza reconexión de 30 s.
            let was_peer = ctx
                .peers
                .lock()
                .unwrap()
                .get(&id)
                .map(|p| p.tag == tag)
                .unwrap_or(false);
            if was_peer {
                let who = name_for(ctx, &id);
                ctx.peers.lock().unwrap().remove(&id);
                ctx.recon.lock().unwrap().remove(&id);
                st.allowed.remove(&id);
                if st.friend_reqs_in.remove(&id).is_some() {
                    emit_friend_reqs(ctx, st);
                }
                if st.room_host == Some(id) {
                    st.room_host = None;
                    st.host_grace_until = None;
                    emit_room_info(ctx, st);
                }
                if ctx.ctl.join_leave_sounds.load(Ordering::Relaxed) {
                    ctx.snd.leave();
                }
                notify(ctx, &format!("{who} ha salido de la llamada."));
            }
            if let Some((rid, _, _, rtag, _)) = &st.ringing {
                if *rid == id && *rtag == tag {
                    st.ringing = None;
                    st.phase = Phase::Idle;
                    ctx.ctl.ringing.store(false, Ordering::Relaxed);
                    ctx.ctl.wake_ctl();
                    ctx.snd.ring_off();
                    ui(ctx, UiEvent::Incoming(false, String::new(), 0));
                    notify(ctx, "La llamada se ha cancelado.");
                }
            }
        }
        NetEvent::PeerName(id, remote_name) => {
            set_peer_name_if_not_friend(ctx, &id, &remote_name);
        }
        NetEvent::Announce(from, new) => {
            if st.phase == Phase::Active && new != ctx.net.me {
                let inserted = st.allowed.insert(new);
                let who = name_for(ctx, &new);
                let by = name_for(ctx, &from);
                notify(ctx, &format!("{by} invita a {who}."));
                // Cerrar el hueco de malla cuando mi id es menor que el nuevo invitado.
                if inserted
                    && ctx.net.me < new
                    && !ctx.peers.lock().unwrap().contains_key(&new)
                    && !st.pending.contains_key(&new)
                {
                    net::Net::dial(&ctx.net, new, "J1".into(), my_name(ctx));
                    st.pending
                        .insert(new, (None, Instant::now() + DIAL_TIMEOUT, 1));
                }
            }
        }
        NetEvent::Chat(id, text) => {
            let allowed = ctx.peers.lock().unwrap().contains_key(&id) || st.allowed.contains(&id);
            if !allowed {
                return;
            }
            ctx.store.lock().unwrap().touch_friend(&id);
            let from = name_for(ctx, &id);
            ui(
                ctx,
                UiEvent::Chat {
                    from,
                    text,
                    mine: false,
                },
            );
        }
        NetEvent::FileStream(id, stream) => {
            let allowed = ctx.peers.lock().unwrap().contains_key(&id) || st.allowed.contains(&id);
            if !allowed {
                return;
            }
            let from = name_for(ctx, &id);
            let max_bytes = ctx
                .store
                .lock()
                .unwrap()
                .settings
                .max_file_mb
                .clamp(1, 2048) as u64
                * 1024
                * 1024;
            crate::xfer::spawn_recv_file(
                from,
                stream,
                max_bytes,
                crate::xfer::received_dir(),
                ctx.ui.clone(),
                st.cancels.clone(),
                st.pending_files.clone(),
            );
        }
        NetEvent::Closed(id, tag) => {
            let short: String = id.to_string().chars().take(8).collect();
            crate::diag::event(&format!("net_closed peer={short} tag={tag}")); // TEMP-TEST
                                                                               // sonda «¿quién está?» cerrada sin P2 → no está conectado
            if st.probe_pending.remove(&id).is_some() {
                probe_done(ctx, st, &id, false, 0);
                return;
            }
            // ¿era el par activo?
            let was_peer = ctx
                .peers
                .lock()
                .unwrap()
                .get(&id)
                .map(|p| p.tag == tag)
                .unwrap_or(false);
            if was_peer {
                ctx.peers.lock().unwrap().remove(&id);
                if ctx.ctl.join_leave_sounds.load(Ordering::Relaxed) {
                    ctx.snd.leave();
                }
                if st.phase == Phase::Active {
                    let who = name_for(ctx, &id);
                    if st.room_host == Some(id) {
                        st.host_grace_until = Some(Instant::now() + HOST_GRACE);
                        notify(
                            ctx,
                            &format!("{who} (anfitrión) se desconectó; sala abierta 30 s…"),
                        );
                    } else {
                        notify(
                            ctx,
                            &format!("{who} se ha desconectado; reintentando 30 s…"),
                        );
                    }
                    ctx.recon
                        .lock()
                        .unwrap()
                        .insert(id, (Instant::now(), Instant::now() + RECON_WINDOW));
                }
            }
            // ¿timbre cancelado?
            if let Some((rid, _, _, rtag, _)) = &st.ringing {
                if *rid == id && *rtag == tag {
                    st.ringing = None;
                    st.phase = Phase::Idle;
                    ctx.ctl.ringing.store(false, Ordering::Relaxed);
                    ctx.ctl.wake_ctl();
                    ctx.snd.ring_off();
                    ui(ctx, UiEvent::Incoming(false, String::new(), 0));
                    notify(ctx, "La llamada se ha cancelado.");
                }
            }
            // ¿pendiente que se cerró antes de contestar?
            let pending_kind = st.pending.get(&id).and_then(|(c, _, p)| {
                c.as_ref()
                    .and_then(|(_, t)| if *t == tag { Some(*p) } else { None })
            });
            match pending_kind {
                Some(0) => {
                    st.pending.remove(&id);
                    let who = name_for(ctx, &id);
                    notify(ctx, &format!("{who} ha cortado sin contestar."));
                }
                Some(2) => {
                    st.pending.remove(&id);
                    end_call(ctx, st, "El anfitrión cerró la conexión.");
                }
                _ => {}
            }
            if st.room_reqs.get(&id).is_some_and(|(_, t, _, _)| *t == tag) {
                st.room_reqs.remove(&id);
                emit_room_reqs(ctx, st);
            }
            st.early.remove(&id);
        }
    }
}

fn handle_tick(ctx: &Ctx, st: &mut State) {
    let now = Instant::now();
    // Captura que murió sola: apagar el botón y avisar.
    let mut lost = false;
    if st.share_screen.as_ref().is_some_and(|c| c.ended()) {
        st.share_screen = None;
        crate::capture::set_exclude_self(false);
        notify(
            ctx,
            "Se ha dejado de compartir la pantalla: la captura se cerró.",
        );
        lost = true;
    }
    if st.share_camera.as_ref().is_some_and(|c| c.ended()) {
        st.share_camera = None;
        #[cfg(windows)]
        let detail = crate::camera_mf::take_last_error();
        #[cfg(not(windows))]
        let detail: Option<String> = None;
        match detail {
            Some(err) => notify(ctx, &format!("Cámara apagada: {err}")),
            None => notify(
                ctx,
                "La cámara se ha apagado: no se pudo abrir o se desconectó.",
            ),
        }
        lost = true;
    }
    if st.share_desk.as_ref().is_some_and(|c| c.ended()) {
        st.share_desk = None;
        notify(ctx, "Se ha dejado de compartir el audio del escritorio.");
        lost = true;
    }
    if lost {
        push_share_state(ctx, st);
    }
    // Tiempo límite de lo saliente
    let expired: Vec<EndpointId> = st
        .pending
        .iter()
        .filter(|(_, (_, deadline, _))| now > *deadline)
        .map(|(id, _)| *id)
        .collect();
    for id in expired {
        let (c, _, purpose) = st.pending.remove(&id).unwrap();
        if let Some((conn, _)) = c {
            close_conn(&conn);
        }
        let who = name_for(ctx, &id);
        match purpose {
            0 => notify(ctx, &format!("{who} no contesta.")),
            2 => {
                end_call(ctx, st, "El anfitrión no respondió a tiempo.");
                return;
            }
            _ => {
                if st.phase == Phase::Active {
                    // Igual que en DialedFail: conservar el plazo original y
                    // avisar solo la primera vez (bug-hunt beta7, C-2).
                    let is_new = {
                        let mut r = ctx.recon.lock().unwrap();
                        recon_open_map(&mut r, id, Instant::now())
                    };
                    if is_new {
                        notify(ctx, &format!("Reintentando con {who}…"));
                    }
                } else {
                    notify(ctx, &format!("No se pudo conectar con {who}."));
                }
            }
        }
    }
    // Ventana de reconexión
    let mut retry = Vec::new();
    let mut lost = Vec::new();
    {
        let mut recon = ctx.recon.lock().unwrap();
        let ids: Vec<EndpointId> = recon.keys().copied().collect();
        for id in ids {
            let Some((next, until)) = recon.get_mut(&id) else {
                continue;
            };
            if now > *until {
                lost.push(id);
            } else if now >= *next {
                retry.push(id);
                *next += RECON_RETRY;
            }
        }
        for id in &lost {
            recon.remove(id);
        }
    }
    for id in retry {
        if !st.pending.contains_key(&id) && !ctx.peers.lock().unwrap().contains_key(&id) {
            net::Net::dial(&ctx.net, id, "J1".into(), my_name(ctx));
            st.pending
                .insert(id, (None, Instant::now() + DIAL_TIMEOUT, 1));
        }
    }
    for id in &lost {
        let who = name_for(ctx, id);
        notify(ctx, &format!("Se perdió la conexión con {who}."));
    }
    // Caducidad de la sonda «¿quién está?» (5 s sin respuesta = no conectado)
    if !st.probe_pending.is_empty() {
        let dead: Vec<EndpointId> = st
            .probe_pending
            .iter()
            .filter(|(_, t0)| t0.elapsed() > PROBE_TIMEOUT)
            .map(|(id, _)| *id)
            .collect();
        for id in dead {
            probe_done(ctx, st, &id, false, 0);
        }
    }
    // Caducidad del aviso de 2ª llamada (30 s)
    if let Some((id, conn, ..)) = st
        .waiting_in
        .take_if(|(_, _, _, _, started)| now.duration_since(*started) > WAITING_TIMEOUT)
    {
        reply_and_close(conn, b"B1");
        ui(ctx, UiEvent::WaitingIn(false, String::new()));
        notify(ctx, &format!("Llamada perdida de {}.", name_for(ctx, &id)));
    }
    // Timbre que nadie coge
    if let Some((id, conn, _, _, started)) = &st.ringing {
        if now.duration_since(*started) > RING_TIMEOUT {
            close_conn(conn);
            let who = name_for(ctx, id);
            st.ringing = None;
            st.phase = Phase::Idle;
            ctx.ctl.ringing.store(false, Ordering::Relaxed);
            ctx.ctl.wake_ctl();
            ctx.snd.ring_off();
            ui(ctx, UiEvent::Incoming(false, String::new(), 0));
            notify(ctx, &format!("Llamada perdida de {who}."));
        }
    }
    // Caducidad de peticiones de sala pendientes
    let expired_reqs: Vec<EndpointId> = st
        .room_reqs
        .iter()
        .filter(|(_, (_, _, _, deadline))| now > *deadline)
        .map(|(id, _)| *id)
        .collect();
    if !expired_reqs.is_empty() {
        for id in expired_reqs {
            if let Some((conn, ..)) = st.room_reqs.remove(&id) {
                reply_and_close(conn, b"W3");
            }
        }
        emit_room_reqs(ctx, st);
    }
    // Ventana de gracia si el anfitrión se cayó
    if st.host_grace_until.is_some_and(|u| now > u) {
        st.host_grace_until = None;
        st.room_host = None;
        emit_room_info(ctx, st);
        notify(
            ctx,
            "El anfitrión no volvió; la sala sigue como llamada normal.",
        );
    }
    // Fin de llamada si no queda nadie (si soy anfitrión de una sala, espero invitados)
    if st.phase == Phase::Calling && st.pending.is_empty() && ctx.peers.lock().unwrap().is_empty() {
        end_call(ctx, st, "Nadie contestó.");
    }
    let hosting_empty_room = st.room_host == Some(ctx.net.me);
    if st.phase == Phase::Active
        && !hosting_empty_room
        && ctx.peers.lock().unwrap().is_empty()
        && ctx.recon.lock().unwrap().is_empty()
        && st.pending.is_empty()
    {
        end_call(ctx, st, "Llamada terminada.");
    }
    if st.dirty {
        st.dirty = false;
        let s = ctx.store.lock().unwrap();
        if let Err(e) = s.save() {
            log::error(&format!("no se pudo guardar: {e:#}"));
        }
    }
}

/// Guarda un informe .txt (sin claves ni IPs) para pasarlo a una IA.
fn save_report(ctx: &Ctx) {
    let mut r = String::new();
    let now = log::now_secs();
    r.push_str(&format!("WalkieRust {}\n", env!("CARGO_PKG_VERSION")));
    r.push_str(&format!("Fecha (UTC): {}\n", log::stamp_now()));
    let (input, output) = {
        let s = ctx.store.lock().unwrap();
        (
            s.settings
                .input
                .clone()
                .unwrap_or_else(|| "predeterminado".into()),
            s.settings
                .output
                .clone()
                .unwrap_or_else(|| "predeterminado".into()),
        )
    };
    let in_rate = ctx.ctl.in_rate.load(Ordering::Relaxed);
    let out_rate = ctx.ctl.out_rate.load(Ordering::Relaxed);
    let aec = ctx.ctl.aec.load(Ordering::Relaxed);
    let ns_level = ctx.ctl.ns_level.load(Ordering::Relaxed);
    let ns_mix = crate::state::get_f32(&ctx.ctl.ns_mix);
    let mic_gain = crate::state::get_f32(&ctx.ctl.mic_gain);
    let master_vol = crate::state::get_f32(&ctx.ctl.master_vol);
    let dnd = ctx.ctl.dnd.load(Ordering::Relaxed);
    let tail_ms = ctx.ctl.ptt_tail_ms.load(Ordering::Relaxed);
    let enc_us = ctx.ctl.opus_enc_us.load(Ordering::Relaxed);
    let aec_us = ctx.ctl.aec_us.load(Ordering::Relaxed);
    let (ws_mb, priv_mb) = log::process_mem_mb();
    r.push_str(&format!(
        "Autor: Dragon56YT (uso no comercial; ver LICENSE)\nMicrófono: {input} ({in_rate} Hz, ganancia {:.0} %)\nSalida: {output} ({out_rate} Hz, volumen llamada {:.0} %)\nRAM: {ws_mb:.1} MB WS / {priv_mb:.1} MB privada\nCodec: Opus 48 kHz mono 10 ms (48 kbps, FEC+DTX, ~{enc_us} µs/trama)\nDSP sonora (eco={}, ruido={ns_level} mezcla {:.0} %): ~{aec_us} µs/trama\nNo molestar: {}\nCola PTT: {tail_ms} ms\n",
        mic_gain * 100.0,
        master_vol * 100.0,
        ns_mix * 100.0,
        if aec { "ON" } else { "OFF" },
        if dnd { "ON" } else { "OFF" },
    ));
    let mode = ctx.ctl.mode.load(Ordering::Relaxed);
    let mode = match mode {
        1 => "por voz",
        2 => "pulsar para hablar",
        _ => "abierto",
    };
    let thr = crate::state::get_f32(&ctx.ctl.threshold);
    r.push_str(&format!("Modo de micro: {mode}\nUmbral de voz: {thr:.3}\n"));
    r.push_str(&format!(
        "Silenciado: {}\nEnsordecido: {}\n",
        ctx.ctl.mic_muted.load(Ordering::Relaxed),
        ctx.ctl.deafened.load(Ordering::Relaxed)
    ));
    // IDs cortos y tipo de ruta (sin IPs)
    let peers: Vec<String> = ctx
        .peers
        .lock()
        .unwrap()
        .iter()
        .map(|(id, p)| {
            let short: String = id.to_string().chars().take(8).collect();
            let buffer = p.jitter.target * 10;
            let route = net::peer_route(&p.conn);
            format!(
                "  {} ({short}): ruta {route}, ping {:.0} ms, buffer {buffer} ms, cortes {}, plc {}, volumen {:.2}, nivel {:.3}",
                p.name, p.ping, p.jitter.cuts, p.jitter.plc_frames, p.volume, p.level
            )
        })
        .collect();
    r.push_str(&format!("En llamada: {} personas\n", peers.len()));
    r.push_str("Participantes:\n");
    for line in peers {
        r.push_str(&line);
        r.push('\n');
    }
    r.push_str("\n--- Últimas líneas del registro (sin claves ni IPs) ---\n");
    r.push_str(&log::tail(60));
    let dir = downloads_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("WalkieRust_informe_{}.txt", log::ymd_hms(now)));
    match std::fs::write(&path, &r) {
        Ok(()) => notify(
            ctx,
            &format!("Informe guardado en Descargas: {}", path.display()),
        ),
        Err(e) => {
            log::error(&format!("no pude guardar informe: {e}"));
            notify(ctx, &format!("No pude guardar el informe: {e}"));
        }
    }
}

fn export_backup(ctx: &Ctx) {
    let key = match crate::friends::load_key() {
        Ok(k) => k,
        Err(e) => {
            notify(ctx, &format!("No pude leer tu identidad: {e}"));
            return;
        }
    };
    let dir = downloads_dir();
    let path = dir.join(format!(
        "WalkieRust_backup_SECRETO_{}.json",
        log::ymd_hms(log::now_secs())
    ));
    let res = ctx.store.lock().unwrap().export_backup_to(&path, &key);
    match res {
        Ok(()) => notify(
            ctx,
            "Copia guardada en Descargas. ¡ES SECRETA! No la compartas con nadie.",
        ),
        Err(e) => {
            log::error(&format!("export_backup fallo: {e}"));
            notify(ctx, &format!("No pude exportar la copia: {e}"));
        }
    }
}

fn import_backup(ctx: &Ctx) {
    let dir = downloads_dir();
    let latest = std::fs::read_dir(&dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("WalkieRust_backup_") && n.ends_with(".json"))
        })
        .max();
    let Some(path) = latest else {
        notify(
            ctx,
            "No hay ningún archivo WalkieRust_backup_*.json en Descargas.",
        );
        return;
    };
    match Store::import_backup_from(&path, &crate::friends::data_dir()) {
        Ok((new_store, _)) => {
            *ctx.store.lock().unwrap() = new_store;
            ui(ctx, UiEvent::Friends);
            ui(ctx, UiEvent::Groups);
            notify(
                ctx,
                "Copia restaurada (se guardó .bak previo). Reinicia la app para aplicar tu identidad.",
            );
        }
        Err(e) => notify(ctx, &format!("No pude importar la copia: {e}")),
    }
}

// ---- Beta 6 QoL: sonda «¿quién está?», presets y restablecer por categorías ----

/// Sonda «¿quién está?»: marca a TODOS los amigos y mide quién contesta P2.
/// Manual, con tope de 5 s por persona: 0 sondeos periódicos en reposo.
fn probe_all(ctx: &Ctx, st: &mut State) {
    if st.phase == Phase::Ringing {
        notify(ctx, "Contesta o rechaza la llamada que te llega.");
        return;
    }
    let ids: Vec<EndpointId> = {
        let s = ctx.store.lock().unwrap();
        s.friends.iter().filter_map(|f| f.id.parse().ok()).collect()
    };
    if ids.is_empty() {
        notify(ctx, "Añade primero amigos para sondear.");
        return;
    }
    ui(ctx, UiEvent::Probing(true));
    notify(ctx, "Sondando quién está…");
    for id in ids {
        st.probe_pending.insert(id, Instant::now());
        net::Net::dial(&ctx.net, id, "P1".into(), my_name(ctx));
    }
}

/// Anota el resultado de una sonda (conectado sí/no + rtt) y avisa al terminar.
fn probe_done(ctx: &Ctx, st: &mut State, id: &EndpointId, online: bool, rtt_ms: u16) {
    st.probe_pending.remove(id);
    {
        let mut p = ctx.probes.lock().unwrap();
        p.insert(
            id.to_string(),
            ProbeInfo {
                online,
                rtt_ms,
                at: log::now_secs(),
            },
        );
    }
    if st.probe_pending.is_empty() {
        ui(ctx, UiEvent::Probing(false));
        let n = ctx
            .probes
            .lock()
            .unwrap()
            .values()
            .filter(|i| i.online)
            .count();
        notify(ctx, &format!("Sonda terminada: {n} en línea."));
    }
    ui(ctx, UiEvent::Friends);
}

/// Presets incorporados (además de los que guarda el usuario).
fn builtin_preset(name: &str) -> Option<NamedPreset> {
    let p =
        |mic_mode, threshold, ns_level, ns_mix, aec, mic_gain, master_vol, sounds, auto_level| {
            NamedPreset {
                name: String::new(),
                mic_mode,
                threshold,
                ns_level,
                ns_mix,
                aec,
                mic_gain,
                master_vol,
                sounds,
                auto_level,
            }
        };
    match name {
        // juego: PTT + ruido medio y nada más molesto
        "Juego" => Some(p(2, 0.35, 2, 1.0, false, 1.0, 1.0, 0.6, true)),
        // charla: por voz + eco (altavoces) + ruido suave
        "Charla" => Some(p(1, 0.4, 1, 0.6, true, 1.0, 1.0, 0.8, true)),
        // noche: todo más flojo y avisos casi mudos
        "Noche" => Some(p(1, 0.3, 1, 0.7, false, 1.2, 0.6, 0.25, true)),
        _ => None,
    }
}

/// Aplica un preset (incorporado o propio) en caliente y refresca la interfaz.
fn apply_preset(ctx: &Ctx, st: &mut State, name: &str) {
    let Some(p) = builtin_preset(name).or_else(|| {
        ctx.store
            .lock()
            .unwrap()
            .settings
            .presets
            .iter()
            .find(|p| p.name == name)
            .cloned()
    }) else {
        notify(ctx, "Ese preset no existe.");
        return;
    };
    ctx.ctl.mode.store(p.mic_mode.min(2), Ordering::Relaxed);
    set_f32(&ctx.ctl.threshold, p.threshold * p.threshold * 0.25);
    ctx.ctl.ns_level.store(p.ns_level.min(3), Ordering::Relaxed);
    set_f32(&ctx.ctl.ns_mix, p.ns_mix.clamp(0.0, 1.0));
    ctx.ctl.aec.store(p.aec, Ordering::Relaxed);
    set_f32(&ctx.ctl.mic_gain, p.mic_gain.clamp(0.0, 2.0));
    set_f32(&ctx.ctl.master_vol, p.master_vol.clamp(0.0, 2.0));
    set_f32(&ctx.ctl.sounds, p.sounds.clamp(0.0, 1.0));
    ctx.ctl.auto_level.store(p.auto_level, Ordering::Relaxed);
    {
        let mut s = ctx.store.lock().unwrap();
        s.settings.mic_mode = p.mic_mode.min(2);
        s.settings.threshold = p.threshold;
        s.settings.ns_level = p.ns_level.min(3);
        s.settings.ns_mix = p.ns_mix.clamp(0.0, 1.0);
        s.settings.aec = p.aec;
        s.settings.mic_gain = p.mic_gain.clamp(0.0, 2.0);
        s.settings.master_vol = p.master_vol.clamp(0.0, 2.0);
        s.settings.sounds = p.sounds.clamp(0.0, 1.0);
        s.settings.auto_level = p.auto_level;
    }
    st.dirty = true;
    ui(ctx, UiEvent::SettingsReset);
    notify(ctx, &format!("Preset «{name}» aplicado."));
}

/// Restablece SOLO una categoría: 0 = audio, 1 = atajos, 2 = comportamiento/overlay.
fn reset_category(ctx: &Ctx, st: &mut State, cat: u8) {
    let def = crate::friends::Stored::default();
    match cat {
        0 => {
            ctx.ctl.mode.store(def.mic_mode, Ordering::Relaxed);
            set_f32(&ctx.ctl.threshold, def.threshold * def.threshold * 0.25);
            ctx.ctl.ns_level.store(def.ns_level, Ordering::Relaxed);
            set_f32(&ctx.ctl.ns_mix, def.ns_mix);
            ctx.ctl.aec.store(def.aec, Ordering::Relaxed);
            set_f32(&ctx.ctl.mic_gain, def.mic_gain);
            set_f32(&ctx.ctl.master_vol, def.master_vol);
            set_f32(&ctx.ctl.sounds, def.sounds);
            ctx.ctl.auto_level.store(def.auto_level, Ordering::Relaxed);
            ctx.ctl
                .ptt_tail_ms
                .store(def.ptt_tail_ms, Ordering::Relaxed);
            ctx.ctl.side.store(def.side, Ordering::Relaxed);
            set_f32(&ctx.ctl.side_vol, def.side_vol);
            ctx.ctl
                .side_call_only
                .store(def.side_call_only, Ordering::Relaxed);
            set_f32(&ctx.ctl.desk_vol, def.desk_vol);
            ctx.ctl.desk_muted.store(def.desk_muted, Ordering::Relaxed);
            let mut s = ctx.store.lock().unwrap();
            s.settings.mic_mode = def.mic_mode;
            s.settings.threshold = def.threshold;
            s.settings.ns_level = def.ns_level;
            s.settings.ns_mix = def.ns_mix;
            s.settings.aec = def.aec;
            s.settings.mic_gain = def.mic_gain;
            s.settings.master_vol = def.master_vol;
            s.settings.sounds = def.sounds;
            s.settings.auto_level = def.auto_level;
            s.settings.ptt_tail_ms = def.ptt_tail_ms;
            s.settings.side = def.side;
            s.settings.side_vol = def.side_vol;
            s.settings.side_call_only = def.side_call_only;
            s.settings.desk_vol = def.desk_vol;
            s.settings.desk_muted = def.desk_muted;
            notify(ctx, "Ajustes de audio restablecidos.");
        }
        1 => {
            for i in 0..3usize {
                let _ = ctx.hot.send(crate::hotkeys::HotCmd::Clear(i));
            }
            ctx.ctl.ptt.store(false, Ordering::Relaxed);
            let mut s = ctx.store.lock().unwrap();
            s.settings.ptt_key = String::new();
            s.settings.mute_key = String::new();
            s.settings.deafen_key = String::new();
            s.settings.ptt_toggle = false;
            notify(ctx, "Atajos borrados (captura de nuevo los que quieras).");
        }
        _ => {
            ctx.ctl
                .overlay_enabled
                .store(def.overlay_enabled, Ordering::Relaxed);
            ctx.ctl
                .prevent_sleep
                .store(def.prevent_sleep, Ordering::Relaxed);
            ctx.ctl
                .join_leave_sounds
                .store(def.join_leave_sounds, Ordering::Relaxed);
            ctx.ctl
                .mute_notes_in_call
                .store(def.mute_notes_in_call, Ordering::Relaxed);
            {
                let mut s = ctx.store.lock().unwrap();
                s.settings.overlay_enabled = def.overlay_enabled;
                s.settings.close_to_tray = def.close_to_tray;
                s.settings.prevent_sleep = def.prevent_sleep;
                s.settings.remember_mute = def.remember_mute;
                s.settings.confirm_leave = def.confirm_leave;
                s.settings.join_leave_sounds = def.join_leave_sounds;
                s.settings.mute_notes_in_call = def.mute_notes_in_call;
                s.settings.show_tooltips = def.show_tooltips;
                s.settings.max_file_mb = def.max_file_mb;
                s.settings.ov_corner = def.ov_corner;
                s.settings.ov_alpha = def.ov_alpha;
                s.settings.ov_scale = def.ov_scale;
                s.settings.ov_monitor = def.ov_monitor;
                s.settings.ov_show_ping = def.ov_show_ping;
                s.settings.ov_show_names = def.ov_show_names;
                s.settings.ov_autohide = def.ov_autohide;
            }
            crate::overlay::update(crate::overlay::OverlayState::default());
            notify(ctx, "Comportamiento y overlay restablecidos.");
        }
    }
    st.dirty = true;
    ui(ctx, UiEvent::SettingsReset);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioPkt;
    use crate::protocol::{encode_opus_into, AUDIO_FRAME_SAMPLES, AUDIO_PACKET_MAX};
    use iroh::SecretKey;
    use rusty_opus::{Application, OpusEncoder};
    use tokio::sync::mpsc::unbounded_channel;

    #[test]
    fn recon_fallo_repetido_no_alarga_la_ventana() {
        // Regresión C-2 (bug-hunt beta7): cada fallo de reintento reiniciaba el
        // plazo de 30 s → reconexión infinita, avisos repetidos y llamada que
        // nunca terminaba. La ventana debe caducar en su fecha ORIGINAL.
        let mut m: HashMap<EndpointId, (Instant, Instant)> = HashMap::new();
        let id = SecretKey::generate().public();
        let t0 = Instant::now();
        assert!(recon_open_map(&mut m, id, t0), "la primera vez es nueva");
        let end0 = m[&id].1;
        assert!(end0 > t0, "la ventana está abierta en el futuro");

        // el reintento falla 10 s después: el plazo NO se alarga
        let t1 = t0 + Duration::from_secs(10);
        assert!(!recon_open_map(&mut m, id, t1), "no es nueva");
        assert_eq!(m[&id].1, end0, "el fin de la ventana se conserva");
        // el reintento se puede reintentar (next disponible ya)
        assert!(m[&id].0 <= t1);

        // y otro fallo justo antes de caducar tampoco la alarga
        let t2 = end0 - Duration::from_millis(200);
        assert!(!recon_open_map(&mut m, id, t2));
        assert_eq!(m[&id].1, end0);

        // tras caducar (simulada por el tick que la borra), una nueva
        // desconexión abre una ventana NUEVA con su propio plazo
        m.remove(&id);
        let t3 = end0 + Duration::from_secs(1);
        assert!(recon_open_map(&mut m, id, t3));
        assert!(m[&id].1 > end0);
    }

    #[test]
    fn full_call_accept_bidirectional_opus_and_clean_hangup() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();

            let make_node = |key: SecretKey, friend_id: EndpointId, friend_name: &str| {
                let mut store = Store::default();
                store.friends.push(Friend {
                    id: friend_id.to_string(),
                    name: friend_name.into(),
                    volume: 1.0,
                    muted: false,
                    fav: false,
                    last_seen: 0,
                    selected: true,
                });
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx, probes)
            };

            let a = make_node(ka, idb, "B");
            let b = make_node(kb, ida, "A");

            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();

            let (vtx_a, vrx_a) = std::sync::mpsc::channel();
            let (vtx_b, vrx_b) = std::sync::mpsc::channel();
            let peers_av = a.2.clone();
            let ctl_av = a.4.clone();
            std::thread::spawn(move || net::voice_thread(peers_av, ctl_av, vrx_a));
            let peers_bv = b.2.clone();
            let ctl_bv = b.4.clone();
            std::thread::spawn(move || net::voice_thread(peers_bv, ctl_bv, vrx_b));

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6,
                peers: a.2.clone(),
                recon: a.3.clone(),
                probes: a.11.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6,
                peers: b.2.clone(),
                recon: b.3.clone(),
                probes: b.11.clone(),
                store: b.1,
                ctl: b.4.clone(),
                snd: b.5,
                hot: b.10,
                shutdown_done: None,
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;

            // A llama a B
            a.8.send(Action::CallSelection).unwrap();

            // Esperar a que le suene a B
            let mut ringing = false;
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Incoming(true, _, _)) = b.7.recv_timeout(Duration::from_millis(100)) {
                    ringing = true;
                    break;
                }
            }
            assert!(ringing, "B debe recibir la llamada entrante");

            // B acepta -> DEBE entrar tanto B como A en `peers`!
            b.8.send(Action::Accept).unwrap();

            let mut both_joined = false;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if a.2.lock().unwrap().contains_key(&idb) && b.2.lock().unwrap().contains_key(&ida) {
                    both_joined = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(
                both_joined,
                "AMBOS (A y B) deben entrar en la llamada tras aceptar (A={}, B={})",
                a.2.lock().unwrap().len(),
                b.2.lock().unwrap().len()
            );

            // Enviar audio real Opus 48 kHz en AMBOS sentidos
            let mut enc_a = OpusEncoder::new(48_000, 1, Application::Voip).unwrap();
            let mut enc_b = OpusEncoder::new(48_000, 1, Application::Voip).unwrap();
            let mut pcm = [0.0f32; AUDIO_FRAME_SAMPLES];
            let mut opus_out = [0u8; AUDIO_PACKET_MAX];
            let mut pkt_buf = [0u8; AUDIO_PACKET_MAX];
            for seq in 0u32..15 {
                for (i, s) in pcm.iter_mut().enumerate() {
                    *s = ((seq as usize * AUDIO_FRAME_SAMPLES + i) as f32
                        * 440.0
                        * std::f32::consts::TAU
                        / 48_000.0)
                        .sin()
                        * 0.3;
                }
                let na = enc_a.encode(&pcm, AUDIO_FRAME_SAMPLES, &mut opus_out).unwrap();
                let la = encode_opus_into(&mut pkt_buf, seq, &opus_out[..na]);
                vtx_a.send(AudioPkt::Frame { buf: pkt_buf, len: la }).unwrap();

                let nb = enc_b.encode(&pcm, AUDIO_FRAME_SAMPLES, &mut opus_out).unwrap();
                let lb = encode_opus_into(&mut pkt_buf, seq, &opus_out[..nb]);
                vtx_b.send(AudioPkt::Frame { buf: pkt_buf, len: lb }).unwrap();

                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;

            // Verificar recepción bidireccional Y decodificación real de audio no silencioso
            let (rx_a_got, energy_a) = {
                let mut g = a.2.lock().unwrap();
                let p = g.get_mut(&idb).unwrap();
                let mut e = 0.0f32;
                for _ in 0..AUDIO_FRAME_SAMPLES * 4 {
                    let s = p.jitter.pop();
                    e += s * s;
                }
                (p.rx_frames, e)
            };
            let (rx_b_got, energy_b) = {
                let mut g = b.2.lock().unwrap();
                let p = g.get_mut(&ida).unwrap();
                let mut e = 0.0f32;
                for _ in 0..AUDIO_FRAME_SAMPLES * 4 {
                    let s = p.jitter.pop();
                    e += s * s;
                }
                (p.rx_frames, e)
            };
            eprintln!("E2E: rx_a={rx_a_got} energy_a={energy_a:.2} rx_b={rx_b_got} energy_b={energy_b:.2}");
            assert!(rx_a_got >= 10, "A debe recibir voz de B (got {rx_a_got})");
            assert!(rx_b_got >= 10, "B debe recibir voz de A (got {rx_b_got})");
            assert!(energy_a > 0.5, "A debe decodificar audio real (energy {energy_a})");
            assert!(energy_b > 0.5, "B debe decodificar audio real (energy {energy_b})");

            // B cuelga limpio -> A debe salir SIN entrar en reconexión
            b.8.send(Action::Hangup).unwrap();
            tokio::time::sleep(Duration::from_millis(400)).await;
            assert!(a.2.lock().unwrap().is_empty(), "A debe quedarse sin peers tras Q1");
            assert!(a.3.lock().unwrap().is_empty(), "A NO debe entrar en reconexión tras colgar limpio");
        });
    }

    #[test]
    fn shutdown_sends_clean_bye_without_reconnect() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();

            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let make_node = |key: SecretKey, friend_id: EndpointId, friend_name: &str| {
                let mut store = Store::default();
                store.friends.push(Friend {
                    id: friend_id.to_string(),
                    name: friend_name.into(),
                    volume: 1.0,
                    muted: false,
                    fav: false,
                    last_seen: 0,
                    selected: true,
                });
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (
                    key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx,
                    probes,
                )
            };

            let a = make_node(ka, idb, "B");
            let b = make_node(kb, ida, "A");
            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6,
                peers: a.2.clone(),
                recon: a.3.clone(),
                probes: a.11.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6,
                peers: b.2.clone(),
                recon: b.3.clone(),
                probes: b.11.clone(),
                store: b.1,
                ctl: b.4.clone(),
                snd: b.5,
                hot: b.10,
                shutdown_done: Some(done_tx),
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;
            a.8.send(Action::CallSelection).unwrap();

            let mut ringing = false;
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Incoming(true, _, _)) =
                    b.7.recv_timeout(Duration::from_millis(100))
                {
                    ringing = true;
                    break;
                }
            }
            assert!(ringing);
            b.8.send(Action::Accept).unwrap();

            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if a.2.lock().unwrap().contains_key(&idb) && b.2.lock().unwrap().contains_key(&ida)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }

            // Cerrar la app B -> envía Q1 y notifica `shutdown_done`
            b.8.send(Action::Shutdown).unwrap();
            assert!(
                done_rx.recv_timeout(Duration::from_secs(2)).is_ok(),
                "shutdown debe terminar rápido"
            );
            tokio::time::sleep(Duration::from_millis(400)).await;
            assert!(a.2.lock().unwrap().is_empty(), "A debe colgar al cerrar B");
            assert!(
                a.3.lock().unwrap().is_empty(),
                "A NO debe entrar en reconexión al cerrar B"
            );
        });
    }

    #[test]
    fn three_peer_mid_call_invite_forms_full_mesh_even_without_mutual_friends() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let kc = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();
            let idc = kc.public();

            // A es amigo de B y de C, pero B y C NO se tienen agregados entre sí.
            let make_node = |key: SecretKey, friends: Vec<(EndpointId, &str, bool)>| {
                let mut store = Store::default();
                for (fid, name, sel) in friends {
                    store.friends.push(Friend {
                        id: fid.to_string(),
                        name: name.into(),
                        volume: 1.0,
                        muted: false,
                        fav: false,
                        last_seen: 0,
                        selected: sel,
                    });
                }
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (
                    key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx,
                    probes,
                )
            };

            let a = make_node(ka, vec![(idb, "B", true), (idc, "C", false)]);
            let b = make_node(kb, vec![(ida, "A", false)]);
            let c = make_node(kc, vec![(ida, "A", false)]);

            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();
            let (net_c, rx_c) = Net::start(c.0, c.2.clone()).await.unwrap();

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6,
                peers: a.2.clone(),
                recon: a.3.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                probes: a.11.clone(),
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6,
                peers: b.2.clone(),
                recon: b.3.clone(),
                store: b.1,
                ctl: b.4.clone(),
                snd: b.5,
                probes: b.11.clone(),
                hot: b.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_c,
                net_rx: rx_c,
                action_rx: c.9,
                ui: c.6,
                peers: c.2.clone(),
                recon: c.3.clone(),
                store: c.1,
                ctl: c.4.clone(),
                snd: c.5,
                probes: c.11.clone(),
                hot: c.10,
                shutdown_done: None,
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;

            // Paso 1: A llama a B y B acepta
            a.8.send(Action::CallSelection).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Incoming(true, _, _)) =
                    b.7.recv_timeout(Duration::from_millis(100))
                {
                    break;
                }
            }
            b.8.send(Action::Accept).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if a.2.lock().unwrap().contains_key(&idb) && b.2.lock().unwrap().contains_key(&ida)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(a.2.lock().unwrap().contains_key(&idb));
            assert!(b.2.lock().unwrap().contains_key(&ida));

            // Paso 2: en plena llamada, A selecciona también a C (deselecciona B, selecciona C) e invita
            a.8.send(Action::SelectFriend(0)).unwrap();
            a.8.send(Action::SelectFriend(1)).unwrap();
            a.8.send(Action::CallSelection).unwrap();

            let mut c_ringing = false;
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Incoming(true, _, _)) =
                    c.7.recv_timeout(Duration::from_millis(100))
                {
                    c_ringing = true;
                    break;
                }
            }
            assert!(
                c_ringing,
                "C debe recibir la invitación en mitad de llamada"
            );
            c.8.send(Action::Accept).unwrap();

            let mut full_mesh = false;
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                let done = {
                    let ag = a.2.lock().unwrap();
                    let bg = b.2.lock().unwrap();
                    let cg = c.2.lock().unwrap();
                    ag.len() == 2 && bg.len() == 2 && cg.len() == 2
                };
                if done {
                    full_mesh = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(
                full_mesh,
                "malla completa de 3 requerida (A={}, B={}, C={})",
                a.2.lock().unwrap().len(),
                b.2.lock().unwrap().len(),
                c.2.lock().unwrap().len()
            );

            // Un mensaje de chat de un desconocido debe ignorarse; de B sí llega a C
            b.8.send(Action::SendChat("hola C".into())).unwrap();
            let mut got_chat = false;
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Chat {
                    text, mine: false, ..
                }) = c.7.recv_timeout(Duration::from_millis(100))
                {
                    if text == "hola C" {
                        got_chat = true;
                        break;
                    }
                }
            }
            assert!(
                got_chat,
                "C debe recibir el chat de B dentro de la malla de 3"
            );
        });
    }

    #[test]
    fn reject_delivers_reply_and_stranger_chat_is_ignored() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let kc = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();

            let make_node = |key: SecretKey, friend: Option<(EndpointId, &str)>| {
                let mut store = Store::default();
                if let Some((fid, name)) = friend {
                    store.friends.push(Friend {
                        id: fid.to_string(),
                        name: name.into(),
                        volume: 1.0,
                        muted: false,
                        fav: false,
                        last_seen: 0,
                        selected: true,
                    });
                }
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (
                    key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx,
                    probes,
                )
            };

            let a = make_node(ka, Some((idb, "B")));
            let b = make_node(kb, Some((ida, "A")));
            let stranger = make_node(kc, None);

            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();
            let (net_s, _rx_s) = Net::start(stranger.0, stranger.2.clone()).await.unwrap();

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6,
                peers: a.2.clone(),
                recon: a.3.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                probes: a.11.clone(),
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6,
                peers: b.2.clone(),
                recon: b.3.clone(),
                store: b.1,
                ctl: b.4.clone(),
                snd: b.5,
                probes: b.11.clone(),
                hot: b.10,
                shutdown_done: None,
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;

            // Un desconocido intenta inyectar chat -> A debe ignorarlo
            if let Ok(conn) = net_s.endpoint.connect(ida, net::ALPN).await {
                if let Ok(mut s) = conn.open_uni().await {
                    let _ = s.write_all(&net::chat_bytes("spam")).await;
                    let _ = s.finish();
                }
            }

            // A llama a B y B rechaza -> A debe recibir el aviso real de rechazo
            a.8.send(Action::CallSelection).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Incoming(true, _, _)) =
                    b.7.recv_timeout(Duration::from_millis(100))
                {
                    break;
                }
            }
            b.8.send(Action::Reject).unwrap();

            let mut got_reject = false;
            let mut got_spam = false;
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline {
                match a.7.recv_timeout(Duration::from_millis(100)) {
                    Ok(UiEvent::Note(txt, _)) if txt.contains("rechazado") => got_reject = true,
                    Ok(UiEvent::Chat { text, .. }) if text == "spam" => got_spam = true,
                    _ => {}
                }
                if got_reject {
                    break;
                }
            }
            assert!(!got_spam, "el chat de un desconocido debe ignorarse");
            assert!(got_reject, "A debe recibir el aviso real de rechazo (R1)");
        });
    }

    #[test]
    fn dnd_replies_busy_without_ringing() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();

            let make_node = |key: SecretKey, fid: EndpointId, name: &str, dnd: bool| {
                let mut store = Store::default();
                store.friends.push(Friend {
                    id: fid.to_string(),
                    name: name.into(),
                    volume: 1.0,
                    muted: false,
                    fav: false,
                    last_seen: 0,
                    selected: true,
                });
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                ctl.dnd.store(dnd, Ordering::Relaxed);
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (
                    key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx,
                    probes,
                )
            };

            let a = make_node(ka, idb, "B", false);
            let b = make_node(kb, ida, "A", true);
            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6,
                peers: a.2.clone(),
                recon: a.3.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                probes: a.11.clone(),
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6,
                peers: b.2.clone(),
                recon: b.3.clone(),
                store: b.1,
                ctl: b.4.clone(),
                snd: b.5,
                probes: b.11.clone(),
                hot: b.10,
                shutdown_done: None,
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;
            a.8.send(Action::CallSelection).unwrap();

            let mut got_busy = false;
            let mut b_rang = false;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Note(txt, _)) = a.7.recv_timeout(Duration::from_millis(100)) {
                    if txt.contains("ocupado") {
                        got_busy = true;
                        break;
                    }
                }
                if let Ok(UiEvent::Incoming(true, _, _)) = b.7.try_recv() {
                    b_rang = true;
                }
            }
            assert!(!b_rang, "con No molestar activo, B no debe sonar");
            assert!(
                got_busy,
                "A debe recibir respuesta ocupado (B1) cuando B tiene DND"
            );
        });
    }

    #[test]
    fn room_invite_approve_wrong_secret_lock_kick_and_host_transfer() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let kc = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();
            let idc = kc.public();

            let make_node = |key: SecretKey, my_name: &str| {
                let mut store = Store::default();
                store.settings.my_name = my_name.into();
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (
                    key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx,
                    probes,
                )
            };

            let a = make_node(ka, "HostA");
            let b = make_node(kb, "GuestB");
            let c = make_node(kc, "GuestC");

            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();
            let (net_c, rx_c) = Net::start(c.0, c.2.clone()).await.unwrap();

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6,
                peers: a.2.clone(),
                recon: a.3.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                probes: a.11.clone(),
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6,
                peers: b.2.clone(),
                recon: b.3.clone(),
                store: b.1,
                ctl: b.4.clone(),
                snd: b.5,
                probes: b.11.clone(),
                hot: b.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_c,
                net_rx: rx_c,
                action_rx: c.9,
                ui: c.6,
                peers: c.2.clone(),
                recon: c.3.clone(),
                store: c.1,
                ctl: c.4.clone(),
                snd: c.5,
                probes: c.11.clone(),
                hot: c.10,
                shutdown_done: None,
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;

            // A crea una sala y obtiene el ticket walkie://...
            a.8.send(Action::CreateRoom).unwrap();
            let mut ticket = String::new();
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if let Ok(UiEvent::RoomInfo {
                    active: true,
                    is_host: true,
                    code,
                    ..
                }) = a.7.recv_timeout(Duration::from_millis(100))
                {
                    ticket = code;
                    break;
                }
            }
            assert!(
                ticket.starts_with("walkie://"),
                "debe emitir ticket de sala"
            );

            // C intenta entrar con secreto falso -> debe ser rechazado (W3)
            let fake_ticket = protocol::format_room_ticket(&ida, &[0xFFu8; 16]);
            c.8.send(Action::JoinRoom(fake_ticket)).unwrap();
            let mut c_denied = false;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Note(txt, _)) = c.7.recv_timeout(Duration::from_millis(100)) {
                    if txt.contains("cerrada") || txt.contains("no válido") {
                        c_denied = true;
                        break;
                    }
                }
            }
            assert!(c_denied, "C con secreto falso debe ser rechazado con W3");

            // B solicita entrada con ticket válido -> A lo aprueba
            b.8.send(Action::JoinRoom(ticket.clone())).unwrap();
            let mut a_saw_req = false;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(UiEvent::RoomReqs(list)) = a.7.recv_timeout(Duration::from_millis(100)) {
                    if list
                        .iter()
                        .any(|(id, name)| id == &idb.to_string() && name == "GuestB")
                    {
                        a_saw_req = true;
                        break;
                    }
                }
            }
            assert!(a_saw_req, "A debe ver la solicitud de entrada de GuestB");
            a.8.send(Action::ApproveRoomReq(idb)).unwrap();

            let deadline = Instant::now() + Duration::from_secs(5);
            let mut both_in = false;
            while Instant::now() < deadline {
                if a.2.lock().unwrap().contains_key(&idb) && b.2.lock().unwrap().contains_key(&ida)
                {
                    both_in = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(both_in, "A y B deben quedar conectados en la sala");

            // A bloquea la sala -> C con ticket válido también recibe rechazo (W3)
            a.8.send(Action::ToggleRoomLock).unwrap();
            tokio::time::sleep(Duration::from_millis(1000)).await;
            c.8.send(Action::JoinRoom(ticket)).unwrap();
            let mut c_locked = false;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Note(txt, _)) = c.7.recv_timeout(Duration::from_millis(100)) {
                    if txt.contains("cerrada") {
                        c_locked = true;
                        break;
                    }
                }
            }
            assert!(c_locked, "con sala bloqueada C debe ser rechazado");

            // A transfiere el anfitrión a B -> B pasa a ser host con nuevo ticket
            a.8.send(Action::TransferHost(idb)).unwrap();
            let mut b_is_host = false;
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline {
                if let Ok(UiEvent::RoomInfo {
                    is_host: true,
                    code,
                    ..
                }) = b.7.recv_timeout(Duration::from_millis(100))
                {
                    if code.starts_with("walkie://") {
                        b_is_host = true;
                        break;
                    }
                }
            }
            assert!(
                b_is_host,
                "B debe recibir el rol de anfitrión con nuevo código"
            );

            // Ahora B (nuevo anfitrión) expulsa a A -> A sale SIN reconexión
            b.8.send(Action::KickPeer(ida)).unwrap();
            let mut a_kicked = false;
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Note(txt, _)) = a.7.recv_timeout(Duration::from_millis(100)) {
                    if txt.contains("expulsado") {
                        a_kicked = true;
                        break;
                    }
                }
            }
            assert!(a_kicked, "A debe recibir expulsión K1 del nuevo anfitrión");
            assert!(a.2.lock().unwrap().is_empty());
            assert!(
                a.3.lock().unwrap().is_empty(),
                "expulsado NO debe reconectar"
            );
            let _ = idc;
        });
    }

    #[test]
    fn mutual_friend_request_in_call_adds_both() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();

            let make_node = |key: SecretKey, my_name: &str| {
                let mut store = Store::default();
                store.settings.my_name = my_name.into();
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (
                    key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx,
                    probes,
                )
            };

            let a = make_node(ka, "Dragon");
            let b = make_node(kb, "AmigoB");
            let store_a = a.1.clone();
            let store_b = b.1.clone();

            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6,
                peers: a.2.clone(),
                recon: a.3.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                probes: a.11.clone(),
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6,
                peers: b.2.clone(),
                recon: b.3.clone(),
                store: b.1,
                ctl: b.4.clone(),
                snd: b.5,
                probes: b.11.clone(),
                hot: b.10,
                shutdown_done: None,
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;

            // A crea sala y B entra con aprobación
            a.8.send(Action::CreateRoom).unwrap();
            let mut ticket = String::new();
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if let Ok(UiEvent::RoomInfo { code, .. }) =
                    a.7.recv_timeout(Duration::from_millis(100))
                {
                    ticket = code;
                    break;
                }
            }
            b.8.send(Action::JoinRoom(ticket)).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(UiEvent::RoomReqs(list)) = a.7.recv_timeout(Duration::from_millis(100)) {
                    if !list.is_empty() {
                        break;
                    }
                }
            }
            a.8.send(Action::ApproveRoomReq(idb)).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if a.2.lock().unwrap().contains_key(&idb) && b.2.lock().unwrap().contains_key(&ida)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }

            // A envía solicitud de amigo a B desde la llamada -> B acepta
            a.8.send(Action::SendFriendReq(idb)).unwrap();
            let mut b_got_req = false;
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline {
                if let Ok(UiEvent::FriendReqs(list)) = b.7.recv_timeout(Duration::from_millis(100))
                {
                    if list
                        .iter()
                        .any(|(id, name)| id == &ida.to_string() && name == "Dragon")
                    {
                        b_got_req = true;
                        break;
                    }
                }
            }
            assert!(b_got_req, "B debe recibir la solicitud F1 de Dragon");

            b.8.send(Action::AcceptFriendReq(ida)).unwrap();
            let mut both_friends = false;
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline {
                let sa = store_a.lock().unwrap().friend(&idb).is_some();
                let sb = store_b.lock().unwrap().friend(&ida).is_some();
                if sa && sb {
                    both_friends = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(
                both_friends,
                "ambos deben quedar guardados como amigos tras F1/F2"
            );
        });
    }

    #[test]
    fn file_transfer_over_iroh_verifies_blake3() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();

            let make_node = |key: SecretKey, fid: EndpointId, name: &str| {
                let mut store = Store::default();
                store.friends.push(Friend {
                    id: fid.to_string(),
                    name: name.into(),
                    volume: 1.0,
                    muted: false,
                    fav: false,
                    last_seen: 0,
                    selected: true,
                });
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (
                    key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx,
                    probes,
                )
            };

            let a = make_node(ka, idb, "B");
            let b = make_node(kb, ida, "A");
            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6.clone(),
                peers: a.2.clone(),
                recon: a.3.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                probes: a.11.clone(),
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6.clone(),
                peers: b.2.clone(),
                recon: b.3.clone(),
                store: b.1,
                ctl: b.4.clone(),
                snd: b.5,
                probes: b.11.clone(),
                hot: b.10,
                shutdown_done: None,
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;
            a.8.send(Action::CallSelection).unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Incoming(true, _, _)) =
                    b.7.recv_timeout(Duration::from_millis(100))
                {
                    break;
                }
            }
            b.8.send(Action::Accept).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if a.2.lock().unwrap().contains_key(&idb) && b.2.lock().unwrap().contains_key(&ida)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }

            // Enviar payload de ~120 KB (> 1 chunk de 64 KB) por stream QUIC prioridad baja
            let payload: Vec<u8> = (0..120_000).map(|i| (i % 251) as u8).collect();
            let conns: Vec<Connection> =
                a.2.lock()
                    .unwrap()
                    .values()
                    .map(|p| p.conn.clone())
                    .collect();
            let cancels: crate::xfer::CancelMap = Arc::new(Mutex::new(HashMap::new()));
            let test_name = format!("prueba_beta3_{}.bin", std::process::id());
            crate::xfer::spawn_send_bytes(
                test_name.clone(),
                "file".into(),
                payload.clone(),
                conns,
                25 * 1024 * 1024,
                a.6.clone(),
                cancels,
            );

            // B debe recibir primero la oferta y aceptarla explícitamente (0.12.6)
            let mut accepted = false;
            let mut received_path = String::new();
            let deadline = Instant::now() + Duration::from_secs(12);
            while Instant::now() < deadline {
                match b.7.recv_timeout(Duration::from_millis(100)) {
                    Ok(UiEvent::IncomingFileOffer {
                        id,
                        name,
                        over_limit,
                        ..
                    }) if name == test_name => {
                        assert!(!over_limit, "120 KB cabe en el límite de 25 MB");
                        b.8.send(Action::RespondFileOffer(id, 0)).unwrap();
                        accepted = true;
                    }
                    Ok(UiEvent::ChatFile {
                        name,
                        path,
                        mine: false,
                        ..
                    }) if name == test_name => {
                        received_path = path;
                        break;
                    }
                    _ => {}
                }
            }
            assert!(accepted, "B debe recibir la oferta antes de descargar");
            assert!(
                !received_path.is_empty(),
                "B debe recibir el archivo con verificación BLAKE3"
            );
            let got = std::fs::read(&received_path).expect("leer archivo recibido");
            assert_eq!(
                got, payload,
                "contenido recibido debe coincidir byte a byte"
            );
            let _ = std::fs::remove_file(&received_path);
        });
    }

    #[test]
    fn file_offer_over_limit_and_reject_writes_nothing() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();

            let make_node = |key: SecretKey, fid: EndpointId, name: &str| {
                let mut store = Store::default();
                store.friends.push(Friend {
                    id: fid.to_string(),
                    name: name.into(),
                    volume: 1.0,
                    muted: false,
                    fav: false,
                    last_seen: 0,
                    selected: true,
                });
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (
                    key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx,
                    probes,
                )
            };

            let a = make_node(ka, idb, "B");
            let b = make_node(kb, ida, "A");
            b.1.lock().unwrap().settings.max_file_mb = 1; // B tiene tope 1 MB
            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6.clone(),
                peers: a.2.clone(),
                recon: a.3.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                probes: a.11.clone(),
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6.clone(),
                peers: b.2.clone(),
                recon: b.3.clone(),
                store: b.1,
                ctl: b.4.clone(),
                snd: b.5,
                probes: b.11.clone(),
                hot: b.10,
                shutdown_done: None,
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;
            a.8.send(Action::CallSelection).unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Incoming(true, _, _)) =
                    b.7.recv_timeout(Duration::from_millis(100))
                {
                    break;
                }
            }
            b.8.send(Action::Accept).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if a.2.lock().unwrap().contains_key(&idb) && b.2.lock().unwrap().contains_key(&ida)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }

            // A envía 1.2 MB (supera el límite de 1 MB de B)
            let payload = vec![0x5Au8; 1_250_000];
            let conns: Vec<Connection> =
                a.2.lock()
                    .unwrap()
                    .values()
                    .map(|p| p.conn.clone())
                    .collect();
            let cancels: crate::xfer::CancelMap = Arc::new(Mutex::new(HashMap::new()));
            let test_name = format!("rechazo_qa_{}.bin", std::process::id());
            crate::xfer::spawn_send_bytes(
                test_name.clone(),
                "file".into(),
                payload,
                conns,
                25 * 1024 * 1024,
                a.6.clone(),
                cancels,
            );

            let mut saw_over_limit = false;
            let mut removed_offer = false;
            let mut saved_file = false;
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                match b.7.recv_timeout(Duration::from_millis(100)) {
                    Ok(UiEvent::IncomingFileOffer {
                        id,
                        name,
                        over_limit,
                        ..
                    }) if name == test_name => {
                        saw_over_limit = over_limit;
                        b.8.send(Action::RespondFileOffer(id, 2)).unwrap(); // Rechazar
                    }
                    Ok(UiEvent::RemoveFileOffer(_)) => {
                        removed_offer = true;
                        break;
                    }
                    Ok(UiEvent::ChatFile {
                        name, mine: false, ..
                    }) if name == test_name => {
                        saved_file = true;
                    }
                    _ => {}
                }
            }
            assert!(
                saw_over_limit,
                "B debe avisar que el archivo supera su límite"
            );
            assert!(removed_offer, "la oferta debe desaparecer al rechazar");
            assert!(!saved_file, "un archivo rechazado NO debe guardarse");
        });
    }

    #[test]
    fn probe_presence_reports_online_and_offline() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let kc_offline = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();
            let idc = kc_offline.public();

            let make_node = |key: SecretKey, friends: Vec<(EndpointId, &str)>| {
                let mut store = Store::default();
                for (fid, name) in friends {
                    store.friends.push(Friend {
                        id: fid.to_string(),
                        name: name.into(),
                        volume: 1.0,
                        muted: false,
                        fav: false,
                        last_seen: 0,
                        selected: false,
                    });
                }
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (
                    key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx,
                    probes,
                )
            };

            let a = make_node(ka, vec![(idb, "B"), (idc, "Offline")]);
            let b = make_node(kb, vec![(ida, "A")]);
            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6,
                peers: a.2.clone(),
                recon: a.3.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                probes: a.11.clone(),
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6,
                peers: b.2.clone(),
                recon: b.3.clone(),
                store: b.1,
                ctl: b.4.clone(),
                snd: b.5,
                probes: b.11.clone(),
                hot: b.10,
                shutdown_done: None,
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;
            a.8.send(Action::ProbePresence).unwrap();

            let deadline = Instant::now() + Duration::from_secs(10);
            let mut b_online = false;
            let mut c_offline_seen = false;
            while Instant::now() < deadline {
                {
                    let p = a.11.lock().unwrap();
                    if p.get(&idb.to_string()).is_some_and(|i| i.online) {
                        b_online = true;
                    }
                    if p.get(&idc.to_string()).is_some_and(|i| !i.online) {
                        c_offline_seen = true;
                    }
                }
                if b_online && c_offline_seen {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(b_online, "B conectado debe responder P2 y salir en línea");
            assert!(c_offline_seen, "C apagado debe marcarse como no conectado");
        });
    }

    #[test]
    fn hold_waiting_call_and_reset_settings_behave_cleanly() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ka = SecretKey::generate();
            let kb = SecretKey::generate();
            let kc = SecretKey::generate();
            let ida = ka.public();
            let idb = kb.public();
            let idc = kc.public();

            let make_node = |key: SecretKey, friends: Vec<(EndpointId, &str, bool)>| {
                let mut store = Store::default();
                for (fid, name, sel) in friends {
                    store.friends.push(Friend {
                        id: fid.to_string(),
                        name: name.into(),
                        volume: 1.0,
                        muted: false,
                        fav: false,
                        last_seen: 0,
                        selected: sel,
                    });
                }
                let store = Arc::new(Mutex::new(store));
                let peers: Peers = Arc::new(Mutex::new(HashMap::new()));
                let recon: Recon = Arc::new(Mutex::new(HashMap::new()));
                let ctl = Arc::new(Ctl::new(0, 0.0, 0.6));
                let snd = Snd::shared();
                let (ui_tx, ui_rx) = std::sync::mpsc::channel();
                let (act_tx, act_rx) = unbounded_channel();
                let (hot_tx, _hot_rx) = std::sync::mpsc::channel();
                let probes: crate::friends::Probes = Arc::new(Mutex::new(HashMap::new()));
                (
                    key, store, peers, recon, ctl, snd, ui_tx, ui_rx, act_tx, act_rx, hot_tx,
                    probes,
                )
            };

            let a = make_node(ka, vec![(idb, "B", true)]);
            let b = make_node(kb, vec![(ida, "A", false), (idc, "C", false)]);
            let c = make_node(kc, vec![(idb, "B", true)]);

            let (net_a, rx_a) = Net::start(a.0, a.2.clone()).await.unwrap();
            let (net_b, rx_b) = Net::start(b.0, b.2.clone()).await.unwrap();
            let (net_c, rx_c) = Net::start(c.0, c.2.clone()).await.unwrap();

            tokio::spawn(run(Ctx {
                net: net_a,
                net_rx: rx_a,
                action_rx: a.9,
                ui: a.6,
                peers: a.2.clone(),
                recon: a.3.clone(),
                store: a.1,
                ctl: a.4.clone(),
                snd: a.5,
                probes: a.11.clone(),
                hot: a.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_b,
                net_rx: rx_b,
                action_rx: b.9,
                ui: b.6,
                peers: b.2.clone(),
                recon: b.3.clone(),
                store: b.1.clone(),
                ctl: b.4.clone(),
                snd: b.5,
                probes: b.11.clone(),
                hot: b.10,
                shutdown_done: None,
            }));
            tokio::spawn(run(Ctx {
                net: net_c,
                net_rx: rx_c,
                action_rx: c.9,
                ui: c.6,
                peers: c.2.clone(),
                recon: c.3.clone(),
                store: c.1,
                ctl: c.4.clone(),
                snd: c.5,
                probes: c.11.clone(),
                hot: c.10,
                shutdown_done: None,
            }));

            tokio::time::sleep(Duration::from_secs(2)).await;
            a.8.send(Action::CallSelection).unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                if let Ok(UiEvent::Incoming(true, _, _)) =
                    b.7.recv_timeout(Duration::from_millis(100))
                {
                    break;
                }
            }
            b.8.send(Action::Accept).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if a.2.lock().unwrap().contains_key(&idb) && b.2.lock().unwrap().contains_key(&ida)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }

            // En espera + PTT toggle abierto
            b.8.send(Action::ToggleHold).unwrap();
            b.8.send(Action::PttDown).unwrap();
            tokio::time::sleep(Duration::from_millis(150)).await;
            assert!(b.4.hold.load(Ordering::Relaxed));
            assert!(b.4.ptt.load(Ordering::Relaxed));

            // C llama a B mientras B está en llamada -> aviso de 2ª llamada
            c.8.send(Action::CallSelection).unwrap();
            let mut saw_waiting = false;
            let deadline = Instant::now() + Duration::from_secs(6);
            while Instant::now() < deadline {
                if let Ok(UiEvent::WaitingIn(true, name)) =
                    b.7.recv_timeout(Duration::from_millis(100))
                {
                    saw_waiting = name == "C";
                    break;
                }
            }
            assert!(saw_waiting, "B debe ver el aviso de 2ª llamada de C");
            b.8.send(Action::RejectWaiting).unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(b.2.lock().unwrap().contains_key(&ida), "A↔B sigue viva");

            // Colgar debe limpiar tanto hold como ptt (0.12.6)
            b.8.send(Action::Hangup).unwrap();
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(!b.4.hold.load(Ordering::Relaxed), "hold debe limpiarse");
            assert!(!b.4.ptt.load(Ordering::Relaxed), "ptt debe limpiarse");

            // Reset de ajustes de audio sincroniza side*, desk* y auto_level (0.12.6)
            b.8.send(Action::SetSide(true)).unwrap();
            b.8.send(Action::SetSideVol(1.8)).unwrap();
            b.8.send(Action::SetDeskMuted(true)).unwrap();
            b.8.send(Action::SetAutoLevel(false)).unwrap();
            tokio::time::sleep(Duration::from_millis(150)).await;
            assert!(b.4.side.load(Ordering::Relaxed));
            b.8.send(Action::ResetSettings).unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(!b.4.side.load(Ordering::Relaxed));
            assert!(!b.4.desk_muted.load(Ordering::Relaxed));
            assert!(b.4.auto_level.load(Ordering::Relaxed));
        });
    }
}
