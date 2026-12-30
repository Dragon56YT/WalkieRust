//! Puente entre la interfaz Slint y la lógica: recibe acciones y pinta
//! eventos. La lógica no conoce Slint y la interfaz no conoce la red.
//!
//! Los modelos solo se tocan dentro del bucle de eventos (get + downcast),
//! así que ningún dato de la interfaz cruza hilos.

use crate::audio::Engine;
use crate::friends::Store;
use crate::msg::{Action, UiEvent};
use crate::state::{get_f32, Peers, Recon};
use iroh::EndpointId;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    CamRow, ChatRow, DebugWin, DiagEventRow, DiagPeerRow, FriendRow, GroupRow, Lang, MainWindow,
    MemRow, NoteRow, OfferRow, PartRow, RecentRow, ReqRow, ShareRow, VideoTile, XferRow,
};

/// marcas de tiempo de los avisos, alineadas con las filas del modelo
type NotesList = Arc<Mutex<Vec<Instant>>>;

#[allow(clippy::too_many_arguments)] // puente de montaje de la app: ya firmado así desde Dev; agruparlo no aporta
pub fn run(
    store: Arc<Mutex<Store>>,
    peers: Peers,
    recon: Recon,
    probes: crate::friends::Probes,
    engine: Arc<Engine>,
    actions: UnboundedSender<Action>,
    ui_rx: Receiver<UiEvent>,
    errs_rx: Receiver<String>,
) {
    let ui = MainWindow::new().expect("no se pudo abrir la ventana");
    ui.set_version(env!("CARGO_PKG_VERSION").into());

    // modelos vacíos; se rellenan por eventos y por el hilo de refresco
    ui.set_parts(ModelRc::new(VecModel::from(Vec::new())));
    ui.set_chat(ModelRc::new(VecModel::from(Vec::new())));
    ui.set_notes(ModelRc::new(VecModel::from(Vec::new())));
    ui.set_room_reqs(ModelRc::new(VecModel::from(Vec::new())));
    ui.set_friend_reqs(ModelRc::new(VecModel::from(Vec::new())));
    ui.set_transfers(ModelRc::new(VecModel::from(Vec::new())));
    ui.set_file_offers(ModelRc::new(VecModel::from(Vec::new())));
    ui.set_recents(ModelRc::new(VecModel::from(Vec::new())));
    let notes: NotesList = Arc::new(Mutex::new(Vec::new()));
    let call_start: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));

    // Guía de primera vez (Beta 6 QoL): se decide aquí abajo y se abre tras el refresco.
    let want_wizard;
    // estado inicial desde el almacén
    {
        let s = store.lock().unwrap();
        ui.set_threshold(s.settings.threshold);
        ui.set_mic_mode(s.settings.mic_mode as i32);
        ui.set_sounds(s.settings.sounds);
        ui.set_my_name(s.settings.my_name.clone().into());
        let is_es = s.settings.lang.eq_ignore_ascii_case("es");
        ui.set_lang_es(is_es);
        ui.global::<Lang>().set_es(is_es);
        ui.set_aec_enabled(s.settings.aec);
        ui.set_ns_level(s.settings.ns_level as i32);
        ui.set_ns_mix(s.settings.ns_mix);
        ui.set_ns_mix_txt(format!("{} %", (s.settings.ns_mix * 100.0).round() as i32).into());
        ui.set_mic_gain(s.settings.mic_gain * 0.5);
        ui.set_mic_gain_txt(format!("{} %", (s.settings.mic_gain * 100.0).round() as i32).into());
        ui.set_master_vol(s.settings.master_vol * 0.5);
        ui.set_master_vol_txt(
            format!("{} %", (s.settings.master_vol * 100.0).round() as i32).into(),
        );
        ui.set_dnd(s.settings.dnd);
        ui.set_prevent_sleep(s.settings.prevent_sleep);
        ui.set_remember_mute(s.settings.remember_mute);
        ui.set_max_file_mb(s.settings.max_file_mb as i32);
        // Beta 4: preferencias MAREA
        ui.set_chat_open(s.settings.chat_open);
        ui.set_chat_width(s.settings.chat_width.clamp(220.0, 460.0));
        ui.set_confirm_leave(s.settings.confirm_leave);
        ui.set_join_leave_sounds(s.settings.join_leave_sounds);
        ui.set_mute_notes_in_call(s.settings.mute_notes_in_call);
        ui.set_close_to_tray(s.settings.close_to_tray);
        ui.set_overlay_enabled(s.settings.overlay_enabled);
        ui.set_show_tooltips(s.settings.show_tooltips);
        ui.set_ptt_tail(s.settings.ptt_tail_ms as f32 / 400.0);
        ui.set_ptt_tail_txt(format!("{} ms", s.settings.ptt_tail_ms).into());
        // Beta 5 QoL
        ui.set_auto_level(s.settings.auto_level);
        ui.set_ptt_toggle(s.settings.ptt_toggle);
        ui.set_ptt_key(label(&s.settings.ptt_key));
        ui.set_mute_key(label(&s.settings.mute_key));
        ui.set_deafen_key(label(&s.settings.deafen_key));
        // Beta 6 QoL
        ui.set_win_topmost(s.settings.always_on_top);
        ui.set_gaming_mode(s.settings.gaming_mode);
        ui.set_show_advanced(s.settings.show_advanced);
        ui.set_ov_corner(s.settings.ov_corner as i32);
        ui.set_ov_alpha(s.settings.ov_alpha as f32 / 255.0);
        ui.set_ov_scale(s.settings.ov_scale as i32);
        ui.set_ov_monitor(s.settings.ov_monitor as i32);
        ui.set_ov_show_ping(s.settings.ov_show_ping);
        ui.set_ov_show_names(s.settings.ov_show_names);
        ui.set_ov_autohide(s.settings.ov_autohide);
        // Beta 0.11 · Modo Debug: el modo no se persiste (arranca APAGADO,
        // coste 0); solo se recuerda si quiere el resumen al colgar.
        ui.set_dbg_on(crate::diag::enabled());
        ui.set_dbg_summary(s.settings.dbg_auto_summary);
        // Beta 0.11 · Fase 2: Sidetone (persistido; activo = monitor local)
        ui.set_side_on(s.settings.side);
        ui.set_side_vol((s.settings.side_vol / 2.0).clamp(0.0, 1.0));
        ui.set_side_vol_txt(format!("{} %", (s.settings.side_vol * 100.0).round() as i32).into());
        ui.set_side_call_only(s.settings.side_call_only);
        // Beta 0.11 · Fases 3–5: ajustes de compartido recordados
        ui.set_share_res(s.settings.share_res.min(4) as i32);
        ui.set_share_fps(match s.settings.share_fps {
            15 => 0,
            60 => 2,
            _ => 1,
        });
        ui.set_share_quality(s.settings.share_quality.min(2) as i32);
        ui.set_share_exclude(s.settings.share_exclude);
        ui.set_desk_vol((s.settings.desk_vol / 2.0).clamp(0.0, 1.0));
        ui.set_desk_vol_txt(format!("{} %", (s.settings.desk_vol * 100.0).round() as i32).into());
        ui.set_desk_muted(s.settings.desk_muted);
        ui.set_share_list(ModelRc::new(VecModel::from(Vec::<ShareRow>::new())));
        ui.set_cam_list(ModelRc::new(VecModel::from(Vec::<CamRow>::new())));
        ui.set_video_tiles(ModelRc::new(VecModel::from(Vec::<VideoTile>::new())));
        ui.set_video_imgs(ModelRc::new(VecModel::from(Vec::<slint::Image>::new())));
        let preset_names: Vec<SharedString> = s
            .settings
            .presets
            .iter()
            .map(|p| SharedString::from(p.name.as_str()))
            .collect();
        ui.set_preset_names(ModelRc::new(VecModel::from(preset_names)));
        if s.settings.gaming_mode {
            ui.set_compact_mode(true);
        }
        // Guía de primera vez (Beta 6 QoL): solo si nunca la vio y no tiene nada.
        want_wizard =
            !s.settings.first_run_done && s.friends.is_empty() && s.settings.my_name.is_empty();
        crate::overlay::set_cfg(crate::overlay::OverlayCfg::from_settings(
            s.settings.ov_corner,
            s.settings.ov_alpha,
            s.settings.ov_scale,
            s.settings.ov_monitor,
            s.settings.ov_show_ping,
            s.settings.ov_show_names,
        ));
    }
    let (ww, wh, wx, wy) = {
        let s = store.lock().unwrap();
        (
            s.settings.win_w,
            s.settings.win_h,
            s.settings.win_x,
            s.settings.win_y,
        )
    };
    refresh_friends(&ui, &store, &peers, &probes);
    refresh_groups(&ui, &store);
    refresh_recents(&ui, &store);
    load_devices(&ui, &engine);
    if want_wizard {
        ui.set_wizard_step(0);
        ui.set_wizard_open(true);
    }
    // Siempre encima recordado (Beta 6 QoL): se aplica tras crear la ventana.
    if ui.get_win_topmost() {
        apply_topmost(true);
    }

    // Restaurar el tamaño y posición recordados de la ventana (Beta 5 QoL).
    {
        let scale = ui.window().scale_factor();
        let (minw, minh) = ((980.0 * scale) as u32, (560.0 * scale) as u32);
        if ww >= minw && wh >= minh && ww <= 8192 && wh <= 8192 {
            ui.window().set_size(slint::PhysicalSize::new(ww, wh));
            if (wx, wy) != (-1, -1) && pos_on_screen(wx, wy) {
                ui.window()
                    .set_position(slint::PhysicalPosition::new(wx, wy));
            }
        }
    }

    // ---- acciones de la interfaz hacia la lógica ----
    let tx = actions.clone();
    ui.on_add_friend(move |code, name| {
        let _ = tx.send(Action::AddFriend(code.into(), name.into()));
    });
    let tx = actions.clone();
    ui.on_remove_friend(move |name| {
        let _ = tx.send(Action::RemoveFriend(name.into()));
    });
    let tx = actions.clone();
    ui.on_rename_friend(move |old, new| {
        let _ = tx.send(Action::RenameFriend(old.into(), new.into()));
    });
    let tx = actions.clone();
    ui.on_select_friend(move |i| {
        let _ = tx.send(Action::SelectFriend(i.max(0) as usize));
    });
    let tx = actions.clone();
    ui.on_create_group(move |name| {
        let _ = tx.send(Action::CreateGroup(name.into()));
    });
    let tx = actions.clone();
    ui.on_delete_group(move |name| {
        let _ = tx.send(Action::DeleteGroup(name.into()));
    });
    let tx = actions.clone();
    ui.on_call_selection(move || {
        let _ = tx.send(Action::CallSelection);
    });
    let tx = actions.clone();
    ui.on_call_friend(move |name| {
        let _ = tx.send(Action::CallFriend(name.into()));
    });
    let tx = actions.clone();
    ui.on_call_group(move |name| {
        let _ = tx.send(Action::CallGroup(name.into()));
    });
    let tx = actions.clone();
    ui.on_accept(move || {
        let _ = tx.send(Action::Accept);
    });
    let tx = actions.clone();
    ui.on_reject(move || {
        let _ = tx.send(Action::Reject);
    });
    let tx = actions.clone();
    ui.on_hangup(move || {
        let _ = tx.send(Action::Hangup);
    });
    let tx = actions.clone();
    ui.on_toggle_mute(move || {
        let _ = tx.send(Action::ToggleMicMute);
    });
    let tx = actions.clone();
    ui.on_toggle_deafen(move || {
        let _ = tx.send(Action::ToggleDeafen);
    });
    let tx = actions.clone();
    ui.on_ptt_down(move || {
        let _ = tx.send(Action::PttDown);
    });
    let tx = actions.clone();
    ui.on_ptt_up(move || {
        let _ = tx.send(Action::PttUp);
    });
    let tx = actions.clone();
    ui.on_send_chat(move |text| {
        let _ = tx.send(Action::SendChat(text.into()));
    });
    let tx = actions.clone();
    ui.on_copy_text(move |text| {
        let _ = tx.send(Action::CopyText(text.into()));
    });
    let tx = actions.clone();
    ui.on_set_friend_volume(move |key, vol| {
        if let Ok(id) = key.to_string().parse::<EndpointId>() {
            let _ = tx.send(Action::SetFriendVolume(id, vol));
        }
    });
    let tx = actions.clone();
    ui.on_toggle_friend_mute(move |key| {
        if let Ok(id) = key.to_string().parse::<EndpointId>() {
            let _ = tx.send(Action::ToggleFriendMute(id));
        }
    });
    let tx = actions.clone();
    let weak_mode = ui.as_weak();
    ui.on_set_mic_mode(move |m| {
        let m = m.clamp(0, 2);
        if let Some(u) = weak_mode.upgrade() {
            u.set_mic_mode(m);
        }
        let _ = tx.send(Action::SetMicMode(m as u8));
    });
    let tx = actions.clone();
    ui.on_set_threshold(move |v| {
        let _ = tx.send(Action::SetThreshold(v.clamp(0.0, 1.0)));
    });
    let tx = actions.clone();
    ui.on_set_my_name(move |name| {
        let _ = tx.send(Action::SetMyName(name.into()));
    });
    let tx = actions.clone();
    let ctl_aec = engine.ctl.clone();
    let weak_aec = ui.as_weak();
    ui.on_toggle_aec(move || {
        let next = !ctl_aec.aec.load(Ordering::Relaxed);
        let _ = tx.send(Action::SetAec(next));
        if let Some(u) = weak_aec.upgrade() {
            u.set_aec_enabled(next);
        }
    });
    let tx = actions.clone();
    let weak_ns = ui.as_weak();
    ui.on_set_ns_level(move |lvl| {
        let l = lvl.clamp(0, 3);
        let _ = tx.send(Action::SetNsLevel(l as u8));
        if let Some(u) = weak_ns.upgrade() {
            u.set_ns_level(l);
        }
    });
    let tx = actions.clone();
    let weak_nm = ui.as_weak();
    ui.on_set_ns_mix(move |v| {
        let v = v.clamp(0.0, 1.0);
        let _ = tx.send(Action::SetNsMix(v));
        if let Some(u) = weak_nm.upgrade() {
            u.set_ns_mix_txt(format!("{} %", (v * 100.0).round() as i32).into());
        }
    });
    let tx = actions.clone();
    let weak_mg = ui.as_weak();
    ui.on_set_mic_gain(move |v| {
        let g = (v.clamp(0.0, 1.0) * 2.0).clamp(0.0, 2.0);
        let _ = tx.send(Action::SetMicGain(g));
        if let Some(u) = weak_mg.upgrade() {
            u.set_mic_gain_txt(format!("{} %", (g * 100.0).round() as i32).into());
        }
    });
    let tx = actions.clone();
    let weak_mv = ui.as_weak();
    ui.on_set_master_vol(move |v| {
        let mv = (v.clamp(0.0, 1.0) * 2.0).clamp(0.0, 2.0);
        let _ = tx.send(Action::SetMasterVol(mv));
        if let Some(u) = weak_mv.upgrade() {
            u.set_master_vol_txt(format!("{} %", (mv * 100.0).round() as i32).into());
        }
    });
    let tx = actions.clone();
    let ctl_dnd = engine.ctl.clone();
    let weak_dnd = ui.as_weak();
    ui.on_toggle_dnd(move || {
        let next = !ctl_dnd.dnd.load(Ordering::Relaxed);
        let _ = tx.send(Action::SetDnd(next));
        if let Some(u) = weak_dnd.upgrade() {
            u.set_dnd(next);
        }
    });
    let tx = actions.clone();
    let weak_tail = ui.as_weak();
    ui.on_set_ptt_tail(move |v| {
        let ms = (v.clamp(0.0, 1.0) * 400.0).round() as u16;
        let _ = tx.send(Action::SetPttTail(ms));
        if let Some(u) = weak_tail.upgrade() {
            u.set_ptt_tail_txt(format!("{ms} ms").into());
        }
    });
    let tx = actions.clone();
    ui.on_capture_key(move |which| {
        let _ = tx.send(Action::CaptureHotkey(which.max(0) as usize));
    });
    let tx = actions.clone();
    ui.on_clear_key(move |which| {
        let _ = tx.send(Action::ClearHotkey(which.max(0) as usize));
    });
    let tx = actions.clone();
    ui.on_toggle_mic_test(move || {
        let _ = tx.send(Action::ToggleMicTest);
    });
    let tx = actions.clone();
    ui.on_set_sounds(move |v| {
        let _ = tx.send(Action::SetSounds(v.clamp(0.0, 1.0)));
    });
    let tx = actions.clone();
    let weak_loss = ui.as_weak();
    ui.on_set_test_loss(move |pct| {
        let p = pct.clamp(0, 30);
        if let Some(u) = weak_loss.upgrade() {
            u.set_test_loss(p);
        }
        let _ = tx.send(Action::SetTestLoss(p as u8));
    });
    let tx = actions.clone();
    ui.on_quick_diag(move || {
        let _ = tx.send(Action::QuickDiag);
    });
    let tx = actions.clone();
    ui.on_save_report(move || {
        let _ = tx.send(Action::SaveReport);
    });
    // ---- Beta 0.11 · Modo Debug (laboratorio técnico) ----
    let tx_dbg = actions.clone();
    let weak_dbg = ui.as_weak();
    ui.on_toggle_debug(move || {
        let next = if let Some(u) = weak_dbg.upgrade() {
            let n = !u.get_dbg_on();
            u.set_dbg_on(n);
            n
        } else {
            !crate::diag::enabled()
        };
        if !next {
            // apagar el modo cierra el panel (no deja datos colgados)
            close_debug_panel();
        }
        let _ = tx_dbg.send(Action::SetDebugMode(next));
    });
    let tx_dsum = actions.clone();
    let weak_dsum = ui.as_weak();
    ui.on_toggle_dbg_summary(move |on| {
        if let Some(u) = weak_dsum.upgrade() {
            u.set_dbg_summary(on);
        }
        let _ = tx_dsum.send(Action::SetDebugSummary(on));
    });
    let tx_pane = actions.clone();
    ui.on_open_debug_panel(move || {
        show_debug_panel(&tx_pane);
    });
    let tx_dexp = actions.clone();
    ui.on_export_debug_report(move || {
        let _ = tx_dexp.send(Action::ExportDebugReport);
    });
    let tx_drst = actions.clone();
    ui.on_reset_diag_stats(move || {
        let _ = tx_drst.send(Action::ResetDiagStats);
    });
    // ---- Beta 0.11 · Fase 2: Sidetone (monitor local del micro) ----
    let tx_side = actions.clone();
    let weak_side = ui.as_weak();
    ui.on_set_side(move |on| {
        if let Some(u) = weak_side.upgrade() {
            u.set_side_on(on);
        }
        let _ = tx_side.send(Action::SetSide(on));
    });
    let tx_sv = actions.clone();
    let weak_sv = ui.as_weak();
    ui.on_set_side_vol(move |v| {
        let v = v.clamp(0.0, 1.0) * 2.0;
        let _ = tx_sv.send(Action::SetSideVol(v));
        if let Some(u) = weak_sv.upgrade() {
            u.set_side_vol_txt(format!("{} %", (v * 100.0).round() as i32).into());
        }
    });
    let tx_sco = actions.clone();
    let weak_sco = ui.as_weak();
    ui.on_set_side_call_only(move |on| {
        if let Some(u) = weak_sco.upgrade() {
            u.set_side_call_only(on);
        }
        let _ = tx_sco.send(Action::SetSideCallOnly(on));
    });
    // ---- Beta 0.11 · Fases 3–5: pantalla, cámara y escritorio ----
    let tx_rsl = actions.clone();
    ui.on_refresh_share_list(move || {
        let _ = tx_rsl.send(Action::RefreshShareList);
    });
    let tx_sh = actions.clone();
    ui.on_share_screen(move |kind, id, res, fps, quality| {
        // fps llega como índice del Seg (0/1/2 → 15/30/60)
        let fps = [15u8, 30, 60][fps.clamp(0, 2) as usize];
        let _ = tx_sh.send(Action::ShareScreen(crate::msg::ShareSpec {
            kind: kind.clamp(0, 3) as u8,
            // handles de ventana Win32: conservar todos los 32 bits (sin .max(0))
            id: id as u32 as u64,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            res: res.clamp(0, 4) as u8,
            fps,
            quality: quality.clamp(0, 2) as u8,
        }));
    });
    let tx_sts = actions.clone();
    ui.on_stop_share_screen(move || {
        let _ = tx_sts.send(Action::StopShare(0));
    });
    let tx_cam = actions.clone();
    ui.on_share_camera(move |dev| {
        let _ = tx_cam.send(Action::ShareCamera(crate::msg::CamSpec {
            dev: dev.to_string(),
            w: 1280,
            h: 720,
            fps: 30,
            quality: 1,
        }));
    });
    let tx_stc = actions.clone();
    ui.on_stop_share_camera(move || {
        let _ = tx_stc.send(Action::StopShare(1));
    });
    let tx_sex = actions.clone();
    let weak_sex = ui.as_weak();
    ui.on_set_share_exclude(move |on| {
        if let Some(u) = weak_sex.upgrade() {
            u.set_share_exclude(on);
        }
        let _ = tx_sex.send(Action::SetShareExclude(on));
    });
    let tx_dk = actions.clone();
    ui.on_toggle_desk(move || {
        let _ = tx_dk.send(Action::ToggleDesk);
    });
    let tx_dv = actions.clone();
    let weak_dv = ui.as_weak();
    ui.on_set_desk_vol(move |v| {
        let v = v.clamp(0.0, 1.0) * 2.0;
        let _ = tx_dv.send(Action::SetDeskVol(v));
        if let Some(u) = weak_dv.upgrade() {
            u.set_desk_vol_txt(format!("{} %", (v * 100.0).round() as i32).into());
        }
    });
    let tx_dm = actions.clone();
    let weak_dm = ui.as_weak();
    ui.on_toggle_desk_mute(move || {
        if let Some(u) = weak_dm.upgrade() {
            let next = !u.get_desk_muted();
            u.set_desk_muted(next);
            let _ = tx_dm.send(Action::SetDeskMuted(next));
        }
    });
    let tx_pc = actions.clone();
    ui.on_toggle_peer_cam(move |key| {
        if let Ok(id) = key.parse::<EndpointId>() {
            let _ = tx_pc.send(Action::TogglePeerCam(id));
        }
    });
    let tx = actions.clone();
    ui.on_export_backup(move || {
        let _ = tx.send(Action::ExportBackup);
    });
    let tx = actions.clone();
    ui.on_import_backup(move || {
        let _ = tx.send(Action::ImportBackup);
    });
    // Beta 2: salas con código y solicitudes de amigo
    let tx = actions.clone();
    ui.on_create_room(move || {
        let _ = tx.send(Action::CreateRoom);
    });
    let tx = actions.clone();
    ui.on_regen_room_code(move || {
        let _ = tx.send(Action::RegenerateRoomCode);
    });
    let tx = actions.clone();
    ui.on_toggle_room_lock(move || {
        let _ = tx.send(Action::ToggleRoomLock);
    });
    let tx = actions.clone();
    ui.on_join_room(move |code| {
        let _ = tx.send(Action::JoinRoom(code.into()));
    });
    let tx = actions.clone();
    ui.on_paste_and_join(move || {
        let _ = tx.send(Action::PasteAndJoin);
    });
    let tx = actions.clone();
    ui.on_approve_room_req(move |key| {
        if let Ok(id) = key.to_string().parse::<EndpointId>() {
            let _ = tx.send(Action::ApproveRoomReq(id));
        }
    });
    let tx = actions.clone();
    ui.on_reject_room_req(move |key| {
        if let Ok(id) = key.to_string().parse::<EndpointId>() {
            let _ = tx.send(Action::RejectRoomReq(id));
        }
    });
    let tx = actions.clone();
    ui.on_kick_peer(move |key| {
        if let Ok(id) = key.to_string().parse::<EndpointId>() {
            let _ = tx.send(Action::KickPeer(id));
        }
    });
    let tx = actions.clone();
    ui.on_transfer_host(move |key| {
        if let Ok(id) = key.to_string().parse::<EndpointId>() {
            let _ = tx.send(Action::TransferHost(id));
        }
    });
    let tx = actions.clone();
    ui.on_send_friend_req(move |key| {
        if let Ok(id) = key.to_string().parse::<EndpointId>() {
            let _ = tx.send(Action::SendFriendReq(id));
        }
    });
    let tx = actions.clone();
    ui.on_accept_friend_req(move |key| {
        if let Ok(id) = key.to_string().parse::<EndpointId>() {
            let _ = tx.send(Action::AcceptFriendReq(id));
        }
    });
    let tx = actions.clone();
    ui.on_decline_friend_req(move |key| {
        if let Ok(id) = key.to_string().parse::<EndpointId>() {
            let _ = tx.send(Action::DeclineFriendReq(id));
        }
    });
    // Beta 3: utilidades, archivos e imágenes P2P
    let tx = actions.clone();
    let ctl_ps = engine.ctl.clone();
    let weak_ps = ui.as_weak();
    ui.on_toggle_prevent_sleep(move || {
        let next = !ctl_ps.prevent_sleep.load(Ordering::Relaxed);
        let _ = tx.send(Action::SetPreventSleep(next));
        if let Some(u) = weak_ps.upgrade() {
            u.set_prevent_sleep(next);
        }
    });
    let tx = actions.clone();
    let store_rm = store.clone();
    let weak_rm = ui.as_weak();
    ui.on_toggle_remember_mute(move || {
        let next = !store_rm.lock().unwrap().settings.remember_mute;
        let _ = tx.send(Action::SetRememberMute(next));
        if let Some(u) = weak_rm.upgrade() {
            u.set_remember_mute(next);
        }
    });
    let weak_fs = ui.as_weak();
    ui.on_set_fullscreen(move |on| {
        if let Some(u) = weak_fs.upgrade() {
            u.window().set_fullscreen(on);
        }
    });
    let tx_rf = actions.clone();
    ui.on_respond_file_offer(move |id, choice| {
        let _ = tx_rf.send(Action::RespondFileOffer(
            id.max(0) as u64,
            choice.clamp(0, 2) as u8,
        ));
    });
    let tx_of = actions.clone();
    ui.on_open_file(move |path| {
        let _ = tx_of.send(Action::OpenFile(path.into()));
    });
    let tx_sf = actions.clone();
    ui.on_save_file_as(move |path, name| {
        let _ = tx_sf.send(Action::SaveFileAs(path.into(), name.into()));
    });
    let tx_pv = actions.clone();
    ui.on_preview_image(move |path| {
        let _ = tx_pv.send(Action::PreviewImage(path.into()));
    });
    let tx = actions.clone();
    let weak_mf = ui.as_weak();
    ui.on_set_max_file_mb(move |mb| {
        let clamped = mb.clamp(1, 2048);
        let _ = tx.send(Action::SetMaxFileMb(clamped as u32));
        if let Some(u) = weak_mf.upgrade() {
            u.set_max_file_mb(clamped);
        }
    });
    let tx = actions.clone();
    ui.on_test_output_tone(move || {
        let _ = tx.send(Action::TestOutputTone);
    });
    let tx = actions.clone();
    ui.on_send_clip_image(move || {
        let _ = tx.send(Action::SendClipboardImage);
    });
    let tx = actions.clone();
    ui.on_pick_send_file(move || {
        let _ = tx.send(Action::PickAndSendFile);
    });
    let tx = actions.clone();
    ui.on_cancel_transfer(move |id| {
        let _ = tx.send(Action::CancelTransfer(id.max(0) as u64));
    });
    let tx = actions.clone();
    ui.on_open_downloads(move || {
        let _ = tx.send(Action::OpenDownloadsFolder);
    });
    // Beta 4: MAREA Estudio, silenciar todos, bandeja, overlay y reset
    let tx = actions.clone();
    let weak_ma = ui.as_weak();
    ui.on_toggle_mute_all(move || {
        if let Some(u) = weak_ma.upgrade() {
            let next = !u.get_all_muted();
            u.set_all_muted(next);
            let _ = tx.send(Action::MuteAllPeers(next));
        }
    });
    let tx = actions.clone();
    let weak_cl = ui.as_weak();
    ui.on_toggle_confirm_leave(move || {
        if let Some(u) = weak_cl.upgrade() {
            let next = !u.get_confirm_leave();
            u.set_confirm_leave(next);
            let _ = tx.send(Action::SetConfirmLeave(next));
        }
    });
    let tx = actions.clone();
    let weak_jls = ui.as_weak();
    ui.on_toggle_join_leave_sounds(move || {
        if let Some(u) = weak_jls.upgrade() {
            let next = !u.get_join_leave_sounds();
            u.set_join_leave_sounds(next);
            let _ = tx.send(Action::SetJoinLeaveSounds(next));
        }
    });
    let tx = actions.clone();
    let weak_mn = ui.as_weak();
    ui.on_toggle_mute_notes(move || {
        if let Some(u) = weak_mn.upgrade() {
            let next = !u.get_mute_notes_in_call();
            u.set_mute_notes_in_call(next);
            let _ = tx.send(Action::SetMuteNotesInCall(next));
        }
    });
    let tx = actions.clone();
    let weak_ct = ui.as_weak();
    ui.on_toggle_close_to_tray(move || {
        if let Some(u) = weak_ct.upgrade() {
            let next = !u.get_close_to_tray();
            u.set_close_to_tray(next);
            let _ = tx.send(Action::SetCloseToTray(next));
        }
    });
    let tx = actions.clone();
    let weak_ov = ui.as_weak();
    ui.on_toggle_overlay(move || {
        if let Some(u) = weak_ov.upgrade() {
            let next = !u.get_overlay_enabled();
            u.set_overlay_enabled(next);
            let _ = tx.send(Action::SetOverlayEnabled(next));
        }
    });
    let tx = actions.clone();
    let weak_tt = ui.as_weak();
    ui.on_toggle_show_tooltips(move || {
        if let Some(u) = weak_tt.upgrade() {
            let next = !u.get_show_tooltips();
            u.set_show_tooltips(next);
            let _ = tx.send(Action::SetShowTooltips(next));
        }
    });
    let tx = actions.clone();
    ui.on_save_chat_prefs(move |open, width| {
        let _ = tx.send(Action::SetChatPrefs(open, width));
    });
    let tx = actions.clone();
    ui.on_reset_settings(move || {
        let _ = tx.send(Action::ResetSettings);
    });
    // Beta 5 QoL: últimas llamadas, favoritos, igualar volúmenes y PTT alternativo
    let tx = actions.clone();
    ui.on_redial(move |i| {
        let _ = tx.send(Action::Redial(i.max(0) as usize));
    });
    let tx = actions.clone();
    ui.on_toggle_friend_fav(move |name| {
        let _ = tx.send(Action::ToggleFriendFav(name.into()));
    });
    let tx = actions.clone();
    let weak_al = ui.as_weak();
    ui.on_toggle_auto_level(move || {
        if let Some(u) = weak_al.upgrade() {
            let next = !u.get_auto_level();
            u.set_auto_level(next);
            let _ = tx.send(Action::SetAutoLevel(next));
        }
    });
    let tx = actions.clone();
    let weak_pt = ui.as_weak();
    ui.on_toggle_ptt_toggle(move || {
        if let Some(u) = weak_pt.upgrade() {
            let next = !u.get_ptt_toggle();
            u.set_ptt_toggle(next);
            let _ = tx.send(Action::SetPttToggle(next));
        }
    });
    // ---- Beta 6 QoL: espera, SOLO, llamada en espera, ventana y juego ----
    let tx = actions.clone();
    let weak_hold = ui.as_weak();
    ui.on_toggle_hold(move || {
        if let Some(u) = weak_hold.upgrade() {
            let next = !u.get_hold_on();
            u.set_hold_on(next);
            let _ = tx.send(Action::ToggleHold);
        }
    });
    let tx = actions.clone();
    ui.on_toggle_solo(move |key| {
        if let Ok(id) = key.to_string().parse::<EndpointId>() {
            let _ = tx.send(Action::ToggleSolo(id));
        }
    });
    let tx = actions.clone();
    ui.on_answer_waiting(move || {
        let _ = tx.send(Action::AnswerWaiting);
    });
    let tx = actions.clone();
    ui.on_reject_waiting(move || {
        let _ = tx.send(Action::RejectWaiting);
    });
    // siempre encima: guarda, aplica Win32 y sincroniza el toggle de Ajustes
    let tx = actions.clone();
    let weak_top = ui.as_weak();
    ui.on_toggle_always_top(move || {
        if let Some(u) = weak_top.upgrade() {
            let next = !u.get_win_topmost();
            u.set_win_topmost(next);
            apply_topmost(next);
            let _ = tx.send(Action::SetAlwaysOnTop(next));
        }
    });
    // modo juego: combo de encima + overlay + compacto + avisos fuera (recordando lo previo)
    let tx = actions.clone();
    let weak_gm = ui.as_weak();
    let gaming_prev: Arc<Mutex<Option<(bool, bool, bool)>>> = Arc::new(Mutex::new(None));
    ui.on_toggle_gaming(move || {
        let Some(u) = weak_gm.upgrade() else { return };
        let next = !u.get_gaming_mode();
        u.set_gaming_mode(next);
        if next {
            *gaming_prev.lock().unwrap() = Some((
                u.get_overlay_enabled(),
                u.get_win_topmost(),
                u.get_mute_notes_in_call(),
            ));
            u.set_compact_mode(true);
            u.set_overlay_enabled(true);
            u.set_win_topmost(true);
            u.set_mute_notes_in_call(true);
            apply_topmost(true);
            let _ = tx.send(Action::SetOverlayEnabled(true));
            let _ = tx.send(Action::SetAlwaysOnTop(true));
            let _ = tx.send(Action::SetMuteNotesInCall(true));
            let _ = tx.send(Action::SetGamingMode(true));
        } else {
            let (ov, top, notes) = gaming_prev
                .lock()
                .unwrap()
                .take()
                .unwrap_or((false, false, false));
            u.set_compact_mode(false);
            u.set_overlay_enabled(ov);
            u.set_win_topmost(top);
            u.set_mute_notes_in_call(notes);
            apply_topmost(top);
            let _ = tx.send(Action::SetOverlayEnabled(ov));
            let _ = tx.send(Action::SetAlwaysOnTop(top));
            let _ = tx.send(Action::SetMuteNotesInCall(notes));
            let _ = tx.send(Action::SetGamingMode(false));
        }
    });
    // sonda «¿quién está?»
    let tx = actions.clone();
    ui.on_probe_presence(move || {
        let _ = tx.send(Action::ProbePresence);
    });
    // copiar el código COMPLETO de un amigo desde el menú contextual
    let tx = actions.clone();
    let store_cc = store.clone();
    ui.on_copy_friend_code(move |name| {
        let code = {
            let s = store_cc.lock().unwrap();
            s.friends
                .iter()
                .find(|f| *f.name == *name)
                .map(|f| f.id.clone())
                .unwrap_or_default()
        };
        if !code.is_empty() {
            let _ = tx.send(Action::CopyText(code));
        }
    });
    // presets
    let tx = actions.clone();
    ui.on_apply_preset(move |name| {
        let _ = tx.send(Action::ApplyPreset(name.into()));
    });
    let tx = actions.clone();
    let weak_sp = ui.as_weak();
    ui.on_save_preset(move |name| {
        if let Some(u) = weak_sp.upgrade() {
            let _ = tx.send(Action::SavePreset(name.into()));
            u.set_preset_name_typed("".into());
        }
    });
    let tx = actions.clone();
    ui.on_delete_preset(move |name| {
        let _ = tx.send(Action::DeletePreset(name.into()));
    });
    // restablecer SOLO una categoría de ajustes
    let tx = actions.clone();
    ui.on_reset_category(move |cat| {
        let _ = tx.send(Action::ResetCategory(cat.max(0) as u8));
    });
    // guía de primera vez
    let tx = actions.clone();
    let weak_wz = ui.as_weak();
    ui.on_wizard_finish(move || {
        if let Some(u) = weak_wz.upgrade() {
            u.set_wizard_open(false);
            let _ = tx.send(Action::FinishWizard);
        }
    });
    let tx = actions.clone();
    let weak_ws = ui.as_weak();
    ui.on_wizard_skip(move || {
        if let Some(u) = weak_ws.upgrade() {
            u.set_wizard_open(false);
            let _ = tx.send(Action::FinishWizard);
        }
    });
    let tx = actions.clone();
    ui.on_restart_wizard(move || {
        let _ = tx.send(Action::RestartWizard);
    });
    let tx = actions.clone();
    let weak_lang = ui.as_weak();
    ui.on_set_lang(move |code| {
        let is_es = code.eq_ignore_ascii_case("es");
        if let Some(u) = weak_lang.upgrade() {
            u.set_lang_es(is_es);
            u.global::<Lang>().set_es(is_es);
        }
        let _ = tx.send(Action::SetLang(if is_es { "es" } else { "en" }.into()));
    });
    // buscar en Ajustes (Beta 6 QoL): filtra secciones enteras por palabras clave
    let weak_search = ui.as_weak();
    ui.on_search_settings(move |q| {
        if let Some(u) = weak_search.upgrade() {
            let vis = crate::friends::settings_sections(&q);
            u.set_sec_profile_visible(vis[0]);
            u.set_sec_mic_visible(vis[1]);
            u.set_sec_keys_visible(vis[2]);
            u.set_sec_presets_visible(vis[3]);
            u.set_sec_overlay_visible(vis[4]);
            u.set_sec_behavior_visible(vis[5]);
            u.set_sec_diag_visible(vis[6]);
            let any = vis.iter().any(|v| *v);
            u.set_search_no_results(!any && q.trim() != "");
        }
    });
    // configuración del overlay (Beta 6 QoL)
    let tx = actions.clone();
    let weak_ov_cfg = ui.as_weak();
    ui.on_set_overlay_cfg(
        move |corner, alpha01, scale, monitor, ping, names, autohide| {
            if let Some(u) = weak_ov_cfg.upgrade() {
                let alpha = (alpha01.clamp(0.16, 1.0) * 255.0).round() as u8;
                u.set_ov_corner(corner.clamp(0, 3));
                u.set_ov_alpha(alpha01);
                u.set_ov_scale(scale.clamp(0, 2));
                u.set_ov_monitor(monitor.clamp(0, 1));
                u.set_ov_show_ping(ping);
                u.set_ov_show_names(names);
                u.set_ov_autohide(autohide);
                let _ = tx.send(Action::SetOverlayCfg(
                    corner.clamp(0, 3) as u8,
                    alpha,
                    scale.clamp(0, 2) as u8,
                    monitor.clamp(0, 1) as u8,
                    ping,
                    names,
                    autohide,
                ));
            }
        },
    );
    // ---- editar grupos guardados (Beta 6 QoL): modal con miembros ----
    let edit_members: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let store_eg = store.clone();
    let weak_eg = ui.as_weak();
    let em_open = edit_members.clone();
    ui.on_edit_group(move |name| {
        let members: Vec<String> = {
            let s = store_eg.lock().unwrap();
            s.groups
                .iter()
                .find(|g| *g.name == *name)
                .map(|g| g.members.clone())
                .unwrap_or_default()
        };
        *em_open.lock().unwrap() = members;
        if let Some(u) = weak_eg.upgrade() {
            u.set_edit_group_old(name.clone());
            u.set_edit_group_name(name);
            refresh_group_editor(&u, &store_eg, &em_open);
            u.set_edit_group_open(true);
        }
    });
    let store_ega = store.clone();
    let weak_ega = ui.as_weak();
    let em_add = edit_members.clone();
    ui.on_edit_group_add(move |friend_name| {
        let id = {
            let s = store_ega.lock().unwrap();
            s.friends
                .iter()
                .find(|f| *f.name == *friend_name)
                .map(|f| f.id.clone())
        };
        if let Some(id) = id {
            let mut m = em_add.lock().unwrap();
            if !m.contains(&id) {
                m.push(id);
            }
        }
        if let Some(u) = weak_ega.upgrade() {
            refresh_group_editor(&u, &store_ega, &em_add);
        }
    });
    let store_egr = store.clone();
    let weak_egr = ui.as_weak();
    let em_rm = edit_members.clone();
    ui.on_edit_group_remove(move |friend_name| {
        let id = {
            let s = store_egr.lock().unwrap();
            s.friends
                .iter()
                .find(|f| *f.name == *friend_name)
                .map(|f| f.id.clone())
        };
        if let Some(id) = id {
            em_rm.lock().unwrap().retain(|m| *m != id);
        }
        if let Some(u) = weak_egr.upgrade() {
            refresh_group_editor(&u, &store_egr, &em_rm);
        }
    });
    let tx = actions.clone();
    let weak_sgp = ui.as_weak();
    let em_save = edit_members.clone();
    ui.on_save_group(move || {
        let Some(u) = weak_sgp.upgrade() else { return };
        let old = u.get_edit_group_old().to_string();
        let new_name = u.get_edit_group_name().to_string();
        let members = em_save.lock().unwrap().clone();
        u.set_edit_group_open(false);
        if old.is_empty() {
            return;
        }
        let _ = tx.send(Action::EditGroup(old, new_name, members));
    });
    // Bandeja del sistema (Beta 6 QoL: icono dinámico, controles rápidos y
    // contestar/rechazar desde el menú del icono).
    let ctl_tray = engine.ctl.clone();
    let eng_tray_deafen = engine.clone();
    let store_close = store.clone();
    let weak_tray_show = ui.as_weak();
    let weak_tray_quit = ui.as_weak();
    let tx_tray_quit = actions.clone();
    let eng_tray = engine.clone();
    let store_tray = store.clone();
    crate::tray::start(
        ctl_tray,
        store_tray,
        actions.clone(),
        move |muted| eng_tray.mute_cue(muted),
        move |deafened| eng_tray_deafen.deafen_cue(deafened),
        move || {
            let w = weak_tray_show.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(u) = w.upgrade() {
                    let _ = u.show();
                    restore_window_win32();
                }
            });
        },
        move || {
            let w = weak_tray_quit.clone();
            let tx = tx_tray_quit.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(u) = w.upgrade() {
                    // Guardar el estado de la ventana antes de salir por bandeja.
                    let sz = u.window().size();
                    let pos = u.window().position();
                    if sz.width >= 200 && sz.height >= 200 && pos.x > -20000 && pos.y > -20000 {
                        let _ = tx.send(Action::SaveWindowState(sz.width, sz.height, pos.x, pos.y));
                    }
                    let _ = u.hide();
                }
                let _ = slint::quit_event_loop();
            });
        },
    );
    let weak_close = ui.as_weak();
    let tx_close = actions.clone();
    ui.window().on_close_requested(move || {
        // Recordar tamaño y posición de la ventana (Beta 5 QoL).
        if let Some(u) = weak_close.upgrade() {
            let sz = u.window().size();
            let pos = u.window().position();
            if sz.width >= 200 && sz.height >= 200 && pos.x > -20000 && pos.y > -20000 {
                let _ = tx_close.send(Action::SaveWindowState(sz.width, sz.height, pos.x, pos.y));
            }
        }
        let keep_in_tray = store_close.lock().unwrap().settings.close_to_tray;
        if keep_in_tray && !crate::tray::was_quit_requested() {
            if let Some(u) = weak_close.upgrade() {
                let _ = u.hide();
            }
            trim_working_set();
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            crate::tray::request_quit();
            slint::CloseRequestResponse::HideWindow
        }
    });
    let weak_scr = ui.as_weak();
    ui.on_open_call_screen(move || {
        if let Some(u) = weak_scr.upgrade() {
            u.set_screen(1);
            u.set_unread_chat(0);
        }
    });

    // dispositivos: actualiza al instante la UI y cambia el motor por NOMBRE
    let tx = actions.clone();
    let eng = engine.clone();
    let weak_in = ui.as_weak();
    ui.on_set_input(move |sel| {
        let s = sel.to_string();
        let name = if s.starts_with("Predeterminado") || s.is_empty() {
            None
        } else {
            Some(s)
        };
        let out = eng.current_output();
        eng.set_devices(name.clone(), out.clone());
        if let Some(u) = weak_in.upgrade() {
            u.set_in_name(format_dev_label(&name, true).into());
        }
        let _ = tx.send(Action::SetDevices(name, out));
    });
    let tx = actions.clone();
    let eng = engine.clone();
    let weak_out = ui.as_weak();
    ui.on_set_output(move |sel| {
        let s = sel.to_string();
        let name = if s.starts_with("Predeterminado") || s.is_empty() {
            None
        } else {
            Some(s)
        };
        let input = eng.current_input();
        eng.set_devices(input.clone(), name.clone());
        if let Some(u) = weak_out.upgrade() {
            u.set_out_name(format_dev_label(&name, false).into());
        }
        let _ = tx.send(Action::SetDevices(input, name));
    });
    let eng_ref = engine.clone();
    let weak_ref = ui.as_weak();
    ui.on_refresh_devices(move || {
        if let Some(u) = weak_ref.upgrade() {
            refresh_devices(&u, &eng_ref);
        }
    });

    // cerrar avisos a mano
    let weak = ui.as_weak();
    let notes_l = notes.clone();
    ui.on_dismiss_note(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let i = i.max(0) as usize;
        let mut l = notes_l.lock().unwrap();
        if i < l.len() {
            l.remove(i);
            if let Some(m) = ui.get_notes().as_any().downcast_ref::<VecModel<NoteRow>>() {
                let _ = m.remove(i);
            }
        }
    });

    // ---- hilo de eventos de la lógica hacia la interfaz ----
    let weak = ui.as_weak();
    let store_p = store.clone();
    let peers_p = peers.clone();
    let probes_p = probes.clone();
    let notes_l2 = notes.clone();
    let call_start_p = call_start.clone();
    let my_id_slot: Arc<Mutex<Option<EndpointId>>> = Arc::new(Mutex::new(None));
    let my_id_ev = my_id_slot.clone();
    let actions_ev = actions.clone();
    std::thread::Builder::new()
        .name("eventos-ui".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            while let Ok(e) = ui_rx.recv() {
                if let UiEvent::MyCode(ref c) = e {
                    if let Ok(parsed) = c.parse::<EndpointId>() {
                        *my_id_ev.lock().unwrap() = Some(parsed);
                    }
                }
                let weak = weak.clone();
                let store = store_p.clone();
                let peers = peers_p.clone();
                let probes = probes_p.clone();
                let notes = notes_l2.clone();
                let call_start = call_start_p.clone();
                let actions = actions_ev.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = weak.upgrade() else { return };
                    apply(
                        &ui,
                        &store,
                        &peers,
                        &probes,
                        &notes,
                        &call_start,
                        &actions,
                        e,
                    );
                });
            }
        })
        .unwrap();

    // ---- hilo de vídeo recibido (Beta 0.11 · fase 4) ----
    // Pinta los mosaicos SOLO cuando llega un frame nuevo (contador `gen` por
    // carril y persona), con caché de `slint::Image` por (par, carril, gen),
    // tope ~30 fps para no saturar CPU en software y liberación de RAM al parar.
    {
        let weak = ui.as_weak();
        let peers_v = peers.clone();
        let ctl_v = engine.ctl.clone();
        std::thread::Builder::new()
            .name("video-ui".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                let mut seen: std::collections::HashMap<(EndpointId, u8), u64> =
                    std::collections::HashMap::new();
                let mut tiles: Vec<crate::video::RxFrame> = Vec::new();
                let mut was_in_call = false;
                let mut had_tiles = false;
                let mut last_push = Instant::now() - Duration::from_secs(1);
                let mut dirty = false;
                loop {
                    let in_call = ctl_v.in_call.load(Ordering::Relaxed);
                    if in_call {
                        was_in_call = true;
                        let frames = crate::video::collect_changed(&peers_v, &mut seen);
                        if !frames.is_empty() {
                            dirty = true;
                            for f in frames {
                                if f.w == 0 || f.rgb.is_empty() {
                                    tiles.retain(|t| !(t.id == f.id && t.lane == f.lane));
                                } else {
                                    match tiles
                                        .iter_mut()
                                        .find(|t| t.id == f.id && t.lane == f.lane)
                                    {
                                        Some(t) => *t = f,
                                        None => tiles.push(f),
                                    }
                                }
                            }
                        }
                        if !tiles.is_empty() {
                            let live_ids: Vec<EndpointId> = peers_v
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .keys()
                                .copied()
                                .collect();
                            let before_len = tiles.len();
                            tiles.retain(|t| live_ids.contains(&t.id) && !t.cam_hidden);
                            if tiles.len() != before_len {
                                dirty = true;
                            }
                        }
                        // Coalescing ~60 fps: instantáneo y fluido (memcpy + caché por gen).
                        let push_now = dirty
                            && (tiles.is_empty()
                                || last_push.elapsed() >= Duration::from_millis(16));
                        if push_now {
                            dirty = false;
                            last_push = Instant::now();
                            if tiles.is_empty() {
                                if had_tiles {
                                    had_tiles = false;
                                    let weak = weak.clone();
                                    let _ = slint::invoke_from_event_loop(move || {
                                        clear_video_ui_cache();
                                        let Some(ui) = weak.upgrade() else { return };
                                        ui.set_video_tiles(ModelRc::new(VecModel::from(Vec::<
                                            VideoTile,
                                        >::new(
                                        ))));
                                        ui.set_video_imgs(ModelRc::new(VecModel::from(Vec::<
                                            slint::Image,
                                        >::new(
                                        ))));
                                        ui.set_video_expanded(false);
                                        if ui.get_video_fullscreen() {
                                            ui.set_video_fullscreen(false);
                                            ui.window().set_fullscreen(false);
                                        }
                                    });
                                    trim_working_set();
                                }
                            } else {
                                had_tiles = true;
                                tiles.sort_by(|a, b| {
                                    (a.lane as u8, a.name.as_str())
                                        .cmp(&(b.lane as u8, b.name.as_str()))
                                });
                                let list = tiles.clone(); // solo clona Arcs (8 B c/u)
                                let weak = weak.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    let Some(ui) = weak.upgrade() else { return };
                                    let (rows, imgs) = build_video_models(&list);
                                    ui.set_video_tiles(ModelRc::new(VecModel::from(rows)));
                                    ui.set_video_imgs(ModelRc::new(VecModel::from(imgs)));
                                });
                            }
                        }
                    } else if was_in_call {
                        was_in_call = false;
                        dirty = false;
                        seen.clear();
                        tiles.clear();
                        if had_tiles {
                            had_tiles = false;
                            let weak = weak.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                clear_video_ui_cache();
                                let Some(ui) = weak.upgrade() else { return };
                                ui.set_video_tiles(ModelRc::new(VecModel::from(
                                    Vec::<VideoTile>::new(),
                                )));
                                ui.set_video_imgs(ModelRc::new(VecModel::from(
                                    Vec::<slint::Image>::new(),
                                )));
                                ui.set_video_expanded(false);
                                if ui.get_video_fullscreen() {
                                    ui.set_video_fullscreen(false);
                                    ui.window().set_fullscreen(false);
                                }
                            });
                        }
                        trim_working_set();
                    }
                    if in_call {
                        let wait = if dirty {
                            Duration::from_millis(16)
                        } else {
                            Duration::from_millis(120)
                        };
                        crate::video::wait_picture(wait);
                    } else {
                        std::thread::sleep(Duration::from_millis(450));
                    }
                }
            })
            .unwrap();
    }

    // ---- hilo de refresco (se pausa por completo y libera RAM al minimizar) ----
    let weak = ui.as_weak();
    let ctl = engine.ctl.clone();
    let store_q = store.clone();
    let peers_q = peers;
    let probes_q = probes;
    let recon_q = recon;
    let notes_q = notes.clone();
    let call_start_q = call_start.clone();
    let engine_q = engine.clone();
    let dev_cache: Arc<Mutex<(Vec<String>, Vec<String>)>> =
        Arc::new(Mutex::new((Vec::new(), Vec::new())));
    let my_id_q = my_id_slot;
    std::thread::Builder::new()
        .name("refresco-ui".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            let mut tick: u32 = 0;
            let mut was_minimized = false;
            let mut idle_ticks: u32 = 0;
            let mut last_flags = ui_flags(&ctl);
            let mut did_startup_trim = false;
            let mut test_quiet_ticks: u32 = 0;
            let mut last_tray_kind: u8 = 255;
            let mut last_speak: Instant = Instant::now();
            let mut pushed_ov_cfg: Option<crate::overlay::OverlayCfg> = None;
            let mut ov_was_on = false;
            let mut was_in_call = false;
            let boot_at = Instant::now();
            loop {
                let t_iter = Instant::now(); // Beta 0.11: período real del refresco (Modo Debug)
                if !did_startup_trim && boot_at.elapsed() >= Duration::from_secs(2) {
                    did_startup_trim = true;
                    trim_working_set();
                }
                let minimized = is_window_minimized();
                if minimized
                    && !ctl.in_call.load(Ordering::Relaxed)
                    && !ctl.ringing.load(Ordering::Relaxed)
                {
                    if !was_minimized {
                        was_minimized = true;
                        trim_working_set();
                    }
                    // El icono de la bandeja vuelve a reposo tras colgar.
                    let kind = crate::tray::icon_kind(
                        false,
                        ctl.mic_muted.load(Ordering::Relaxed),
                        false,
                    );
                    if kind != last_tray_kind {
                        last_tray_kind = kind;
                        crate::tray::set_state(kind, None);
                    }
                    // La red vuelve a tocar páginas: se devuelven cada minuto.
                    idle_ticks += 1;
                    if idle_ticks.is_multiple_of(600) {
                        trim_working_set();
                    }
                    // Minimizada: no tocar la UI ni enumerar dispositivos (0 FPS de impacto).
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
                was_minimized = false;

                let in_call = ctl.in_call.load(Ordering::Relaxed);
                let test = ctl.test.load(Ordering::Relaxed);
                let ringing = ctl.ringing.load(Ordering::Relaxed);
                if was_in_call && !in_call {
                    // Al colgar: devolver al SO la memoria de AEC3, Opus y vídeo.
                    trim_working_set();
                }
                was_in_call = in_call;

                // Bandeja (Beta 6 QoL): icono dinámico + aviso de Windows si llaman
                // con la ventana minimizada u oculta.
                let kind = crate::tray::icon_kind(in_call, ctl.mic_muted.load(Ordering::Relaxed), ringing);
                if kind != last_tray_kind || ringing {
                    last_tray_kind = kind;
                    let balloon = if ringing {
                        Some(("WalkieRust".into(), "Te están llamando: clic derecho en el icono para contestar o rechazar.".into()))
                    } else {
                        None
                    };
                    crate::tray::set_state(kind, balloon);
                }
                let has_errs = errs_rx.try_recv().ok();
                let mut errs = Vec::new();
                if let Some(first) = has_errs {
                    errs.push(first);
                    errs.extend(std::iter::from_fn(|| errs_rx.try_recv().ok()));
                }
                let notes_empty = notes_q.lock().unwrap().is_empty();
                let check_devs = tick.is_multiple_of(10); // cada ~2-3 s en Ajustes (y siempre sincroniza nombre)
                let need_fast = in_call || test;
                // Beta 5 QoL: renovar «visto hace X» y chips EN LLAMADA cada ~36 s
                // (0 sondeo de red: solo datos locales que ya están en memoria).
                let refresh_due = tick.is_multiple_of(120);
                // Beta 0.11: con el panel de diagnóstico abierto no hay reposo total.
                let dbg_panel_open = DBG_OPEN.load(Ordering::Relaxed);

                // En reposo (sin llamada ni prueba de micro), refresco mucho más espaciado.
                if !need_fast && errs.is_empty() && notes_empty && !check_devs && !refresh_due
                    && !dbg_panel_open
                    && ui_flags(&ctl) == last_flags
                {
                    tick = tick.wrapping_add(1);
                    sleep_until_change(&ctl, last_flags, 300);
                    continue;
                }

                let rows = if in_call {
                    let my_id_opt = *my_id_q.lock().unwrap();
                    snapshot(&peers_q, &recon_q, &store_q, &ctl, my_id_opt.as_ref())
                } else {
                    Vec::new()
                };
                // Actualizar overlay ligero sobre el juego (0 locks cuando está apagado).
                let ov_on = in_call && ctl.overlay_enabled.load(Ordering::Relaxed);
                if ov_on {
                    ov_was_on = true;
                    let (ping_txt, ov_rows, any_speaking) = {
                        let g = peers_q.lock().unwrap();
                        let min_ping = g
                            .values()
                            .map(|p| p.ping)
                            .fold(f64::INFINITY, f64::min);
                        let ptxt = if min_ping.is_finite() && min_ping > 0.0 {
                            format!("{min_ping:.0} ms")
                        } else {
                            "E2E".into()
                        };
                        let rs: Vec<(String, bool)> = g
                            .values()
                            .map(|p| (p.name.clone(), p.level > 0.02 && !p.muted))
                            .collect();
                        let speak = rs.iter().any(|(_, s)| *s)
                            || (!ctl.mic_muted.load(Ordering::Relaxed) && ctl.mic_level() > 0.02);
                        (ptxt, rs, speak)
                    };
                    if any_speaking {
                        last_speak = Instant::now();
                    }
                    // auto-ocultar + config del overlay solo si está activo
                    let (autohide, cfg) = {
                        let s = store_q.lock().unwrap();
                        (
                            s.settings.ov_autohide,
                            crate::overlay::OverlayCfg::from_settings(
                                s.settings.ov_corner,
                                s.settings.ov_alpha,
                                s.settings.ov_scale,
                                s.settings.ov_monitor,
                                s.settings.ov_show_ping,
                                s.settings.ov_show_names,
                            ),
                        )
                    };
                    if pushed_ov_cfg.as_ref() != Some(&cfg) {
                        pushed_ov_cfg = Some(cfg.clone());
                        crate::overlay::set_cfg(cfg);
                    }
                    let visible = !autohide || last_speak.elapsed() < Duration::from_secs(10);
                    crate::overlay::update(crate::overlay::OverlayState {
                        visible,
                        ping_txt,
                        muted: ctl.mic_muted.load(Ordering::Relaxed),
                        deafened: ctl.deafened.load(Ordering::Relaxed),
                        rows: ov_rows,
                    });
                } else if ov_was_on {
                    ov_was_on = false;
                    crate::overlay::update(crate::overlay::OverlayState::default());
                }
                last_flags = ui_flags(&ctl);
                let level = if need_fast { ctl.mic_level() } else { 0.0 };
                let peak = if test { get_f32(&ctl.mic_peak) } else { 0.0 };
                let muted = ctl.mic_muted.load(Ordering::Relaxed);
                let deaf = ctl.deafened.load(Ordering::Relaxed);
                let ptt = ctl.ptt.load(Ordering::Relaxed);
                let thr = get_f32(&ctl.threshold);
                let mic_hint: String = if test {
                    if peak > 0.98 {
                        test_quiet_ticks = 0;
                        "Aviso: el micro satura (baja la ganancia en Windows).".into()
                    } else if peak < 0.004 {
                        test_quiet_ticks = test_quiet_ticks.saturating_add(1);
                        if test_quiet_ticks >= 16 {
                            "Aviso: casi no entra voz (revisa qué micro has elegido).".into()
                        } else {
                            "Habla normal para comprobar el nivel.".into()
                        }
                    } else {
                        test_quiet_ticks = 0;
                        "Nivel correcto: te oyes por tu salida.".into()
                    }
                } else {
                    test_quiet_ticks = 0;
                    String::new()
                };
                let n = rows.len();
                tick = tick.wrapping_add(1);
                let weak = weak.clone();
                let notes = notes_q.clone();
                let call_start = call_start_q.clone();
                let engine = engine_q.clone();
                let dev_cache = dev_cache.clone();
                let store_r = store_q.clone();
                let peers_r = peers_q.clone();
                let probes_r = probes_q.clone();
                let refresh_now = refresh_due;
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = weak.upgrade() else { return };
                    expire_notes(&ui, &notes);
                    for e in errs {
                        push_note(&ui, &notes, e, false);
                    }
                    if refresh_now && ui.get_screen() != 2 {
                        refresh_friends(&ui, &store_r, &peers_r, &probes_r);
                        refresh_recents(&ui, &store_r);
                    }
                    ui.set_mic_level(level.min(1.0));
                    ui.set_mic_muted(muted);
                    ui.set_deafened(deaf);
                    ui.set_ptt_active(ptt);
                    ui.set_mic_test(test);
                    ui.set_mic_test_hint(mic_hint.into());
                    ui.set_n_parts(n as i32);
                    // aviso de "estás silenciado"
                    let warn = ui.get_in_call() && muted && level > thr.max(0.015);
                    ui.set_mute_warn(warn);
                    // duración de la llamada
                    let start = *call_start.lock().unwrap();
                    if let Some(s) = start {
                        let d = s.elapsed().as_secs();
                        ui.set_duration(format!("{:02}:{:02}", d / 60, d % 60).into());
                    } else {
                        ui.set_duration("".into());
                    }
                    if in_call || ui.get_parts().row_count() > 0 {
                        update_parts(&ui, &rows);
                    }
                    // Solo refrescar lista de dispositivos en Ajustes o en llamada
                    // (panel de conmutación rápida, Beta 6 QoL) y si cambió.
                    if check_devs && (ui.get_screen() == 2 || ui.get_in_call()) {
                        load_devices_cached(&ui, &engine, Some(dev_cache.clone()));
                    }
                });
                // Beta 0.11 · Modo Debug: período real de este ciclo al anillo
                // de métricas (trabajo + descanso; no-op con el modo apagado).
                let sleep_ms = if need_fast { 120.0 } else { 250.0 };
                crate::diag::note_ui_tick(t_iter.elapsed().as_millis() as f32 + sleep_ms);
                // Refresco del panel de diagnóstico (cada ~0,5 s solo si existe).
                if tick.is_multiple_of(4) && dbg_panel_open {
                    if let Some(snap) = crate::diag::panel_snapshot() {
                        let _ = slint::invoke_from_event_loop(move || {
                            update_debug_panel(snap);
                        });
                    }
                }
                sleep_until_change(&ctl, last_flags, if need_fast { 120 } else { 250 });
            }
        })
        .unwrap();

    // Auto-actualización: muestra estado al descargar/verificar y un aviso
    // visible antes de reiniciar para que nunca parezca un crash (fix 9.1).
    let update_timer = slint::Timer::default();
    let update_go = std::rc::Rc::new(std::cell::RefCell::new(slint::Timer::default()));
    {
        fn start_install(
            ui: &MainWindow,
            version: &str,
            go_timer: &std::rc::Rc<std::cell::RefCell<slint::Timer>>,
        ) {
            ui.set_update_version("".into());
            ui.set_update_installing(true);
            ui.set_update_status(format!("Instalando la versión {version} y reiniciando…").into());
            let weak = ui.as_weak();
            go_timer.borrow().start(
                slint::TimerMode::SingleShot,
                std::time::Duration::from_millis(850),
                move || match crate::update::install() {
                    Ok(()) => {
                        let _ = slint::quit_event_loop();
                    }
                    Err(e) => {
                        crate::log::error(&format!("actualización: {e}"));
                        if let Some(u) = weak.upgrade() {
                            u.set_update_installing(false);
                            u.set_update_status("".into());
                        }
                    }
                },
            );
        }
        let weak = ui.as_weak();
        let go_cb = update_go.clone();
        ui.on_apply_update(move || {
            if let Some(ui) = weak.upgrade() {
                let v = ui.get_update_version().to_string();
                let ver = if v.is_empty() {
                    crate::update::ready_version().unwrap_or_else(|| "nueva".into())
                } else {
                    v
                };
                start_install(&ui, &ver, &go_cb);
            }
        });
        let weak = ui.as_weak();
        let opened = std::time::Instant::now();
        let mut seen = false;
        let go_tm = update_go.clone();
        update_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(500),
            move || {
                let Some(ui) = weak.upgrade() else { return };
                if !ui.get_update_installing() {
                    let st = crate::update::status_text().unwrap_or_default();
                    if ui.get_update_status().as_str() != st.as_str() {
                        ui.set_update_status(st.into());
                    }
                }
                if seen {
                    return;
                }
                let Some(version) = crate::update::ready_version() else {
                    return;
                };
                seen = true;
                let busy = ui.get_in_call() || ui.get_incoming() || ui.get_screen() == 1;
                if opened.elapsed() < std::time::Duration::from_secs(20) && !busy {
                    start_install(&ui, &version, &go_tm);
                } else {
                    ui.set_update_version(version.into());
                }
            },
        );
    }

    if let Err(e) = ui.run() {
        crate::log::error(&format!("interfaz: {e:#}"));
    }
}

