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
    RespondFileOffer(u64, u8), // id, 0=Guardar, 1=Guardar como…, 2=Rechazar
    OpenFile(String),
    SaveFileAs(String, String), // ruta actual, nombre sugerido
    PreviewImage(String),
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
    SetLang(String),                                 // UI language: "en" (default) or "es"
    // Beta 0.11 · Modo Debug (laboratorio técnico: Ajustes → Avanzado → Diagnóstico)
    SetDebugMode(bool),    // activar/desactivar el Modo Debug (coste 0 apagado)
    SetDebugSummary(bool), // mostrar el resumen de calidad al colgar
    ExportDebugReport,     // EXPORTAR INFORME DEBUG (.txt saneado en Descargas)
    ResetDiagStats,        // reiniciar las estadísticas de la sesión
    // Beta 0.11 · Fases 2–5: Sidetone, pantalla, cámara y audio de escritorio
    SetSide(bool),             // Sidetone: interruptor de monitorización de micro
    SetSideVol(f32),           // Sidetone: volumen propio 0..2
    SetSideCallOnly(bool),     // Sidetone: solo durante llamadas (no en prueba)
    ShareScreen(ShareSpec),    // compartir pantalla/ventana/región (Lane 0)
    StopShare(u8),             // parar el carril 0 pantalla / 1 cámara
    ShareCamera(CamSpec),      // transmitir la cámara por el carril 1
    RefreshShareList,          // re-enumerar monitores/ventanas/cámaras
    ToggleDesk,                // audio del escritorio ON/OFF (WASAPI loopback)
    SetDeskVol(f32),           // volumen del audio de escritorio recibido 0..2
    SetShareExclude(bool),     // excluir la propia ventana de la captura de pantalla
    SetDeskMuted(bool),        // silenciar solo el escritorio (no la voz)
    TogglePeerCam(EndpointId), // ocultar/mostrar la cámara de ese participante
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
    IncomingFileOffer {
        id: u64,
        from: String,
        name: String,
        size_txt: String,
        kind: String,
        over_limit: bool,
    },
    RemoveFileOffer(u64),
    ImagePreview {
        name: String,
        w: u32,
        h: u32,
        rgb: Vec<u8>,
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
    // Beta 0.11 · Fases 2–5
    ShareState {
        screen: bool, // ¿estamos compartiendo pantalla (Lane 0)?
        camera: bool, // ¿cámara activa (Lane 1)?
        desk: bool,   // ¿audio del escritorio activo?
        src: String,  // descripción de la fuente de pantalla activa
    },
    ShareList(Vec<ShareSrc>), // monitores/ventanas/cámaras para el diálogo
    CamList(Vec<CamDev>),     // cámaras con sus combinaciones reales
}

/// Fuente de captura enumerable para el diálogo «Compartir pantalla».
#[derive(Clone, Debug)]
pub struct ShareSrc {
    /// 0 monitor · 1 ventana · 2 patrón de prueba
    pub kind: u8,
    /// índice de monitor o handle de ventana (0 en patrón)
    pub id: u64,
    pub title: String,
    pub w: u32,
    pub h: u32,
}

/// Cámara enumerable con las combinaciones que reporta el dispositivo.
#[derive(Clone, Debug)]
pub struct CamDev {
    pub id: String,
    pub name: String,
    /// (ancho, alto, fps) reales del dispositivo — solo se ofrecen estas.
    pub caps: Vec<(u32, u32, u8)>,
}

/// Pedido de compartir pantalla (Action::ShareScreen).
#[derive(Clone, Debug)]
pub struct ShareSpec {
    /// 0 monitor idx · 1 ventana hwnd · 2 región {x,y,w,h} · 3 patrón de prueba
    pub kind: u8,
    pub id: u64,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    /// 0..4 → 480p · 720p · 1080p · 1440p · 2160p
    pub res: u8,
    /// 15 · 30 · 60
    pub fps: u8,
    /// 0 baja · 1 media · 2 alta (JPEG 60/72/85)
    pub quality: u8,
}

/// Pedido de transmitir cámara (Action::ShareCamera).
/// Los campos de dispositivo los abrirá el backend Media Foundation (beta2);
/// el carril de transporte ya está completo.
#[derive(Clone, Debug)]
pub struct CamSpec {
    pub dev: String, // id de cámara (cadena de plataforma)
    pub w: u32,
    pub h: u32,
    pub fps: u8,
    /// 0 baja · 1 media · 2 alta
    pub quality: u8,
}
