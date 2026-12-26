//! Mensajes entre la interfaz y la lógica: la lógica no conoce Slint.

use iroh::EndpointId;

/// Acciones que la interfaz pide a la lógica.
pub enum Action {
    AddFriend(String, String), // código, nombre
    RemoveFriend(String),
    RenameFriend(String, String),
    SelectFriend(usize),
    CreateGroup(String), // nombre; miembros = amigos seleccionados
    DeleteGroup(String),
    CallSelection,      // llamar a los amigos seleccionados
    CallFriend(String), // llamar a un amigo concreto con 1 clic
    CallGroup(String),
    Accept,
    Reject,
    Hangup,
    SendChat(String),
    CopyText(String),
    SetFriendVolume(EndpointId, f32), // 0..2
    ToggleFriendMute(EndpointId),
    ToggleMicMute,
    ToggleDeafen,
    SetMicMode(u8),
    SetThreshold(f32),    // 0..1
    SetMyName(String),    // miniperfil local
    SetAec(bool),         // cancelación de eco (altavoces)
    SetNsLevel(u8),       // supresión de ruido: 0 off, 1 suave, 2 media, 3 alta
    SetNsMix(f32),        // mezcla wet/dry 0..1
    SetMicGain(f32),      // ganancia de micro 0..2
    SetMasterVol(f32),    // volumen general de la llamada 0..2
    SetDnd(bool),         // modo "No molestar"
    SetPttTail(u16),      // cola al soltar PTT (0..400 ms)
    CaptureHotkey(usize), // 0 ptt, 1 silenciar, 2 ensordecer
    ClearHotkey(usize),
    SetDevices(Option<String>, Option<String>),
    ToggleMicTest,
    SetSounds(f32),
    SetTestLoss(u8), // 0, 5, 15 % pérdida simulada en prueba de micro
    QuickDiag,       // diagnóstico rápido (red, audio, RAM)
    SaveReport,
    ExportBackup, // copia de seguridad en Descargas (amigos + identidad)
    ImportBackup, // restaura la copia más reciente desde Descargas
    // Beta 2: salas con código y añadir amigo desde llamada
    CreateRoom,
    RegenerateRoomCode,
    ToggleRoomLock,
    JoinRoom(String),
    PasteAndJoin,
    ApproveRoomReq(EndpointId),
    RejectRoomReq(EndpointId),
    KickPeer(EndpointId),
    TransferHost(EndpointId),
    SendFriendReq(EndpointId),
    AcceptFriendReq(EndpointId),
    DeclineFriendReq(EndpointId),
    // Beta 3: utilidades, archivos e imágenes P2P
    SetPreventSleep(bool),
    SetRememberMute(bool),
    SetMaxFileMb(u32),
    TestOutputTone,
    SendClipboardImage,
    PickAndSendFile,
    CancelTransfer(u64),
    OpenDownloadsFolder,
    // Beta 4: interfaz MAREA, bandeja, overlay y comodidad
    MuteAllPeers(bool),
    SetConfirmLeave(bool),
    SetJoinLeaveSounds(bool),
    SetMuteNotesInCall(bool),
    SetCloseToTray(bool),
    SetOverlayEnabled(bool),
    SetShowTooltips(bool),
    SetChatPrefs(bool, f32),
    ResetSettings,
    PttDown,
    PttUp,
    Shutdown, // cierre limpio de la app: envía Q1 antes de salir
    // Beta 5 QoL: últimas llamadas, igualar volúmenes, favoritos y PTT
    Redial(usize),                       // volver a llamar a la llamada reciente nº i
    SetAutoLevel(bool),                  // igualar volúmenes entre personas (suave)
    SetPttToggle(bool),                  // PTT por pulsación (una abre, otra cierra)
    ToggleFriendFav(String),             // marcar/desmarcar favorito por nombre
    SaveWindowState(u32, u32, i32, i32), // recordar tamaño y posición de la ventana
    // Beta 6 QoL: llamada, grupos, presencia, ajustes y guía
    ToggleHold,                             // llamada en espera (micro y oído pausados)
    ToggleSolo(EndpointId),                 // escuchar SOLO a esa persona (volumen temporal)
    AnswerWaiting,                          // colgar la actual y contestar la entrante
    RejectWaiting,                          // rechazar la entrante que llegó en llamada
    SetAlwaysOnTop(bool),                   // ventana siempre encima
    SetGamingMode(bool),                    // modo juego (encima + overlay + compacto)
    EditGroup(String, String, Vec<String>), // grupo: nombre viejo, nuevo, miembros
    ProbePresence,                          // sonda «¿quién está?» a todos los amigos
    ApplyPreset(String),                    // aplicar preset por nombre (built-in o propio)
    SavePreset(String),                     // guardar ajustes actuales como preset con nombre
    DeletePreset(String),                   // borrar preset propio por nombre
    ResetCategory(u8),                      // restablecer SOLO una categoría de ajustes
    SetOverlayCfg(u8, u8, u8, u8, bool, bool, bool), // overlay: esquina, alpha, escala, monitor, ping, nombres, auto-ocultar
    FinishWizard,                                    // guía de primera vez: marcar vista
    RestartWizard,                                   // repetir la guía de primera vez
    // Beta 0.11: Debug Mode, Resumen de calidad, Mic Sidetone
    SetDebugMode(bool),
    ResetDebugStats,
    ExportDebugReport,
    SetAutoCallSummary(bool),
    RequestDebugSnapshot,
    SetSidetone(bool),
    SetSidetoneVol(f32),
    SetSidetoneOnlyInCall(bool),
    ToggleSidetoneTest,
    // Beta 0.11: Compartir pantalla, Cámara y Audio del escritorio (14 controles + ajustes)
    RefreshShareSources,
    SelectShareSource(u8, usize), // kind: 0=monitor, 1=ventana, 2=región; index
    SetShareRegion(i32, i32, u32, u32),
    PreviewShareSource,
    StartScreenShare,
    PauseScreenShare,
    ResumeScreenShare,
    StopScreenShare,
    SetShareRes(u8),
    SetShareFps(u8),
    SetShareBitrate(u32),
    SetShareAutoQuality(bool),
    SetShareCursor(bool),
    SetShareAllowBg(bool),
    SetSharePerm(u8),
    SetDesktopAudio(bool),
    SetDesktopAudioVol(f32),
    ToggleDesktopAudioLocalMute,
    RefreshCameras,
    SelectCamera(String),
    PreviewCamera,
    StartCamera,
    StopCamera,
    SetCamRes(u8),
    SetCamFps(u8),
    SetCamSelfPreview(bool),
    SetCamAllowBg(bool),
    SetVideoLayout(u8),
    ToggleVideoFit,
    ToggleVideoFullscreen,
    ToggleHideRemoteCam,
}