/// Estados que un botón o atajo cambia y la interfaz debe reflejar ya.
fn ui_flags(ctl: &crate::audio::Ctl) -> [bool; 4] {
    [&ctl.mic_muted, &ctl.deafened, &ctl.ptt, &ctl.test].map(|f| f.load(Ordering::Relaxed))
}

/// Duerme hasta `max_ms`, revisando cambios cada 50 ms en vez de 15 ms (3,3× menos despertares en reposo).
fn sleep_until_change(ctl: &crate::audio::Ctl, seen: [bool; 4], max_ms: u64) {
    let start = Instant::now();
    let step = Duration::from_millis(50);
    while start.elapsed() < Duration::from_millis(max_ms) && ui_flags(ctl) == seen {
        let rem = Duration::from_millis(max_ms).saturating_sub(start.elapsed());
        std::thread::sleep(rem.min(step));
    }
}

fn label(key: &str) -> SharedString {
    if key.is_empty() {
        "—".into()
    } else {
        key.into()
    }
}

fn initial_of(name: &str) -> SharedString {
    match name.chars().next() {
        Some(c) => c.to_uppercase().collect::<String>().into(),
        None => "?".into(),
    }
}

#[allow(clippy::too_many_arguments)] // puente de eventos de la app: ya firmado así desde Dev; agruparlo no aporta
fn apply(
    ui: &MainWindow,
    store: &Arc<Mutex<Store>>,
    peers: &Peers,
    probes: &crate::friends::Probes,
    notes: &NotesList,
    call_start: &Arc<Mutex<Option<Instant>>>,
    actions: &UnboundedSender<Action>,
    e: UiEvent,
) {
    match e {
        UiEvent::MyCode(c) => {
            ui.set_my_code(c.into());
        }
        UiEvent::Status(s) => ui.set_call_status(s.into()),
        UiEvent::Note(text, strong) => {
            let muted_notes = ui.get_in_call() && ui.get_mute_notes_in_call() && !strong;
            if !muted_notes {
                push_note(ui, notes, text, strong);
            }
        }
        UiEvent::Incoming(show, name, count) => {
            ui.set_incoming(show);
            ui.set_incoming_initial(
                name.chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default()
                    .into(),
            );
            ui.set_incoming_name(name.into());
            ui.set_incoming_count(count as i32);
            if show {
                flash_taskbar();
            }
        }
        UiEvent::CallStarted => {
            ui.set_in_call(true);
            *call_start.lock().unwrap() = Some(Instant::now());
            refresh_friends(ui, store, peers, probes);
        }
        UiEvent::CallEnded => {
            ui.set_in_call(false);
            ui.set_compact_mode(false);
            // La espera no debe quedarse encendida para la próxima llamada.
            ui.set_hold_on(false);
            ui.set_confirm_leave_open(false);
            ui.set_all_muted(false);
            ui.set_n_parts(0);
            ui.set_duration("".into());
            ui.set_mute_warn(false);
            // Beta 0.11: al colgar muere también todo lo compartido (fases 3–5)
            ui.set_share_screen_on(false);
            ui.set_share_camera_on(false);
            ui.set_share_desk_on(false);
            ui.set_share_src_txt("".into());
            ui.set_share_dialog_open(false);
            ui.set_cam_dialog_open(false);
            ui.set_video_tiles(ModelRc::new(VecModel::from(Vec::<VideoTile>::new())));
            ui.set_video_imgs(ModelRc::new(VecModel::from(Vec::<slint::Image>::new())));
            ui.set_video_expanded(false);
            if ui.get_video_fullscreen() {
                ui.set_video_fullscreen(false);
                ui.window().set_fullscreen(false);
            }
            ui.set_file_offers(ModelRc::new(VecModel::from(Vec::<OfferRow>::new())));
            ui.set_preview_open(false);
            *call_start.lock().unwrap() = None;
            crate::overlay::update(crate::overlay::OverlayState::default());
            if let Some(m) = ui.get_parts().as_any().downcast_ref::<VecModel<PartRow>>() {
                while m.row_count() > 0 {
                    let _ = m.remove(0);
                }
            }
            refresh_friends(ui, store, peers, probes);
            refresh_recents(ui, store);
            trim_working_set();
            // Beta 0.11 · Call Quality Summary (§3.8): con el Modo Debug activo
            // y el ajuste pedido, el panel se abre solo con el resumen de la
            // llamada que acaba de terminar.
            if crate::diag::enabled() && store.lock().unwrap().settings.dbg_auto_summary {
                show_debug_panel(actions);
            }
        }
        UiEvent::Chat { from, text, mine } => {
            if let Some(m) = ui.get_chat().as_any().downcast_ref::<VecModel<ChatRow>>() {
                // Hora LOCAL del usuario (antes: UTC, 1–2 h atrasada) — bug-hunt beta7, A-4.
                let (h, mi) = crate::log::local_hhmm();
                let time = format!("{h:02}:{mi:02}");
                m.push(ChatRow {
                    from: from.into(),
                    text: text.into(),
                    time: time.into(),
                    mine,
                    is_file: false,
                    is_image: false,
                    file_name: "".into(),
                    file_size: "".into(),
                    file_path: "".into(),
                });
            }
            if !mine && ui.get_screen() != 1 {
                ui.set_unread_chat(ui.get_unread_chat() + 1);
            }
        }
        UiEvent::ChatCleared => {
            ui.set_unread_chat(0);
            ui.set_file_offers(ModelRc::new(VecModel::from(Vec::<OfferRow>::new())));
            ui.set_preview_open(false);
            if let Some(m) = ui.get_chat().as_any().downcast_ref::<VecModel<ChatRow>>() {
                while m.row_count() > 0 {
                    let _ = m.remove(0);
                }
            }
        }
        UiEvent::Friends => refresh_friends(ui, store, peers, probes),
        UiEvent::Groups => refresh_groups(ui, store),
        UiEvent::Recents => refresh_recents(ui, store),
        UiEvent::ClearAddInputs => {
            ui.set_add_code_text("".into());
            ui.set_add_name_text("".into());
        }
        UiEvent::FillAddCode(code) => {
            ui.set_add_code_text(code.into());
        }
        UiEvent::RoomInfo {
            active,
            is_host,
            locked,
            code,
        } => {
            ui.set_room_active(active);
            ui.set_room_is_host(is_host);
            ui.set_room_locked(locked);
            ui.set_room_code(code.into());
            if !active {
                ui.set_room_info_open(false);
            }
        }
        UiEvent::RoomReqs(list) => {
            let has = !list.is_empty();
            let rows: Vec<ReqRow> = list
                .into_iter()
                .map(|(id, name)| ReqRow {
                    id: id.into(),
                    name: name.into(),
                })
                .collect();
            ui.set_room_reqs(ModelRc::new(VecModel::from(rows)));
            if has {
                flash_taskbar();
            }
        }
        UiEvent::FriendReqs(list) => {
            let has = !list.is_empty();
            let rows: Vec<ReqRow> = list
                .into_iter()
                .map(|(id, name)| ReqRow {
                    id: id.into(),
                    name: name.into(),
                })
                .collect();
            ui.set_friend_reqs(ModelRc::new(VecModel::from(rows)));
            if has {
                flash_taskbar();
            }
        }
        UiEvent::RoomAwaiting(show, text) => {
            ui.set_room_awaiting(show);
            ui.set_room_awaiting_text(text.into());
        }
        UiEvent::Transfer {
            id,
            name,
            kind,
            sent,
            total,
            done,
            failed,
            incoming,
        } => {
            if let Some(m) = ui
                .get_transfers()
                .as_any()
                .downcast_ref::<VecModel<XferRow>>()
            {
                let id_i = id as i32;
                let existing =
                    (0..m.row_count()).find(|&i| m.row_data(i).is_some_and(|r| r.id == id_i));
                if done || failed {
                    if let Some(idx) = existing {
                        let _ = m.remove(idx);
                    }
                } else {
                    let pct = if total > 0 {
                        (sent as f32 / total as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let dir = if incoming { "↓" } else { "↑" };
                    let tag = if kind == "image" { "IMG" } else { "ARCH" };
                    let label = format!("{dir} [{tag}] {name} · {:.0}%", pct * 100.0);
                    let row = XferRow {
                        id: id_i,
                        label: label.into(),
                        progress: pct,
                    };
                    if let Some(idx) = existing {
                        m.set_row_data(idx, row);
                    } else {
                        m.push(row);
                    }
                }
            }
        }
        UiEvent::IncomingFileOffer {
            id,
            from,
            name,
            size_txt,
            kind,
            over_limit,
        } => {
            if let Some(m) = ui
                .get_file_offers()
                .as_any()
                .downcast_ref::<VecModel<OfferRow>>()
            {
                m.push(OfferRow {
                    id: id as i32,
                    from: from.into(),
                    name: name.into(),
                    size_txt: size_txt.into(),
                    is_image: kind == "image",
                    over_limit,
                });
            }
            if ui.get_screen() != 1 {
                ui.set_unread_chat(ui.get_unread_chat() + 1);
            }
            flash_taskbar();
        }
        UiEvent::RemoveFileOffer(id) => {
            if let Some(m) = ui
                .get_file_offers()
                .as_any()
                .downcast_ref::<VecModel<OfferRow>>()
            {
                let id_i = id as i32;
                if let Some(idx) =
                    (0..m.row_count()).find(|&i| m.row_data(i).is_some_and(|r| r.id == id_i))
                {
                    let _ = m.remove(idx);
                }
            }
        }
        UiEvent::ImagePreview { name, w, h, rgb } => {
            if w > 0 && h > 0 && rgb.len() >= (w * h * 3) as usize {
                let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(w, h);
                for (i, p) in buf.make_mut_slice().iter_mut().enumerate() {
                    *p = slint::Rgb8Pixel::new(rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2]);
                }
                ui.set_preview_name(name.into());
                ui.set_preview_img(slint::Image::from_rgb8(buf));
                ui.set_preview_open(true);
            }
        }
        UiEvent::ChatFile {
            from,
            name,
            size_txt,
            kind,
            path,
            mine,
        } => {
            if let Some(m) = ui.get_chat().as_any().downcast_ref::<VecModel<ChatRow>>() {
                let (h, mi) = crate::log::local_hhmm();
                let time = format!("{h:02}:{mi:02}");
                let is_image = kind == "image";
                let tag = if is_image { "[Imagen]" } else { "[Archivo]" };
                let text = format!("{tag} {name} ({size_txt})");
                m.push(ChatRow {
                    from: from.into(),
                    text: text.into(),
                    time: time.into(),
                    mine,
                    is_file: true,
                    is_image,
                    file_name: name.into(),
                    file_size: size_txt.into(),
                    file_path: path.into(),
                });
            }
            if !mine && ui.get_screen() != 1 {
                ui.set_unread_chat(ui.get_unread_chat() + 1);
            }
        }
        UiEvent::Hotkey(which, name) => match which {
            0 => ui.set_ptt_key(label(&name)),
            1 => ui.set_mute_key(label(&name)),
            _ => ui.set_deafen_key(label(&name)),
        },
        UiEvent::SettingsReset => {
            let s = store.lock().unwrap();
            ui.set_threshold(s.settings.threshold);
            ui.set_mic_mode(s.settings.mic_mode as i32);
            ui.set_sounds(s.settings.sounds);
            ui.set_aec_enabled(s.settings.aec);
            ui.set_ns_level(s.settings.ns_level as i32);
            ui.set_ns_mix(s.settings.ns_mix);
            ui.set_ns_mix_txt(format!("{} %", (s.settings.ns_mix * 100.0).round() as i32).into());
            ui.set_mic_gain(s.settings.mic_gain * 0.5);
            ui.set_mic_gain_txt(
                format!("{} %", (s.settings.mic_gain * 100.0).round() as i32).into(),
            );
            ui.set_master_vol(s.settings.master_vol * 0.5);
            ui.set_master_vol_txt(
                format!("{} %", (s.settings.master_vol * 100.0).round() as i32).into(),
            );
            ui.set_dnd(s.settings.dnd);
            ui.set_ptt_tail(s.settings.ptt_tail_ms as f32 / 400.0);
            ui.set_ptt_tail_txt(format!("{} ms", s.settings.ptt_tail_ms).into());
            ui.set_prevent_sleep(s.settings.prevent_sleep);
            ui.set_remember_mute(s.settings.remember_mute);
            ui.set_max_file_mb(s.settings.max_file_mb as i32);
            ui.set_chat_open(s.settings.chat_open);
            ui.set_chat_width(s.settings.chat_width);
            ui.set_confirm_leave(s.settings.confirm_leave);
            ui.set_join_leave_sounds(s.settings.join_leave_sounds);
            ui.set_mute_notes_in_call(s.settings.mute_notes_in_call);
            ui.set_close_to_tray(s.settings.close_to_tray);
            ui.set_overlay_enabled(s.settings.overlay_enabled);
            ui.set_show_tooltips(s.settings.show_tooltips);
            ui.set_auto_level(s.settings.auto_level);
            ui.set_ptt_toggle(s.settings.ptt_toggle);
            ui.set_ov_corner(s.settings.ov_corner as i32);
            ui.set_ov_alpha(s.settings.ov_alpha as f32 / 255.0);
            ui.set_ov_scale(s.settings.ov_scale as i32);
            ui.set_ov_monitor(s.settings.ov_monitor as i32);
            ui.set_ov_show_ping(s.settings.ov_show_ping);
            ui.set_ov_show_names(s.settings.ov_show_names);
            ui.set_ov_autohide(s.settings.ov_autohide);
            // Beta 0.11 · Fase 2–5
            ui.set_side_on(s.settings.side);
            ui.set_side_vol((s.settings.side_vol / 2.0).clamp(0.0, 1.0));
            ui.set_side_vol_txt(
                format!("{} %", (s.settings.side_vol * 100.0).round() as i32).into(),
            );
            ui.set_side_call_only(s.settings.side_call_only);
            ui.set_share_res(s.settings.share_res.min(4) as i32);
            ui.set_share_fps(match s.settings.share_fps {
                15 => 0,
                60 => 2,
                _ => 1,
            });
            ui.set_share_quality(s.settings.share_quality.min(2) as i32);
            ui.set_share_exclude(s.settings.share_exclude);
            ui.set_desk_vol((s.settings.desk_vol / 2.0).clamp(0.0, 1.0));
            ui.set_desk_vol_txt(
                format!("{} %", (s.settings.desk_vol * 100.0).round() as i32).into(),
            );
            ui.set_desk_muted(s.settings.desk_muted);
        }
        UiEvent::Screen(s) => ui.set_screen(s),
        // ---- Beta 6 QoL ----
        UiEvent::WaitingIn(show, name) => {
            ui.set_waiting_in(show);
            ui.set_waiting_name(name.into());
            if show {
                flash_taskbar();
            }
        }
        UiEvent::OverlayOn(on) => ui.set_overlay_enabled(on),
        UiEvent::TopmostOn(on) => {
            ui.set_win_topmost(on);
            apply_topmost(on);
        }
        UiEvent::Probing(going) => ui.set_probing(going),
        UiEvent::Presets(names) => {
            let rows: Vec<SharedString> = names.into_iter().map(SharedString::from).collect();
            ui.set_preset_names(ModelRc::new(VecModel::from(rows)));
        }
        UiEvent::WizardOpen => {
            ui.set_wizard_step(0);
            ui.set_wizard_open(true);
        }
        // ---- Beta 0.11 · Fases 3–5: pantalla, cámara y escritorio ----
        UiEvent::ShareState {
            screen,
            camera,
            desk,
            src,
        } => {
            ui.set_share_screen_on(screen);
            ui.set_share_camera_on(camera);
            ui.set_share_desk_on(desk);
            ui.set_share_src_txt(src.into());
        }
        UiEvent::ShareList(srcs) => {
            let rows: Vec<ShareRow> = srcs
                .iter()
                .map(|s| ShareRow {
                    kind: s.kind as i32,
                    // handles de ventana Win32: USER garantiza 32 bits
                    id: s.id as u32 as i32,
                    title: s.title.clone().into(),
                    dims: format!("{} × {}", s.w, s.h).into(),
                })
                .collect();
            ui.set_share_list(ModelRc::new(VecModel::from(rows)));
            let sel = ui.get_share_sel();
            if sel < 0 || sel as usize >= srcs.len() {
                ui.set_share_sel(0);
            }
        }
        UiEvent::CamList(cams) => {
            let rows: Vec<CamRow> = cams
                .iter()
                .map(|c| CamRow {
                    id: c.id.clone().into(),
                    name: c.name.clone().into(),
                    caps: c
                        .caps
                        .iter()
                        .map(|(w, h, fps)| format!("{w}×{h} {fps}fps"))
                        .collect::<Vec<_>>()
                        .join(" · ")
                        .into(),
                })
                .collect();
            ui.set_cam_list(ModelRc::new(VecModel::from(rows)));
        }
    }
}

thread_local! {
    static VIDEO_IMG_CACHE: RefCell<std::collections::HashMap<(EndpointId, u8), (u64, VideoTile, slint::Image)>> =
        RefCell::new(std::collections::HashMap::new());
}

fn clear_video_ui_cache() {
    VIDEO_IMG_CACHE.with(|c| {
        let mut m = c.borrow_mut();
        m.clear();
        m.shrink_to_fit();
    });
}

/// Reconstruye solo las imágenes cuya generación (`gen`) cambió y copia RGB8 con `memcpy`.
fn build_video_models(list: &[crate::video::RxFrame]) -> (Vec<VideoTile>, Vec<slint::Image>) {
    VIDEO_IMG_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        let mut keep = std::collections::HashSet::with_capacity(list.len());
        let mut rows = Vec::with_capacity(list.len());
        let mut imgs = Vec::with_capacity(list.len());
        for f in list {
            let key = (f.id, f.lane as u8);
            keep.insert(key);
            let cached = map
                .get(&key)
                .filter(|(g, _, _)| *g == f.gen)
                .map(|(_, t, i)| (t.clone(), i.clone()));
            if let Some((t, i)) = cached {
                rows.push(t);
                imgs.push(i);
            } else if let Some((t, i)) = tile_of(f) {
                map.insert(key, (f.gen, t.clone(), i.clone()));
                rows.push(t);
                imgs.push(i);
            }
        }
        map.retain(|k, _| keep.contains(k));
        (rows, imgs)
    })
}

