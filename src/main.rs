// WalkieRust — Copyright (c) 2026 Dragon56YT. Todos los derechos reservados.
// Prohibido uso comercial y retirar/alterar los créditos de autor (ver LICENSE).
// Módulos separados para portar la lógica a móvil: net, protocol, audio,
// friends, call, log y ui. La lógica no depende de la interfaz.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod audio;
mod call;
#[cfg(windows)]
mod camera_mf;
mod capture; // Beta 0.11 · Fase 3: captura de pantalla/ventana/región y cámara
mod deeplink; // Beta 5 QoL: enlace walkie:// y instancia única
mod diag; // Beta 0.11 · Modo Debug (laboratorio técnico): diagnóstico integrado
mod friends;
#[cfg(windows)]
mod h264_mf;
mod hotkeys;
mod jitter;
mod log;
mod loopback; // Beta 0.11 · Fase 5: audio del escritorio (WASAPI loopback)
mod msg;
mod net;
mod overlay;
mod protocol;
mod sounds;
mod spsc;
mod state;
mod tray;
mod ui;
mod update; // auto-actualización desde GitHub Releases
mod video; // Beta 0.11 · Fase 4: transporte de vídeo (pantalla/cámara)
mod xfer;
mod yuv;

slint::include_modules!();

use audio::Engine;
use msg::UiEvent;
use state::{set_f32, Peers, Recon};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