/// Eventos que la lógica/envío envían a la interfaz.
pub enum UiEvent {
    MyCode(String),
    Status(String),
    Note(String, bool),            // texto, fuerte (naranja)
    Incoming(bool, String, usize), // mostrar, quién llama, cuántos somos
    CallStarted,
    CallEnded,
    Chat {
        from: String,
        text: String,
        mine: bool,
    },
    ChatCleared,
    Friends,        // recargar la lista de amigos
    Groups,         // recargar la lista de grupos
    ClearAddInputs, // limpiar cajas de añadir amigo solo si fue bien
    FillAddCode(String),
    RoomInfo {
        active: bool,
        is_host: bool,
        locked: bool,
        code: String,
    },
    RoomReqs(Vec<(String, String)>), // (id, nombre) pendientes de aprobar
    FriendReqs(Vec<(String, String)>), // (id, nombre) solicitudes de amigo
    RoomAwaiting(bool, String),      // esperando aprobación del anfitrión
    Transfer {
        id: u64,
        name: String,
        kind: String,
        sent: u64,
        total: u64,
        done: bool,
        failed: bool,
        incoming: bool,
    },
    ChatFile {
        from: String,
        name: String,
        size_txt: String,
        kind: String,
        path: String,
        mine: bool,
    },
    // `Hotkey` solo lo envía el hilo de atajos de Windows.
    #[cfg_attr(not(windows), allow(dead_code))]
    Hotkey(usize, String),
    SettingsReset,
    Screen(i32), // 0 amigos, 1 llamada, 2 ajustes
    Recents,     // recargar la lista de últimas llamadas
    // Beta 6 QoL
    WaitingIn(bool, String), // aviso de llamada entrante mientras estás en llamada
    OverlayOn(bool),         // overlay activado/desactivado desde fuera (bandeja)
    TopmostOn(bool),         // siempre encima activado desde fuera (bandeja)
    Probing(bool),           // sonda «¿quién está?» en marcha / terminada
    Presets(Vec<String>),    // recargar la lista de presets con nombre
    WizardOpen,              // abrir la guía de primera vez
    // Beta 0.11: Debug Mode, Resumen de calidad, Sidetone y Multimedia
    DebugSnapshot(crate::debug_metrics::DebugUiSnapshot),
    DebugExported(String),
    CallSummary(crate::debug_metrics::CallQualitySummary),
    ShareSources {
        monitors: Vec<String>,
        windows: Vec<String>,
    },
    CameraList(Vec<String>, Vec<String>), // nombres, formatos reales
    SharePreview {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    CameraPreview {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    RemoteScreenFrame {
        from_name: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    RemoteCamFrame {
        from_name: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    MediaStatus {
        share_live: bool,
        share_paused: bool,
        sharer_name: String,
        share_warning: String,
        cam_live: bool,
        cam_state: String,
        desk_audio_on: bool,
        desk_audio_muted: bool,
        layout: u8,
        quality_txt: String,
        hw_txt: String,
        share_perm: u8,
    },
}