/// Construye el mosaico de Slint a partir de un frame recibido (RGB8 →
/// `SharedPixelBuffer` con un único `memcpy`, >50× más rápido que copiar por píxel).
fn tile_of(f: &crate::video::RxFrame) -> Option<(VideoTile, slint::Image)> {
    let need = (f.w as usize)
        .checked_mul(f.h as usize)
        .and_then(|n| n.checked_mul(3))?;
    if need == 0 || f.rgb.len() < need {
        return None;
    }
    let buf =
        slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(&f.rgb[..need], f.w, f.h);
    let label = if f.lane as u8 == 0 {
        format!("PANTALLA · {}", f.name)
    } else {
        format!("CÁMARA · {}", f.name)
    };
    Some((
        VideoTile {
            label: label.into(),
            key: f.id.to_string().into(),
            is_cam: f.lane as u8 == 1,
            w: f.w as i32,
            h: f.h as i32,
        },
        slint::Image::from_rgb8(buf),
    ))
}

/// Texto de presencia local: cuándo supimos por última vez de un amigo.
fn seen_txt(last_seen: u64) -> String {
    if last_seen == 0 {
        return String::new();
    }
    let secs = crate::log::now_secs().saturating_sub(last_seen);
    let mins = secs / 60;
    if secs < 45 {
        "ahora mismo".into()
    } else if mins < 60 {
        format!("hace {mins} min")
    } else if mins < 60 * 24 {
        format!("hace {} h", mins / 60)
    } else {
        format!("hace {} d", mins / 60 / 24)
    }
}