fn main() {
    // Modo del flujo de release: firmar el ejecutable y salir.
    let cli: Vec<String> = std::env::args().collect();
    if let [_, flag, path, version] = cli.as_slice() {
        if flag == "--firmar" {
            let result = update::sign_file(path, version);
            std::process::exit(if result.is_ok() { 0 } else { 1 });
        }
    }
    log::init();

    // Beta 5 QoL: enlace rápido walkie:// (abrir invitaciones con 1 clic) e
    // instancia única (evitar abrir la app dos veces por accidente).
    let args: Vec<String> = std::env::args().collect();
    let deep_link = deeplink::parse_walkie_url(&args);
    // Recién actualizada: dar tiempo a que la versión anterior termine.
    if args.iter().any(|a| a == "--actualizado") {
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    // Solo la primera instancia cuenta arranques, actualiza y confirma: las
    // aperturas extra (doble clic, enlaces) no deben provocar una vuelta atrás.
    let primary = deeplink::single_instance();
    if !primary {
        if let Some(link) = &deep_link {
            deeplink::hand_over(link);
        }
        // ya estaba abierta: su ventana vuelve al frente y nosotros salimos.
        std::process::exit(0);
    }
    if primary {
        update::rollback_if_broken();
        // Un enlace viejo sin recoger no debe abrirse ahora.
        let _ = deeplink::take_handed_over();
    }

    let (loaded_store, store_warn) = friends::Store::load_checked();
    let store = Arc::new(Mutex::new(loaded_store));
    let (ui_tx, ui_rx) = std::sync::mpsc::channel();
    let (act_tx, act_rx) = tokio::sync::mpsc::unbounded_channel();
    let (voice_tx, voice_rx) = std::sync::mpsc::channel();
    let (errs_tx, errs_rx) = std::sync::mpsc::channel();
    let (hot_tx, hot_rx) = std::sync::mpsc::channel();
    let (shutdown_tx, shutdown_rx) = std::sync::mpsc::channel();
    let act_tx_shutdown = act_tx.clone();

    // Cargar identidad y mostrar tu código DE INMEDIATO (sin esperar a internet ni a Tokio).
    let key_res = friends::load_key();
    if let Ok(ref key) = key_res {
        let _ = ui_tx.send(UiEvent::MyCode(key.public().to_string()));
        let _ = ui_tx.send(UiEvent::Status("Conectando a la red…".into()));
    }

    if let Some(w) = store_warn {
        let _ = ui_tx.send(UiEvent::Note(w, true));
    }

    let peers: Peers = Arc::new(Mutex::new(std::collections::HashMap::new()));
    let recon: Recon = Arc::new(Mutex::new(std::collections::HashMap::new()));
    // Sonda «¿quién está?» (Beta 6 QoL): resultados solo en memoria.
    let probes: crate::friends::Probes = Arc::new(Mutex::new(std::collections::HashMap::new()));
    let snd = sounds::Snd::shared();
    let engine = Engine::new(peers.clone(), snd.clone(), voice_tx, errs_tx);

    // Ajustes guardados -> controles en caliente (siempre pasa por set_devices,
    // incluso con predeterminados).
    {
        let s = store.lock().unwrap();
        engine
            .ctl
            .mode
            .store(s.settings.mic_mode, Ordering::Relaxed);
        engine.ctl.aec.store(s.settings.aec, Ordering::Relaxed);
        engine
            .ctl
            .ns_level
            .store(s.settings.ns_level.min(3), Ordering::Relaxed);
        set_f32(&engine.ctl.ns_mix, s.settings.ns_mix.clamp(0.0, 1.0));
        set_f32(&engine.ctl.mic_gain, s.settings.mic_gain.clamp(0.0, 2.0));
        set_f32(
            &engine.ctl.master_vol,
            s.settings.master_vol.clamp(0.0, 2.0),
        );
        engine.ctl.dnd.store(s.settings.dnd, Ordering::Relaxed);
        engine
            .ctl
            .join_leave_sounds
            .store(s.settings.join_leave_sounds, Ordering::Relaxed);
        engine
            .ctl
            .overlay_enabled
            .store(s.settings.overlay_enabled, Ordering::Relaxed);
        engine
            .ctl
            .mute_notes_in_call
            .store(s.settings.mute_notes_in_call, Ordering::Relaxed);
        engine
            .ctl
            .prevent_sleep
            .store(s.settings.prevent_sleep, Ordering::Relaxed);
        if s.settings.remember_mute {
            engine
                .ctl
                .mic_muted
                .store(s.settings.last_mic_muted, Ordering::Relaxed);
        }
        engine
            .ctl
            .ptt_tail_ms
            .store(s.settings.ptt_tail_ms, Ordering::Relaxed);
        engine
            .ctl
            .auto_level
            .store(s.settings.auto_level, Ordering::Relaxed);
        set_f32(
            &engine.ctl.threshold,
            s.settings.threshold * s.settings.threshold * 0.25,
        );
        set_f32(&engine.ctl.sounds, s.settings.sounds);
        // Beta 0.11 · Fase 2: Sidetone recordado (on/off, volumen, solo en
        // llamada) — coste 0 apagado (§2 de la especificación).
        engine.ctl.side.store(s.settings.side, Ordering::Relaxed);
        engine
            .ctl
            .side_call_only
            .store(s.settings.side_call_only, Ordering::Relaxed);
        set_f32(&engine.ctl.side_vol, s.settings.side_vol.clamp(0.0, 2.0));
        // Beta 0.11 · Fase 5: volumen del audio de escritorio del receptor.
        set_f32(&engine.ctl.desk_vol, s.settings.desk_vol.clamp(0.0, 2.0));
        let (i, o) = (s.settings.input.clone(), s.settings.output.clone());
        drop(s);
        engine.set_devices(i, o);
    }
    engine.start();

    // Beta 0.11 · Modo Debug: registro de manejadores + activación por
    // entorno (WALKIERUST_DEBUG=1). El ajuste en Ajustes → Avanzado →
    // Diagnóstico enciende/apaga en caliente; apagado = coste 0.
    diag::register(peers.clone(), recon.clone(), engine.ctl.clone());
    diag::init_from_env();

    // Beta 0.11 · Fase 4: hilo de decodificación de vídeo (duerme si no hay
    // trabajo; 0 CPU en reposo). Registra los peers para guardar los frames.
    video::register(peers.clone());

    // Beta 5 QoL: si nos abrieron con un enlace walkie://, entrar a la sala
    // directamente (la acción se procesa en cuanto la lógica está lista).
    if let Some(ticket) = deep_link {
        let _ = ui_tx.send(UiEvent::Status("Abriendo invitación…".into()));
        let _ = act_tx.send(msg::Action::JoinRoom(ticket));
    }

    // Enlaces pulsados con la app ya abierta + registro del protocolo en segundo
    // plano para no retrasar ni un milisegundo la aparición de la ventana.
    {
        let act_tx = act_tx.clone();
        let _ = std::thread::Builder::new()
            .name("enlaces".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                deeplink::register_protocol();
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    if let Some(link) = deeplink::take_handed_over() {
                        if act_tx.send(msg::Action::JoinRoom(link)).is_err() {
                            break;
                        }
                    }
                }
            });
    }

    // Atajos pasivos en Windows (no consumen ni roban la tecla al juego)
    hotkeys::start(
        store.clone(),
        engine.ctl.clone(),
        snd.clone(),
        ui_tx.clone(),
        hot_rx,
    );

    // Red + lógica en su propio hilo, con su runtime de Tokio ligero (1 worker basta para señalización).
    {
        let peers = peers.clone();
        let recon = recon.clone();
        let probes = probes.clone();
        let store = store.clone();
        let ctl = engine.ctl.clone();
        let snd = snd.clone();
        let ui_tx = ui_tx.clone();
        std::thread::Builder::new()
            .name("logica".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                // Runtime de 1 solo hilo (sin worker extra ni cambios de contexto entre hilos).
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("runtime");
                rt.block_on(async move {
                    match key_res {
                        Ok(key) => match net::Net::start(key, peers.clone()).await {
                            Ok((net, net_rx)) => {
                                let ctx = call::Ctx {
                                    net,
                                    net_rx,
                                    action_rx: act_rx,
                                    ui: ui_tx.clone(),
                                    peers,
                                    recon,
                                    probes,
                                    store,
                                    ctl,
                                    snd,
                                    hot: hot_tx,
                                    shutdown_done: Some(shutdown_tx),
                                };
                                if let Err(e) = call::run(ctx).await {
                                    let msg = format!("error: {e:#}");
                                    log::error(&msg);
                                    let _ = ui_tx.send(UiEvent::Note(msg, false));
                                }
                            }
                            Err(e) => {
                                let msg = format!(
                                    "red: no se pudo conectar ({e:#}); prueba en red local"
                                );
                                log::error(&msg);
                                let _ = ui_tx.send(UiEvent::Note(msg, false));
                            }
                        },
                        Err(e) => {
                            let msg = format!("identidad: {e:#}");
                            log::error(&msg);
                            let _ = ui_tx.send(UiEvent::Note(msg, false));
                        }
                    }
                });
            })
            .unwrap();
    }

    // La voz sale por su propio hilo, sin pasar por el bucle general
    {
        let peers = peers.clone();
        let ctl = engine.ctl.clone();
        std::thread::Builder::new()
            .name("red-voz".into())
            .stack_size(128 * 1024)
            .spawn(move || net::voice_thread(peers, ctl, voice_rx))
            .unwrap();
    }

    overlay::start();
    if primary {
        update::start();
    }

    ui::run(store, peers, recon, probes, engine, act_tx, ui_rx, errs_rx);
    // Cierre limpio: pedir a la lógica que mande Q1 y esperar hasta 450 ms.
    let _ = act_tx_shutdown.send(msg::Action::Shutdown);
    let _ = shutdown_rx.recv_timeout(std::time::Duration::from_millis(450));
    log::info("WalkieRust cerrado");
    // Cierre normal: la versión actual funciona (no tocar si acaba de instalarse otra).
    if !update::relaunch_if_installed() && primary {
        update::confirm_on_exit();
    }
    std::process::exit(0);
}
