//! WalkieRust Beta 0.11 — Runtime multimedia (Fases 3, 4 y 5).
//! Gestiona ciclos de vida independientes para:
//! - Compartir pantalla/ventana/región (máx. 1 emisor por sala)
//! - Cámara/webcam (independiente de la pantalla, hot-plug y privacidad)
//! - Audio del escritorio (WASAPI loopback, flujo independiente de voz)
//! Al detener o colgar, libera todos los hilos, encoders y búferes (0 RAM en reposo).

use crate::camera::{self, CameraDevice, CameraPrivacy, CameraState};
use crate::capture::{self, CaptureFrame};
use crate::debug_metrics::VideoDebugInfo;
use crate::desktop_audio::{self, DesktopAudioCtl, DesktopAudioRx};
use crate::diag;
use crate::media_contract::{
    decode_video_packet, encode_video_packet, CaptureSource, RoomMediaLock, StreamKind,
    StreamState, VideoLayout, VideoRes,
};
use crate::msg::UiEvent;
use crate::net::Net;
use crate::state::Peers;
use crate::video_codec::{hw_available_label, normalize_fps, AdaptiveQuality, FrameDecoder, FrameEncoder};
use iroh::EndpointId;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct SharedVideoTelemetry {
    pub frames_captured: Arc<AtomicU64>,
    pub frames_dropped: Arc<AtomicU64>,
    pub info: Arc<Mutex<VideoDebugInfo>>,
}

impl Default for SharedVideoTelemetry {
    fn default() -> Self {
        Self {
            frames_captured: Arc::new(AtomicU64::new(0)),
            frames_dropped: Arc::new(AtomicU64::new(0)),
            info: Arc::new(Mutex::new(VideoDebugInfo {
                encoder_name: "SW Tile/PNG".into(),
                hw_available: hw_available_label(),
                share_state: "detenido".into(),
                cam_state: "apagada".into(),
                desktop_audio_state: "apagado".into(),
                ..Default::default()
            })),
        }
    }
}

pub struct MediaRuntime {
    pub lock: RoomMediaLock,
    pub monitors: Vec<CaptureSource>,
    pub windows: Vec<CaptureSource>,
    pub selected_source: Option<CaptureSource>,
    pub custom_region: (i32, i32, u32, u32),
    pub share_state: StreamState,
    pub share_res: VideoRes,
    pub share_fps: u8,
    pub share_kbps: u32,
    pub share_auto: bool,
    pub share_cursor: bool,
    pub share_allow_bg: bool,
    share_stop: Option<Arc<AtomicBool>>,
    share_paused: Arc<AtomicBool>,
    share_tx: Option<Sender<Vec<u8>>>,

    pub cameras: Vec<CameraDevice>,
    pub selected_cam: Option<String>,
    pub cam_state: CameraState,
    pub cam_res: VideoRes,
    pub cam_fps: u8,
    pub cam_privacy: CameraPrivacy,
    cam_stop: Option<Arc<AtomicBool>>,

    pub desk_ctl: Arc<DesktopAudioCtl>,
    desk_stop: Option<Arc<AtomicBool>>,
    pub desk_rx: HashMap<EndpointId, DesktopAudioRx>,

    pub screen_decoders: HashMap<EndpointId, FrameDecoder>,
    pub cam_decoders: HashMap<EndpointId, FrameDecoder>,
    pub layout: VideoLayout,
    pub fit_mode: bool,
    pub fullscreen: bool,
    pub hide_remote_cam: bool,
    pub last_warning: String,
    pub telemetry: SharedVideoTelemetry,
}