fn eq_friend(a: &FriendRow, b: &FriendRow) -> bool {
    a.name == b.name
        && a.code == b.code
        && a.initial == b.initial
        && a.selected == b.selected
        && a.fav == b.fav
        && a.seen == b.seen
        && a.in_call == b.in_call
        && a.online == b.online
        && a.rtt == b.rtt
}

fn refresh_friends(
    ui: &MainWindow,
    store: &Arc<Mutex<Store>>,
    peers: &Peers,
    probes: &crate::friends::Probes,
) {
    let rows: Vec<FriendRow> = {
        // Orden de locks fijo (auditoría beta7): primero `peers` y se suelta,
        // luego `store`. Antes era store→peers, justo lo contrario que
        // `snapshot()`: con ambos hilos cruzándose cabía un interbloqueo
        // (y el de `peers` lo usa también el mezclador de audio).
        let in_call_ids: Vec<EndpointId> = peers.lock().unwrap().keys().copied().collect();
        let s = store.lock().unwrap();
        let pr = probes.lock().unwrap();
        s.friends
            .iter()
            .map(|f| {
                // sonda «¿quién está?»: fresca solo si se hizo hace < 5 min
                let (online, rtt) = match pr.get(&f.id) {
                    Some(i)
                        if i.at > 0
                            && crate::log::now_secs().saturating_sub(i.at) < 300
                            && i.online =>
                    {
                        (
                            true,
                            if i.rtt_ms > 0 {
                                format!("{} ms", i.rtt_ms)
                            } else {
                                String::new()
                            },
                        )
                    }
                    _ => (false, String::new()),
                };
                FriendRow {
                    name: f.name.clone().into(),
                    code: f.id.chars().take(8).collect::<String>().into(),
                    initial: initial_of(&f.name),
                    selected: f.selected,
                    fav: f.fav,
                    seen: seen_txt(f.last_seen).into(),
                    in_call: f
                        .id
                        .parse::<EndpointId>()
                        .map(|id| in_call_ids.contains(&id))
                        .unwrap_or(false),
                    online,
                    rtt: rtt.into(),
                }
            })
            .collect()
    };
    ui.set_any_selected(rows.iter().any(|r| r.selected));
    // Sin cambios → no tocar el modelo (no resetea hover ni scroll).
    if let Some(m) = ui
        .get_friends()
        .as_any()
        .downcast_ref::<VecModel<FriendRow>>()
    {
        let same = m.row_count() == rows.len()
            && (0..rows.len()).all(|i| m.row_data(i).is_some_and(|r| eq_friend(&r, &rows[i])));
        if same {
            return;
        }
    }
    ui.set_friends(ModelRc::new(VecModel::from(rows)));
}