impl Default for MediaRuntime {
    fn default() -> Self {
        Self {
            lock: RoomMediaLock::default(),
            monitors: Vec::new(),
            windows: Vec::new(),
            selected_source: None,
            custom_region: (0, 0, 1280, 720),
            share_state: StreamState::Stopped,
            share_res: VideoRes::P1080,
            share_fps: 30,
            share_kbps: 3200,
            share_auto: true,
            share_cursor: true,
            share_allow_bg: false,
            share_stop: None,
            share_paused: Arc::new(AtomicBool::new(false)),
            share_tx: None,
            cameras: Vec::new(),
            selected_cam: None,
            cam_state: CameraState::Off,
            cam_res: VideoRes::P720,
            cam_fps: 30,
            cam_privacy: CameraPrivacy::default(),
            cam_stop: None,
            desk_ctl: Arc::new(DesktopAudioCtl::default()),
            desk_stop: None,
            desk_rx: HashMap::new(),
            screen_decoders: HashMap::new(),
            cam_decoders: HashMap::new(),
            layout: VideoLayout::ScreenPip,
            fit_mode: true,
            fullscreen: false,
            hide_remote_cam: false,
            last_warning: String::new(),
            telemetry: SharedVideoTelemetry::default(),
        }
    }
}

impl MediaRuntime {
    pub fn refresh_sources(&mut self) -> (Vec<String>, Vec<String>) {
        self.monitors = capture::list_monitors();
        self.windows = capture::list_windows();
        if self.selected_source.is_none() {
            self.selected_source = self.monitors.first().cloned();
        }
        let mon_names = self.monitors.iter().map(|s| s.display_name()).collect();
        let win_names = self.windows.iter().map(|s| s.display_name()).collect();
        (mon_names, win_names)
    }

    pub fn select_source(&mut self, kind: u8, idx: usize) {
        match kind {
            0 => {
                if let Some(s) = self.monitors.get(idx) {
                    self.selected_source = Some(s.clone());
                }
            }
            1 => {
                if let Some(s) = self.windows.get(idx) {
                    self.selected_source = Some(s.clone());
                }
            }
            _ => {
                let (x, y, w, h) = self.custom_region;
                self.selected_source = Some(CaptureSource::Region {
                    x,
                    y,
                    width: w,
                    height: h,
                });
            }
        }
    }

    pub fn preview_source(&self) -> anyhow::Result<CaptureFrame> {
        let src = self
            .selected_source
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("elige primero una pantalla, ventana o región"))?;
        let raw = capture::grab_frame(src, self.share_cursor)?;
        Ok(capture::downscale_rgba(&raw, 640, 360))
    }

    pub fn refresh_cameras(&mut self) -> (Vec<String>, Vec<String>) {
        self.cameras = camera::list_cameras();
        let names: Vec<String> = self.cameras.iter().map(|c| c.name.clone()).collect();
        if self.selected_cam.is_none() {
            self.selected_cam = names.first().cloned();
        }
        let fmts = self
            .cameras
            .iter()
            .find(|c| Some(&c.name) == self.selected_cam.as_ref())
            .map(|c| c.formats.iter().map(|f| f.label()).collect())
            .unwrap_or_default();
        (names, fmts)
    }

    pub fn preview_camera(&self) -> anyhow::Result<CaptureFrame> {
        let cam_name = self
            .selected_cam
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("no hay cámara seleccionada"))?;
        let dev = self
            .cameras
            .iter()
            .find(|c| c.name == cam_name)
            .ok_or_else(|| anyhow::anyhow!("cámara no disponible"))?;
        let (fmt, _) = camera::pick_supported_format(dev, self.cam_res, self.cam_fps)
            .ok_or_else(|| anyhow::anyhow!("la cámara no expone formatos compatibles"))?;
        let raw = camera::grab_camera_frame(cam_name, &fmt)?;
        Ok(capture::downscale_rgba(&raw, 480, 270))
    }

    pub fn start_screen_share(
        &mut self,
        me: &str,
        is_host: bool,
        peers: Peers,
        ui: Sender<UiEvent>,
    ) -> Result<(), &'static str> {
        self.lock.can_share_screen(me, is_host)?;
        let Some(src) = self.selected_source.clone().or_else(|| {
            self.monitors = capture::list_monitors();
            self.monitors.first().cloned()
        }) else {
            return Err("No hay pantalla ni ventana disponible para capturar.");
        };
        self.stop_screen_share(me, &peers);
        self.lock.try_acquire_screen(me)?;

        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let (pkt_tx, pkt_rx): (Sender<Vec<u8>>, Receiver<Vec<u8>>) = mpsc::channel();
        self.share_stop = Some(stop.clone());
        self.share_paused = paused.clone();
        self.share_tx = Some(pkt_tx);
        self.share_state = StreamState::Live;
        self.last_warning.clear();

        let conns = peer_conns(&peers);
        Net::send_media_ctrl(&conns, "M1");

        // Hilo de red de vídeo: solo toma el frame más reciente (descarta atrasados).
        let peers_tx = peers.clone();
        let stop_tx = stop.clone();
        let dropped = self.telemetry.frames_dropped.clone();
        let _ = std::thread::Builder::new()
            .name("video-tx".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                while !stop_tx.load(Ordering::Acquire) {
                    let Ok(mut latest) = pkt_rx.recv_timeout(Duration::from_millis(80)) else {
                        continue;
                    };
                    while let Ok(newer) = pkt_rx.try_recv() {
                        latest = newer;
                        dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    let conns = peer_conns(&peers_tx);
                    if !conns.is_empty() {
                        Net::send_video_frame(&conns, latest);
                    }
                }
            });

        // Hilo de captura + codificación de pantalla (prioridad inferior a voz).
        let res = self.share_res;
        let fps = normalize_fps(self.share_fps);
        let kbps = self.share_kbps;
        let auto = self.share_auto;
        let cursor = self.share_cursor;
        let allow_bg = self.share_allow_bg;
        let tele = self.telemetry.clone();
        let ui_tx = ui.clone();
        let src_name = src.display_name();
        let tx_chan = self.share_tx.clone();
        let _ = std::thread::Builder::new()
            .name("screen-cap".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let mut enc = FrameEncoder::new();
                let mut adapt = AdaptiveQuality::new(auto, res, fps, kbps);
                let mut sent_bytes_win: u64 = 0;
                let mut frames_win: u32 = 0;
                let mut win_start = Instant::now();
                let mut force_key = true;

                while !stop.load(Ordering::Acquire) {
                    if paused.load(Ordering::Relaxed)
                        || (!allow_bg && crate::ui::is_minimized_pub())
                    {
                        std::thread::sleep(Duration::from_millis(80));
                        continue;
                    }
                    let interval = Duration::from_millis((1000 / adapt.effective_fps.max(15)) as u64);
                    let t_loop = Instant::now();
                    let t_cap = Instant::now();
                    let Ok(frame) = capture::grab_frame(&src, cursor) else {
                        std::thread::sleep(Duration::from_millis(80));
                        continue;
                    };
                    let cap_us = t_cap.elapsed().as_micros() as u32;
                    tele.frames_captured.fetch_add(1, Ordering::Relaxed);

                    let t_enc = Instant::now();
                    let encoded = enc.encode(StreamKind::Screen, &frame, adapt.effective_res, force_key);
                    let enc_us = t_enc.elapsed().as_micros() as u32;
                    force_key = false;

                    if let Ok(Some(pkt)) = encoded {
                        let wire = encode_video_packet(&pkt);
                        sent_bytes_win = sent_bytes_win.saturating_add(wire.len() as u64);
                        frames_win = frames_win.saturating_add(1);
                        let _ = ui_tx.send(UiEvent::SharePreview {
                            width: frame.width.min(640),
                            height: frame.height.min(360),
                            rgba: capture::downscale_rgba(&frame, 640, 360).rgba,
                        });
                        if let Some(ref ch) = tx_chan {
                            let _ = ch.send(wire);
                        }
                    }

                    let avg_rtt = peer_avg_rtt(&peers);
                    adapt.update(enc_us as f32 / 1000.0, 0.0, avg_rtt);

                    if win_start.elapsed() >= Duration::from_secs(1) {
                        let actual_kbps = (sent_bytes_win * 8) as f32 / 1000.0;
                        let actual_fps = frames_win as f32;
                        sent_bytes_win = 0;
                        frames_win = 0;
                        win_start = Instant::now();

                        let mut vinfo = VideoDebugInfo {
                            active_source: "Pantalla".into(),
                            capture_device: src_name.clone(),
                            configured_res: res.label().into(),
                            effective_res: adapt.effective_res.label().into(),
                            configured_fps: fps as u32,
                            actual_fps,
                            configured_kbps: kbps,
                            actual_kbps,
                            frames_captured: tele.frames_captured.load(Ordering::Relaxed),
                            frames_dropped: tele.frames_dropped.load(Ordering::Relaxed),
                            capture_us: cap_us,
                            encode_us: enc_us,
                            decode_us: 0,
                            render_us: 0,
                            encoder_name: "SW Tile/PNG".into(),
                            is_hardware: false,
                            share_state: "en vivo".into(),
                            cam_state: tele.info.lock().unwrap().cam_state.clone(),
                            desktop_audio_state: tele.info.lock().unwrap().desktop_audio_state.clone(),
                            active_sources: 1,
                            hw_available: hw_available_label(),
                        };
                        if let Ok(mut g) = tele.info.lock() {
                            vinfo.decode_us = g.decode_us;
                            vinfo.render_us = g.render_us;
                            *g = vinfo.clone();
                        }
                        diag::update_video_info(vinfo);
                    }

                    let elapsed = t_loop.elapsed();
                    if elapsed < interval {
                        std::thread::sleep(interval - elapsed);
                    }
                }
            });

        // Arrancar audio de escritorio independiente si está habilitado.
        if self.desk_ctl.share_enabled.load(Ordering::Relaxed) {
            self.start_desktop_audio(peers);
        }
        Ok(())
    }

    pub fn pause_screen_share(&mut self, peers: &Peers) {
        if self.share_state == StreamState::Live {
            self.share_paused.store(true, Ordering::Relaxed);
            self.share_state = StreamState::Paused;
            self.lock.screen_paused = true;
            Net::send_media_ctrl(&peer_conns(peers), "M3");
        }
    }

    pub fn resume_screen_share(&mut self, peers: &Peers) {
        if self.share_state == StreamState::Paused {
            self.share_paused.store(false, Ordering::Relaxed);
            self.share_state = StreamState::Live;
            self.lock.screen_paused = false;
            Net::send_media_ctrl(&peer_conns(peers), "M4");
        }
    }

    pub fn stop_screen_share(&mut self, me: &str, peers: &Peers) {
        if let Some(stop) = self.share_stop.take() {
            stop.store(true, Ordering::Release);
            Net::send_media_ctrl(&peer_conns(peers), "M2");
        }
        self.share_tx = None;
        self.share_paused.store(false, Ordering::Relaxed);
        self.share_state = StreamState::Stopped;
        self.lock.release_screen(me);
        self.stop_desktop_audio();
        if let Ok(mut g) = self.telemetry.info.lock() {
            g.share_state = "detenido".into();
            g.actual_fps = 0.0;
            g.actual_kbps = 0.0;
            diag::update_video_info(g.clone());
        }
    }

    pub fn start_desktop_audio(&mut self, peers: Peers) {
        if self.desk_stop.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.desk_stop = Some(stop.clone());
        let (tx, rx): (Sender<Vec<u8>>, Receiver<Vec<u8>>) = mpsc::channel();
        desktop_audio::spawn_loopback_capture(stop.clone(), self.desk_ctl.clone(), tx);
        let _ = std::thread::Builder::new()
            .name("desk-audio-tx".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if let Ok(pkt) = rx.recv_timeout(Duration::from_millis(80)) {
                        let conns = peer_conns(&peers);
                        if !conns.is_empty() {
                            Net::send_desktop_audio(&conns, pkt);
                        }
                    }
                }
            });
    }

    pub fn stop_desktop_audio(&mut self) {
        if let Some(stop) = self.desk_stop.take() {
            stop.store(true, Ordering::Release);
        }
    }

    pub fn start_camera(
        &mut self,
        me: &str,
        peers: Peers,
        ui: Sender<UiEvent>,
    ) -> Result<(), &'static str> {
        let Some(cam_name) = self.selected_cam.clone().or_else(|| {
            self.cameras = camera::list_cameras();
            self.cameras.first().map(|c| c.name.clone())
        }) else {
            return Err("No se detectó ninguna cámara disponible.");
        };
        let dev = self
            .cameras
            .iter()
            .find(|c| c.name == cam_name)
            .cloned()
            .ok_or("La cámara seleccionada no está conectada.")?;
        let (fmt, exact) = camera::pick_supported_format(&dev, self.cam_res, self.cam_fps)
            .ok_or("La cámara no ofrece formatos compatibles.")?;
        if !exact {
            self.last_warning = format!(
                "Cámara ajustada al formato real más cercano: {}",
                fmt.label()
            );
        }
        self.stop_camera(me, &peers);
        self.cam_privacy.authorized = true;
        self.cam_state = CameraState::Live;
        self.lock.set_camera(me, true);
        let stop = Arc::new(AtomicBool::new(false));
        self.cam_stop = Some(stop.clone());
        Net::send_media_ctrl(&peer_conns(&peers), "M6 1");

        let allow_bg = self.cam_privacy.allow_when_minimized;
        let self_prev = self.cam_privacy.self_preview;
        let res = self.cam_res;
        let _ = std::thread::Builder::new()
            .name("cam-cap".into())
            .stack_size(384 * 1024)
            .spawn(move || {
                let mut enc = FrameEncoder::new();
                let mut force_key = true;
                while !stop.load(Ordering::Acquire) {
                    if !allow_bg && crate::ui::is_minimized_pub() {
                        std::thread::sleep(Duration::from_millis(120));
                        continue;
                    }
                    let interval = Duration::from_millis((1000 / fmt.fps.max(15)) as u64);
                    let t0 = Instant::now();
                    match camera::grab_camera_frame(&cam_name, &fmt) {
                        Ok(frame) => {
                            if self_prev {
                                let p = capture::downscale_rgba(&frame, 320, 180);
                                let _ = ui.send(UiEvent::CameraPreview {
                                    width: p.width,
                                    height: p.height,
                                    rgba: p.rgba,
                                });
                            }
                            if let Ok(Some(pkt)) =
                                enc.encode(StreamKind::Camera, &frame, res, force_key)
                            {
                                force_key = false;
                                let conns = peer_conns(&peers);
                                if !conns.is_empty() {
                                    Net::send_video_frame(&conns, encode_video_packet(&pkt));
                                }
                            }
                        }
                        Err(_) => {
                            // Desconexión: espera breve e intenta recuperar automáticamente.
                            std::thread::sleep(Duration::from_millis(500));
                            force_key = true;
                            continue;
                        }
                    }
                    let elapsed = t0.elapsed();
                    if elapsed < interval {
                        std::thread::sleep(interval - elapsed);
                    }
                }
            });
        Ok(())
    }

    pub fn stop_camera(&mut self, me: &str, peers: &Peers) {
        if let Some(stop) = self.cam_stop.take() {
            stop.store(true, Ordering::Release);
            Net::send_media_ctrl(&peer_conns(peers), "M6 0");
        }
        self.cam_privacy.authorized = false;
        self.cam_state = CameraState::Off;
        self.lock.set_camera(me, false);
    }

    pub fn handle_incoming_video(&mut self, id: EndpointId, from_name: String, raw: &[u8], ui: &Sender<UiEvent>) {
        let Some(pkt) = decode_video_packet(raw) else {
            return;
        };
        let t_dec = Instant::now();
        match pkt.kind {
            StreamKind::Screen => {
                let dec = self.screen_decoders.entry(id).or_default();
                if let Ok((rgba, w, h)) = dec.decode(&pkt) {
                    let dec_us = t_dec.elapsed().as_micros() as u32;
                    if let Ok(mut g) = self.telemetry.info.lock() {
                        g.decode_us = dec_us;
                        diag::update_video_info(g.clone());
                    }
                    let _ = ui.send(UiEvent::RemoteScreenFrame {
                        from_name,
                        width: w,
                        height: h,
                        rgba: rgba.to_vec(),
                    });
                }
            }
            StreamKind::Camera => {
                if self.hide_remote_cam {
                    return;
                }
                let dec = self.cam_decoders.entry(id).or_default();
                if let Ok((rgba, w, h)) = dec.decode(&pkt) {
                    let _ = ui.send(UiEvent::RemoteCamFrame {
                        from_name,
                        width: w,
                        height: h,
                        rgba: rgba.to_vec(),
                    });
                }
            }
        }
    }

    pub fn handle_incoming_desktop_audio(
        &mut self,
        id: EndpointId,
        raw: &[u8],
        desk_mix: &crate::spsc::Spsc,
    ) {
        let entry = self
            .desk_rx
            .entry(id)
            .or_insert_with(|| DesktopAudioRx::new().expect("desk rx"));
        if entry.push_packet(raw, &self.desk_ctl) {
            let mut tmp = [0.0f32; crate::protocol::AUDIO_FRAME_SAMPLES];
            entry.drain_into(&mut tmp);
            desk_mix.push_slice(&tmp);
        }
    }

    pub fn remove_peer(&mut self, peer_id: &EndpointId) {
        self.lock.remove_peer(&peer_id.to_string());
        self.screen_decoders.remove(peer_id);
        self.cam_decoders.remove(peer_id);
        self.desk_rx.remove(peer_id);
    }

    pub fn stop_all(&mut self, me: &str, peers: &Peers) {
        self.stop_screen_share(me, peers);
        self.stop_camera(me, peers);
        self.stop_desktop_audio();
        self.screen_decoders.clear();
        self.cam_decoders.clear();
        self.desk_rx.clear();
        self.lock.clear();
        self.fullscreen = false;
        self.hide_remote_cam = false;
    }

    pub fn emit_status(&self, ui: &Sender<UiEvent>, peers: &Peers, me: &str) {
        let sharer_name = match &self.lock.active_screen_sharer {
            Some(id_s) if id_s == me => "Tú".to_string(),
            Some(id_s) => peers
                .lock()
                .ok()
                .and_then(|g| {
                    g.iter()
                        .find(|(k, _)| k.to_string() == *id_s)
                        .map(|(_, p)| p.name.clone())
                })
                .unwrap_or_else(|| "Participante".into()),
            None => String::new(),
        };
        let quality_txt = format!(
            "{} · {} FPS · {} kbps · SW",
            self.share_res.label(),
            normalize_fps(self.share_fps),
            self.share_kbps
        );
        let _ = ui.send(UiEvent::MediaStatus {
            share_live: self.share_state == StreamState::Live
                || self.share_state == StreamState::Paused,
            share_paused: self.share_state == StreamState::Paused,
            sharer_name,
            share_warning: self.last_warning.clone(),
            cam_live: self.cam_state == CameraState::Live,
            cam_state: self.cam_state.label().into(),
            desk_audio_on: self.desk_ctl.share_enabled.load(Ordering::Relaxed),
            desk_audio_muted: self.desk_ctl.muted_local.load(Ordering::Relaxed),
            layout: self.layout as u8,
            quality_txt,
            hw_txt: hw_available_label(),
            share_perm: self.lock.perm,
        });
    }
}

fn peer_conns(peers: &Peers) -> Vec<iroh::endpoint::Connection> {
    peers
        .lock()
        .map(|g| g.values().map(|p| p.conn.clone()).collect())
        .unwrap_or_default()
}

fn peer_avg_rtt(peers: &Peers) -> f32 {
    let Ok(g) = peers.lock() else {
        return 0.0;
    };
    if g.is_empty() {
        return 0.0;
    }
    let sum: f64 = g.values().map(|p| p.ping).sum();
    (sum / g.len() as f64) as f32
}