/// Últimas llamadas para «volver a llamar con un clic»: nombres y cuándo fue.
fn refresh_recents(ui: &MainWindow, store: &Arc<Mutex<Store>>) {
    let rows: Vec<RecentRow> = {
        let s = store.lock().unwrap();
        s.settings
            .recent
            .iter()
            .map(|r| RecentRow {
                label: r
                    .ids
                    .iter()
                    .map(|id| match s.friends.iter().find(|f| &f.id == id) {
                        Some(f) => f.name.clone(),
                        None => id.chars().take(6).collect::<String>(),
                    })
                    .collect::<Vec<_>>()
                    .join(" · ")
                    .into(),
                when: seen_txt(r.when).into(),
            })
            .collect()
    };
    if let Some(m) = ui
        .get_recents()
        .as_any()
        .downcast_ref::<VecModel<RecentRow>>()
    {
        let same = m.row_count() == rows.len()
            && (0..rows.len()).all(|i| {
                m.row_data(i).is_some_and(|a| {
                    let b = &rows[i];
                    a.label == b.label && a.when == b.when
                })
            });
        if same {
            return;
        }
    }
    ui.set_recents(ModelRc::new(VecModel::from(rows)));
}

fn refresh_groups(ui: &MainWindow, store: &Arc<Mutex<Store>>) {
    let s = store.lock().unwrap();
    let rows: Vec<GroupRow> = s
        .groups
        .iter()
        .map(|g| GroupRow {
            name: g.name.clone().into(),
            count: g.members.len() as i32,
        })
        .collect();
    ui.set_groups(ModelRc::new(VecModel::from(rows)));
}

fn format_dev_label(choice: &Option<String>, is_input: bool) -> String {
    match choice {
        Some(n) => n.clone(),
        None => {
            let def = if is_input {
                Engine::default_input_name()
            } else {
                Engine::default_output_name()
            };
            match def {
                Some(d) => format!("Predeterminado ({d})"),
                None => "Predeterminado".into(),
            }
        }
    }
}

fn refresh_devices(ui: &MainWindow, engine: &Arc<Engine>) {
    let mut ins: Vec<SharedString> = vec!["Predeterminado".into()];
    ins.extend(Engine::list_inputs().into_iter().map(SharedString::from));
    let mut outs: Vec<SharedString> = vec!["Predeterminado".into()];
    outs.extend(Engine::list_outputs().into_iter().map(SharedString::from));
    ui.set_devices_in(ModelRc::new(VecModel::from(ins)));
    ui.set_devices_out(ModelRc::new(VecModel::from(outs)));
    ui.set_in_name(format_dev_label(&engine.current_input(), true).into());
    ui.set_out_name(format_dev_label(&engine.current_output(), false).into());
}

/// Enumerar dispositivos tarda (WASAPI): se hace fuera del hilo de la interfaz.
fn load_devices(ui: &MainWindow, engine: &Arc<Engine>) {
    load_devices_cached(ui, engine, None);
}

type DevCache = Arc<Mutex<(Vec<String>, Vec<String>)>>;

fn load_devices_cached(ui: &MainWindow, engine: &Arc<Engine>, cache: Option<DevCache>) {
    let weak = ui.as_weak();
    let engine = engine.clone();
    let _ = std::thread::Builder::new()
        .name("dispositivos".into())
        .spawn(move || {
            let mut ins = vec!["Predeterminado".to_string()];
            ins.extend(Engine::list_inputs());
            let mut outs = vec!["Predeterminado".to_string()];
            outs.extend(Engine::list_outputs());
            let in_name = format_dev_label(&engine.current_input(), true);
            let out_name = format_dev_label(&engine.current_output(), false);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                // Solo se reemplaza la lista si cambió (no cierra desplegables).
                let (mut set_in, mut set_out) = (true, true);
                if let Some(cache) = cache {
                    let mut c = cache.lock().unwrap();
                    set_in = c.0 != ins;
                    set_out = c.1 != outs;
                    *c = (ins.clone(), outs.clone());
                }
                let model = |v: Vec<String>| {
                    ModelRc::new(VecModel::from(
                        v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
                    ))
                };
                if set_in {
                    ui.set_devices_in(model(ins));
                }
                if set_out {
                    ui.set_devices_out(model(outs));
                }
                ui.set_in_name(in_name.into());
                ui.set_out_name(out_name.into());
            });
        });
}

#[cfg(windows)]
fn is_window_minimized() -> bool {
    use std::sync::atomic::{AtomicIsize, Ordering};
    extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn EnumWindows(cb: extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn IsWindow(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn GetWindowTextLengthW(hwnd: isize) -> i32;
        fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
    }
    // GWL_EXSTYLE; ventana herramienta = overlay (se debe IGNORAR al buscar
    // la ventana principal, bug-hunt beta7 A-2).
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: i32 = 0x0000_0080;
    #[inline]
    fn is_tool_window(hwnd: isize) -> bool {
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };
        ex_style & WS_EX_TOOLWINDOW != 0
    }
    static CACHED_HWND: AtomicIsize = AtomicIsize::new(0);
    let mut hwnd = CACHED_HWND.load(Ordering::Relaxed);
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 || unsafe { GetWindowTextLengthW(hwnd) } == 0 {
        struct Search {
            pid: u32,
            found: isize,
        }
        extern "system" fn enum_cb(h: isize, lp: isize) -> i32 {
            let s = unsafe { &mut *(lp as *mut Search) };
            let mut wpid = 0u32;
            unsafe { GetWindowThreadProcessId(h, &mut wpid) };
            if wpid == s.pid
                && unsafe { IsWindowVisible(h) } != 0
                && unsafe { GetWindowTextLengthW(h) } > 0
                && !is_tool_window(h)
            {
                s.found = h;
                return 0;
            }
            1
        }
        let mut search = Search {
            pid: unsafe { GetCurrentProcessId() },
            found: 0,
        };
        unsafe { EnumWindows(enum_cb, &mut search as *mut Search as isize) };
        hwnd = search.found;
        CACHED_HWND.store(hwnd, Ordering::Relaxed);
    }
    // Escondida en la bandeja cuenta igual que minimizada.
    hwnd != 0 && unsafe { IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 }
}

#[cfg(not(windows))]
fn is_window_minimized() -> bool {
    false
}

/// Al minimizar, arrancar o colgar: compacta el heap y devuelve páginas inactivas al SO.
#[cfg(windows)]
fn trim_working_set() {
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessHeap() -> isize;
        fn HeapCompact(h_heap: isize, dw_flags: u32) -> usize;
        fn K32EmptyWorkingSet(proc_handle: isize) -> i32;
    }
    unsafe {
        let heap = GetProcessHeap();
        if heap != 0 {
            HeapCompact(heap, 0);
        }
        K32EmptyWorkingSet(GetCurrentProcess());
    }
}

#[cfg(not(windows))]
fn trim_working_set() {}

/// Refresca el modal «editar grupo»: chips de miembros y opciones para añadir.
fn refresh_group_editor(
    ui: &MainWindow,
    store: &Arc<Mutex<Store>>,
    members: &Arc<Mutex<Vec<String>>>,
) {
    let s = store.lock().unwrap();
    let m = members.lock().unwrap();
    let name_of = |id: &String| -> String {
        s.friends
            .iter()
            .find(|f| &f.id == id)
            .map(|f| f.name.clone())
            .unwrap_or_else(|| id.chars().take(6).collect())
    };
    let rows: Vec<MemRow> = m
        .iter()
        .map(|id| MemRow {
            name: name_of(id).into(),
        })
        .collect();
    let opts: Vec<SharedString> = s
        .friends
        .iter()
        .filter(|f| !m.contains(&f.id))
        .map(|f| SharedString::from(f.name.as_str()))
        .collect();
    ui.set_group_members(ModelRc::new(VecModel::from(rows)));
    ui.set_edit_group_options(ModelRc::new(VecModel::from(if opts.is_empty() {
        vec!["(sin más amigos)".into()]
    } else {
        opts
    })));
}

/// SIEMPRE ENCIMA (Beta 6 QoL): aplica o quita `HWND_TOPMOST` en la ventana
/// principal por Win32 (0 dependencias). Se puede llamar desde cualquier hilo.
pub fn apply_topmost(on: bool) {
    #[cfg(windows)]
    {
        extern "system" {
            fn GetCurrentProcessId() -> u32;
            fn EnumWindows(cb: extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
            fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
            fn IsWindowVisible(hwnd: isize) -> i32;
            fn GetWindowTextLengthW(hwnd: isize) -> i32;
            fn GetWindowLongW(hwnd: isize, index: i32) -> isize;
            fn SetWindowPos(
                hwnd: isize,
                after: isize,
                x: i32,
                y: i32,
                cx: i32,
                cy: i32,
                flags: u32,
            ) -> i32;
        }
        const SWP_NOSIZE: u32 = 0x0001;
        const SWP_NOMOVE: u32 = 0x0002;
        const SWP_NOACTIVATE: u32 = 0x0010;
        const HWND_TOPMOST: isize = -1;
        const HWND_NOTOPMOST: isize = -2;
        // El overlay (WS_EX_TOOLWINDOW) se ignora al buscar la ventana
        // principal: con el overlay visible, el primer encontrado era él y
        // el «siempre encima» no se aplicaba a la app (bug-hunt beta7, A-2).
        const GWL_EXSTYLE: i32 = -20;
        const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
        struct Search {
            pid: u32,
            found: isize,
        }
        extern "system" fn enum_cb(h: isize, lp: isize) -> i32 {
            let s = unsafe { &mut *(lp as *mut Search) };
            let mut wpid = 0u32;
            unsafe { GetWindowThreadProcessId(h, &mut wpid) };
            if wpid == s.pid
                && unsafe { IsWindowVisible(h) } != 0
                && unsafe { GetWindowTextLengthW(h) } > 0
                && (unsafe { GetWindowLongW(h, GWL_EXSTYLE) } & WS_EX_TOOLWINDOW) == 0
            {
                s.found = h;
                return 0;
            }
            1
        }
        let mut search = Search {
            pid: unsafe { GetCurrentProcessId() },
            found: 0,
        };
        unsafe { EnumWindows(enum_cb, &mut search as *mut Search as isize) };
        if search.found != 0 {
            unsafe {
                SetWindowPos(
                    search.found,
                    if on { HWND_TOPMOST } else { HWND_NOTOPMOST },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
                );
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = on;
    }
}

/// Restaura y trae al frente la ventana principal desde la bandeja del sistema.
#[cfg(windows)]
fn restore_window_win32() {
    extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn EnumWindows(cb: extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindowTextLengthW(hwnd: isize) -> i32;
        fn GetWindowLongW(hwnd: isize, index: i32) -> isize;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
    }
    // sin toolwindows: restaurar el overlay en vez de la app no servía de nada
    // (bug-hunt beta7, A-2)
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    struct Search {
        pid: u32,
        found: isize,
    }
    extern "system" fn enum_cb(h: isize, lp: isize) -> i32 {
        let s = unsafe { &mut *(lp as *mut Search) };
        let mut wpid = 0u32;
        unsafe { GetWindowThreadProcessId(h, &mut wpid) };
        if wpid == s.pid
            && unsafe { GetWindowTextLengthW(h) } > 0
            && (unsafe { GetWindowLongW(h, GWL_EXSTYLE) } & WS_EX_TOOLWINDOW) == 0
        {
            s.found = h;
            return 0;
        }
        1
    }
    let mut search = Search {
        pid: unsafe { GetCurrentProcessId() },
        found: 0,
    };
    unsafe { EnumWindows(enum_cb, &mut search as *mut Search as isize) };
    if search.found != 0 {
        unsafe {
            ShowWindow(search.found, 9); // SW_RESTORE
            SetForegroundWindow(search.found);
        }
    }
}

#[cfg(not(windows))]
fn restore_window_win32() {}

/// ¿Está la posición guardada dentro de alguna pantalla? (evita restaurar la
/// ventana fuera de pantalla si se desconectó un monitor).
#[cfg(windows)]
fn pos_on_screen(x: i32, y: i32) -> bool {
    extern "system" {
        fn GetSystemMetrics(nindex: i32) -> i32;
    }
    const SM_XVIRTUALSCREEN: i32 = 76;
    const SM_YVIRTUALSCREEN: i32 = 77;
    const SM_CXVIRTUALSCREEN: i32 = 78;
    const SM_CYVIRTUALSCREEN: i32 = 79;
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    vw > 0 && vh > 0 && x >= vx - 8 && y >= vy - 8 && x < vx + vw && y < vy + vh
}

#[cfg(not(windows))]
fn pos_on_screen(x: i32, y: i32) -> bool {
    x >= 0 && y >= 0 && x < 8000 && y < 8000
}

/// Parpadea el icono en la barra de tareas de Windows cuando entra una llamada.
#[cfg(windows)]
fn flash_taskbar() {
    #[repr(C)]
    struct FlashWInfo {
        cb_size: u32,
        hwnd: isize,
        dw_flags: u32,
        u_count: u32,
        dw_timeout: u32,
    }
    extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn EnumWindows(cb: extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn GetWindowTextLengthW(hwnd: isize) -> i32;
        fn GetWindowLongW(hwnd: isize, index: i32) -> isize;
        fn FlashWindowEx(pfwi: *const FlashWInfo) -> i32;
    }
    // sin toolwindows: parpadear el overlay no enciende nada en la barra
    // (bug-hunt beta7, A-2)
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    struct Search {
        pid: u32,
        found: isize,
    }
    extern "system" fn enum_cb(h: isize, lp: isize) -> i32 {
        let s = unsafe { &mut *(lp as *mut Search) };
        let mut wpid = 0u32;
        unsafe { GetWindowThreadProcessId(h, &mut wpid) };
        if wpid == s.pid
            && unsafe { IsWindowVisible(h) } != 0
            && unsafe { GetWindowTextLengthW(h) } > 0
            && (unsafe { GetWindowLongW(h, GWL_EXSTYLE) } & WS_EX_TOOLWINDOW) == 0
        {
            s.found = h;
            return 0;
        }
        1
    }
    let mut search = Search {
        pid: unsafe { GetCurrentProcessId() },
        found: 0,
    };
    unsafe { EnumWindows(enum_cb, &mut search as *mut Search as isize) };
    if search.found != 0 {
        let info = FlashWInfo {
            cb_size: std::mem::size_of::<FlashWInfo>() as u32,
            hwnd: search.found,
            dw_flags: 0x0000_0003 | 0x0000_000C, // FLASHW_ALL | FLASHW_TIMERNOFG
            u_count: 5,
            dw_timeout: 0,
        };
        unsafe { FlashWindowEx(&info) };
    }
}

#[cfg(not(windows))]
fn flash_taskbar() {}

/// Foto de los participantes: los de la llamada y quien reconecta.
/// Orden de locks (auditoría beta7): UNA sola foto de `store` al principio y
/// sueltas; dentro de `peers`/`recon` ya no se toca `store` (antes se tomaba
/// una cerradura por persona y, lo peor, en orden inverso a `refresh_friends`).
fn snapshot(
    peers: &Peers,
    recon: &Recon,
    store: &Arc<Mutex<Store>>,
    ctl: &crate::audio::Ctl,
    my_id: Option<&EndpointId>,
) -> Vec<PartRow> {
    let mut v: Vec<(Instant, PartRow)> = Vec::new();
    let mic_muted = ctl.mic_muted.load(Ordering::Relaxed);
    let talking_now = !mic_muted && ctl.mic_level() > get_f32(&ctl.threshold).max(0.015);
    let (friend_names, friend_ids): (
        std::collections::HashMap<String, String>,
        std::collections::HashSet<String>,
    ) = {
        let s = store.lock().unwrap();
        let names = s
            .friends
            .iter()
            .map(|f| (f.id.clone(), f.name.clone()))
            .collect();
        let ids = s.friends.iter().map(|f| f.id.clone()).collect();
        (names, ids)
    };
    {
        let g = peers.lock().unwrap();
        for (id, p) in g.iter() {
            let rx_ok = !talking_now || p.remote_rx_at.elapsed() < Duration::from_secs(3);
            let rx_tag = if rx_ok { "" } else { " · sin recibir tu voz" };
            let route = crate::net::peer_route(&p.conn);
            let quality: i32 = if p.ping > 120.0 || p.jitter.cuts >= 5 || route == "repetidor" {
                if p.ping > 200.0 || p.jitter.cuts >= 10 {
                    2
                } else {
                    1
                }
            } else {
                0
            };
            let info = format!(
                "{route} · {:.0} ms · buf {} ms · cortes {} · plc {}{rx_tag}",
                p.ping,
                p.jitter.target * 10,
                p.jitter.cuts,
                p.jitter.plc_frames
            );
            let sas = match my_id {
                Some(me) => crate::protocol::sas_code(me, id),
                None => format!(
                    "{:02X}{:02X}·{:02X}{:02X}",
                    id.as_bytes()[0],
                    id.as_bytes()[1],
                    id.as_bytes()[2],
                    id.as_bytes()[3]
                ),
            };
            let key = id.to_string();
            let is_friend = friend_ids.contains(&key);
            v.push((
                p.joined,
                PartRow {
                    key: key.into(),
                    name: p.name.clone().into(),
                    initial: initial_of(&p.name),
                    speaking: p.level > 0.02,
                    quality,
                    info: format!("{info} · ID {sas}").into(),
                    vol: p.volume,
                    vol_txt: format!("{} %", (p.volume * 100.0).round() as i32).into(),
                    muted: p.muted,
                    reconnecting: false,
                    solo: p.solo,
                    is_friend,
                    cam: p.video.camera.frames > 0,
                    cam_hidden: p.video.cam_hidden,
                },
            ));
        }
    }
    {
        let rec = recon.lock().unwrap();
        for id in rec.keys() {
            let key = id.to_string();
            let name = friend_names
                .get(&key)
                .cloned()
                .unwrap_or_else(|| id.to_string().chars().take(8).collect());
            v.push((
                Instant::now(),
                PartRow {
                    key: key.into(),
                    name: name.clone().into(),
                    initial: initial_of(&name),
                    speaking: false,
                    quality: 2,
                    info: "reconectando…".into(),
                    vol: 1.0,
                    vol_txt: "…".into(),
                    muted: false,
                    reconnecting: true,
                    solo: false,
                    is_friend: friend_ids.contains(&id.to_string()),
                    cam: false,
                    cam_hidden: false,
                },
            ));
        }
    }
    v.sort_by_key(|(t, _)| *t);
    v.into_iter().map(|(_, r)| r).collect()
}

fn eq_row(a: &PartRow, b: &PartRow) -> bool {
    a.key == b.key
        && a.name == b.name
        && a.initial == b.initial
        && a.speaking == b.speaking
        && a.quality == b.quality
        && a.info == b.info
        && (a.vol - b.vol).abs() < 0.01
        && a.vol_txt == b.vol_txt
        && a.muted == b.muted
        && a.reconnecting == b.reconnecting
        && a.solo == b.solo
        && a.is_friend == b.is_friend
        && a.cam == b.cam
        && a.cam_hidden == b.cam_hidden
}

/// Actualiza el modelo de participantes con diferencias, sin perder arrastres.
fn update_parts(ui: &MainWindow, rows: &[PartRow]) {
    let model = ui.get_parts();
    let Some(m) = model.as_any().downcast_ref::<VecModel<PartRow>>() else {
        return;
    };
    for (i, row) in rows.iter().enumerate() {
        match m.row_data(i) {
            Some(c) if c.key == row.key => {
                if !eq_row(&c, row) {
                    m.set_row_data(i, row.clone());
                }
            }
            _ => {
                if m.row_count() > i {
                    m.set_row_data(i, row.clone());
                } else {
                    m.push(row.clone());
                }
            }
        }
    }
    while m.row_count() > rows.len() {
        let _ = m.remove(m.row_count() - 1);
    }
}

fn push_note(ui: &MainWindow, notes: &NotesList, text: String, strong: bool) {
    let row = NoteRow {
        text: text.into(),
        strong,
    };
    let mut l = notes.lock().unwrap();
    while l.len() >= 2 {
        l.remove(0);
        if let Some(m) = ui.get_notes().as_any().downcast_ref::<VecModel<NoteRow>>() {
            let _ = m.remove(0);
        }
    }
    if let Some(m) = ui.get_notes().as_any().downcast_ref::<VecModel<NoteRow>>() {
        m.push(row);
    }
    l.push(Instant::now());
}

fn expire_notes(ui: &MainWindow, notes: &NotesList) {
    let mut l = notes.lock().unwrap();
    let now = Instant::now();
    let mut i = 0;
    while i < l.len() {
        if now.duration_since(l[i]) > Duration::from_millis(3500) {
            l.remove(i);
            if let Some(m) = ui.get_notes().as_any().downcast_ref::<VecModel<NoteRow>>() {
                let _ = m.remove(i);
            }
        } else {
            i += 1;
        }
    }
}

// ---------------------------------------------------------------------------
// Beta 0.11 · Modo Debug: ciclo de vida del panel de diagnóstico
//
// La ventana `DebugWin` vive en un thread-local del bucle de eventos (todas
// las llamadas de abajo corren EN ese hilo: creación desde ajustes/eventos y
// refresco desde `invoke_from_event_loop`). El `DBG_OPEN` atómico permite al
// hilo de refresco saber si merece la pena pedir snapshot sin tocar el
// thread-local desde otro hilo. Al cerrar, se suelta el handle y la ventana
// se destruye (superficie de render incluida).
// ---------------------------------------------------------------------------

thread_local! {
    static DBG_PANEL: RefCell<Option<DebugWin>> = const { RefCell::new(None) };
}
static DBG_OPEN: AtomicBool = AtomicBool::new(false);

/// Abre (o trae al frente) el panel de diagnóstico. Solo con Modo Debug activo.
fn show_debug_panel(actions: &UnboundedSender<Action>) {
    if !crate::diag::enabled() {
        return;
    }
    let exists = DBG_PANEL.with(|s| s.borrow().is_some());
    if exists {
        DBG_PANEL.with(|s| {
            if let Some(win) = s.borrow().as_ref() {
                let _ = win.show();
            }
        });
        DBG_OPEN.store(true, Ordering::Relaxed);
        return;
    }
    let Ok(win) = DebugWin::new() else {
        return;
    };
    let tx = actions.clone();
    win.on_export_requested(move || {
        let _ = tx.send(Action::ExportDebugReport);
    });
    let tx = actions.clone();
    win.on_reset_requested(move || {
        let _ = tx.send(Action::ResetDiagStats);
    });
    win.on_close_requested(move || {
        close_debug_panel();
    });
    // Cierre por la barra de título de la propia ventana: también se libera.
    win.window().on_close_requested(move || {
        close_debug_panel();
        slint::CloseRequestResponse::HideWindow
    });
    if let Some(snap) = crate::diag::panel_snapshot() {
        push_panel_snapshot(&win, snap);
    }
    let _ = win.show();
    DBG_PANEL.with(|s| {
        *s.borrow_mut() = Some(win);
    });
    DBG_OPEN.store(true, Ordering::Relaxed);
}

/// Cierra y libera el panel (hilo de eventos). Debe poder llamarse desde
/// cualquier cierre que corra en ese hilo (ajustes, título, refresco).
fn close_debug_panel() {
    DBG_PANEL.with(|s| {
        *s.borrow_mut() = None; // al soltar el handle la ventana se destruye
    });
    DBG_OPEN.store(false, Ordering::Relaxed);
}

/// Empuja una snapshot fresca al panel; si ya no existe, deja de intentarlo.
/// Se ejecuta SIEMPRE en el hilo de eventos (viene de `invoke_from_event_loop`).
fn update_debug_panel(snap: crate::diag::PanelSnap) {
    DBG_PANEL.with(|s| {
        if let Some(win) = s.borrow().as_ref() {
            push_panel_snapshot(win, snap);
        } else {
            DBG_OPEN.store(false, Ordering::Relaxed);
        }
    });
}

fn push_panel_snapshot(win: &DebugWin, s: crate::diag::PanelSnap) {
    win.set_ver(s.version.into());
    win.set_os_txt(s.os.into());
    win.set_uptime_txt(s.uptime_txt.into());
    win.set_cpu_txt(s.cpu_txt.into());
    win.set_cpu_chart(s.cpu_chart.into());
    win.set_ram_txt(s.ram_txt.into());
    win.set_ram_chart(s.ram_chart.into());
    win.set_priv_threads_txt(s.priv_threads_txt.into());
    win.set_ui_refresh_txt(s.ui_refresh_txt.into());
    win.set_alloc_txt(s.alloc_txt.into());
    win.set_net_global_txt(s.net_global_txt.into());
    win.set_recon_txt(s.recon_txt.into());
    win.set_rtt_chart(s.rtt_chart.into());
    let peers: Vec<DiagPeerRow> = s
        .peers
        .into_iter()
        .map(|p| DiagPeerRow {
            name: p.name.into(),
            rtt: p.rtt.into(),
            route: p.route.into(),
            buf: p.buf.into(),
            loss: p.loss.into(),
            rx: p.rx.into(),
            back: p.back.into(),
        })
        .collect();
    win.set_peers(ModelRc::new(VecModel::from(peers)));
    win.set_in_out_txt(s.in_out_txt.into());
    win.set_mic_level(s.mic_level);
    win.set_peak_txt(s.peak_txt.into());
    win.set_tx_rx_txt(s.tx_rx_txt.into());
    win.set_under_txt(s.under_txt.into());
    win.set_opus_txt(s.opus_txt.into());
    win.set_dsp_txt(s.dsp_txt.into());
    win.set_jbuf_txt(s.jbuf_txt.into());
    win.set_side_txt(s.side_txt.into());
    win.set_video_txt(s.video_txt.into());
    win.set_summary_txt(s.summary.into());
    let events: Vec<DiagEventRow> = s
        .events
        .into_iter()
        .map(|e| DiagEventRow {
            time: e.time.into(),
            text: e.text.into(),
        })
        .collect();
    win.set_events(ModelRc::new(VecModel::from(events)));
}
