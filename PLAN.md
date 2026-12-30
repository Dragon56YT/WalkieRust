# WalkieRust (`v0.12.7`): guía técnica para cualquier IA

> Este archivo es el **documento técnico para las IAs y desarrolladores**.
> `PROGRESO.md` es un resumen **no técnico** para Alejandro — mantener ambos claros y separados (no volcar changelogs internos ni listas de archivos en `PROGRESO.md`).

> **ESTADO ACTUAL (`v0.12.7`, 30/12/2026 — Public Repo Ready):**
> - **Internacionalización (`EN` por defecto / `ES` seleccionable):**
>   - `ui/theme.slint`: `export global Lang { in-out property <bool> es: false; }`.
>   - `ui/app.slint`: `in-out property <bool> lang-es` + `callback set-lang(string)`; wizard ampliado a **4 pasos** (0 = `Keep English` / `Cambiar a español`, 1 = nombre, 2 = micro, 3 = código); selector `English / Español` en **Ajustes → Perfil y dispositivos**.
>   - `ui/debug.slint` y `ui/app.slint`: todas las cadenas visibles usan `Lang.es ? "Español" : "English"`.
>   - `src/friends.rs`: `Stored.lang` (`"en"` por defecto, `"es"` español) persistido en `amigos.json`; `SETTINGS_SECTIONS` actualizado con palabras clave bilingües (ES/EN).
>   - `src/msg.rs` / `src/call.rs` / `src/ui.rs`: `Action::SetLang(String)` sincroniza `Lang.es`, `lang-es` y `settings.lang`.
> - **Documentación pública de GitHub en inglés:** `README.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`, `LICENSE` (mismos términos Dragon56YT en inglés), `.gitignore` ampliado (`dist/`, `*.exe`, `*.exe.sig`, `*.log`, `*.bak`, `*.corrupto-*`), `.github/ISSUE_TEMPLATE/{bug_report,feature_request}.md` y `.github/pull_request_template.md`.
> - **Base multimedia y QoL completa** (voz Opus 48 kHz + AEC3/NS/Leveler + salas `walkie://` + overlay Win32 + bandeja + auto-actualización firmada + captura pantalla/ventana/región + cámara MF + H.264 MF con fallback JPEG + WASAPI process loopback + Modo Debug + transferencia P2P hasta 1 GB con oferta aceptar/guardar/rechazar + visor de imagen).
> - **Fixes QA `0.12.5` + 2ª pasada de bugs confirmados (`0.12.6-beta1`):**
>   - `capture.rs`: fix `t_us = 0` en GDI, downscale entero rápido.
>   - `video.rs` / `h264_mf.rs`: `VIDEO_STOP` inmediato, `frame_id` global monotónico, recuperación `Asm`, reset de keyframe al entrar par tardío, `Drop` limpio en Encoder/Decoder, caché SPS/PPS, `HAVE_OUTPUT` drena `while self.collect(out)? {}`.
>   - `camera_mf.rs`: `RGB32`/`NV12`/`YUY2` + búfer contiguo, warm-up y error real a UI.
>   - `loopback.rs`: process loopback excluyendo WalkieRust (Win10 20348+ / Win11), fix `BUFFER_SILENT = 0x2` (`AUDCLNT_BUFFERFLAGS_SILENT`), `ch_release` movido tras `recv_timeout`, seguimiento de salida en respaldo.
>   - `overlay.rs`: fix `monitor_work_area` (`rc_work` `(x,y,w,h)`), tope altura `.min(240)`.
>   - `xfer.rs`: chunks 64 KB sin `sleep(2ms)` por paquete (cede cada 4 chunks; prioridad QUIC `-10` de voz), progreso ~200 eventos, límite hasta 1 GB.
>   - `friends.rs`: buscador de Ajustes normaliza tildes sin borrar vocales (con test de regresión).
>   - `deeplink.rs`: `bring_front()` detecta también `"WalkieRust — EN LLAMADA"`, usa `SW_SHOW` + `SW_RESTORE`.
>   - `call.rs` / `ui.rs` / `hotkeys.rs` / `tray.rs`: patrón de prueba `kind: 3`, `eq_row` compara `cam`/`cam_hidden`, ocultar cámara despierta `video-ui`, `end_call`/`shutdown` resetean `ctl.ptt`, `ResetSettings`/`reset_category(0)` sincronizan `side*`/`desk*`/`auto_level`, `SetDevices` refresca sliders, `tray`/`hotkeys` persisten `last_mic_muted`, `HWND` sin `.max(0)`, `share_sel`/`fi` acotados, `chat_cleared` limpia ofertas/preview.
>   - `update.rs`: aviso visible de descarga/verificación y modal de instalación antes de reiniciar.
> - **Sistema de QA automatizado (`qa/run_qa.py` + `.github/workflows/qa.yml`):**
>   - Este PC no tiene `link.exe`, así que `cargo test`, `cargo clippy` y `cargo build --release` corren en GitHub Actions (`windows-latest`, ejecución manual `workflow_dispatch`). En local solo `cargo fmt` y `cargo check --offline --all-targets`.
>   - `qa/run_qa.py` (stdlib Python + Win32 `PrintWindow`/`BitBlt` + PNG encoder propio) mapea `cargo test` a la checklist `1.1`–`9.5`, prueba el `.exe` real (arranque, guía inicial, persistencia, instancia única, RAM/CPU abierta y minimizada) y toma 6 capturas PNG (`01_wizard`..`06_sala_llamada`).
>   - Nuevos tests: `file_offer_over_limit_and_reject_writes_nothing`, `probe_presence_reports_online_and_offline`, `hold_waiting_call_and_reset_settings_behave_cleanly` (`src/call.rs`), `video_stop_y_reinicio_3x_sin_quedar_en_negro` (`src/video.rs`), `file_transfer_over_iroh_verifies_blake3` actualizado a `RespondFileOffer`.
> - **Rediseño modular de UI (`30/12/2026`):**
>   - `ui/` dividido en módulos Slint (`ui/theme.slint`, `ui/components.slint`, `ui/debug.slint`, `ui/app.slint`) manteniendo el **100 % del contrato Rust** (`renderer-software` puro, sin sombras/blur/animaciones infinitas).
>   - Pantalla de llamada simplificada: dock inferior único (Micro, Sonido, Pantalla, Cámara, **Más `⋯`**, Colgar) + popover secundario (`Audio del PC`, `En espera`, `Silenciar sala`, `Dispositivos`, `Compacto`) y menú `⋯` por participante.
> - **Pasada de optimización extrema RAM/CPU/fluidez (`30/12/2026`):**
>   - `capture.rs`: `GdiCap::snapshot_scaled()` reutiliza el búfer BGRA y `x_map`, convierte y escala en **1 sola pasada** (elimina ~14,5 MB/frame de churn en 1080p); `downscale_into()` sin clon si ya cabe (`camera_mf.rs`).
>   - `video.rs`: `encode_jpeg()` sin clonar RGB; `Asm` reescrito a búfer plano único (`buf`/`lens`/`got`, 0 allocs/fragmento y liberación en `reset()`); `PeerVideoLane` y `RxFrame` pasan a `Arc<[u8]>` (8 B en vez de 6,2 MB al clonar a `video-ui`); `decode_loop` hace `shrink_to_fit` en `DECODE_Q` tras 10 s sin vídeo; `send_loop` reutiliza `peer_ids`/`conns`.
>   - `ui.rs`: `tile_of()` usa `SharedPixelBuffer::clone_from_slice` (1 `memcpy` en vez de bucle `get(i*3)` por píxel); caché `VIDEO_IMG_CACHE` por `(id, lane, gen)` para no reconstruir tiles sin cambios; coalescing ~30 fps en `video-ui`; `trim_working_set()` al parar vídeo y al colgar; `sleep_until_change` a pasos de 50 ms (3,3× menos despertares en reposo); overlay sin locks de `store_q`/`overlay::update` cuando está apagado.
>   - `yuv.rs`: `rgb_to_nv12` en bloques 2×2 con `split_at_mut` y `nv12_to_rgb` por pares de píxeles directos.
>   - `audio.rs` / `jitter.rs`: `Jitter::is_idle()` omite el bucle de 480 muestras/par cuando no hay audio de escritorio; `mixer()` fusiona voz+escritorio en 1 solo `peers.lock()`; sueño ocioso en `sender`/`mixer` de 50 → 120 ms.
>   - `main.rs`: `deeplink::register_protocol()` movido al hilo `enlaces` (no bloquea el arranque); Tokio `new_current_thread()` (1 hilo menos).
>   - `Cargo.toml`: `opt-level = 3` en `rusty-opus`, `sonora`, `image`, `zune-jpeg`, `png` manteniendo `opt-level = "s"` global.
> - **Pasada de latencia, ping y calidad de red (`30/12/2026`):**
>   - `jitter.rs`: arranque directo en `target: 1` (10 ms), bajada `good` de 500 → 300 tramas (3 s) y `DRIFT_OVER_FRAMES` de 50 → 30 (300 ms).
>   - `audio.rs`: Opus 48 kHz mono subido de 48 → **64 kbps** (`complexity = 5`, FEC + DTX, sigue holgado dentro de `MAX_OPUS_BYTES = 256`).
>   - `net.rs`: `initial_rtt = 10 ms`, `keep_alive_interval = 3 s` (mantiene hole-punching directo), búfers datagrama `64 KB → 256 KB` (cero descartes UDP en ráfagas 1080p/60 fps) y `ping_loop` a `1 s` (13 B/s).
>   - `video.rs`: `BURST` de `16 → 32` KB (keyframes 2× más rápidos), bitrate H.264 `w*h*fps*q/520` con techo `12 Mbps`, cola H.264 limitada a `< 2` frames (adiós retardo acumulado de 133 ms). Wire-safe: `VIDEO_FRAG_PAYLOAD` se mantiene en `1000` B para compatibilidad.
>   - `h264_mf.rs`: `event()` hace 3 `yield_now()` antes de `sleep(1ms)` para respuestas sub-ms en encoders HW.
>   - `ui.rs`: coalescing de `video-ui` a `16 ms` (~60 fps máx.) apoyado en `memcpy` + caché por `gen`.
> - **Pendiente:** ejecutar `qa` en GitHub Actions para medir RAM/CPU reales y revisar capturas, y validar en Windows real con 2 PCs. Nunca commitear ni pushear sin orden expresa. Nunca tocar `WalkieRust-v0.12.4.exe`.

## PRIORIDAD ABSOLUTA (GRABADA A FUEGO — los dos átomos de WalkieRust)
Esta app nace porque **Discord consume una barbaridad de RAM y tiene demasiada latencia**. Toda decisión técnica se juzga primero por estos dos átomos:
1. **RAM ridículamente baja** (sensación de tener la calculadora abierta: no malgastar megas en drivers GPU, runtimes pesados, cachés inútiles ni polling). **En reposo/minimizada: consumo mínimo real (liberar working set, 0 animaciones, 0 refrescos de UI, 0 % impacto en FPS del juego).**
2. **Latencia extremadamente baja y sin cortes** (boca a oído lo más cerca posible del mínimo físico del hardware).
Ninguna función se acepta si empeora cualquiera de los dos sin que Alejandro lo apruebe.

- **Objetivo de latencia:** < 40 ms añadidos por la app (idealmente bajar aún más en Beta con `IAudioClient3`). **Medirlo, no suponerlo.**
- **Objetivo de RAM y CPU (medir, no suponer):** CPU < 2 % en llamada de 4, ~0 % en reposo/minimizada; **medido en v0.4.0-alfa-dev (25/12/2026, con Opus + AEC3 en Rust puro): abierta `33,4 MB` WS / `10,1 MB` privada; minimizada `6,0 MB` WS (0,000 s CPU en 2 s); `.exe` `18,1 MB`.** Tope duro en llamada: < 80 MB.
- **Arranque instantáneo:** estamos en Rust; el código de amigo debe aparecer en **< 100 ms** (se calcula en local desde `identidad.key`, nunca esperar a `endpoint.online()` para mostrarlo).
- **Audio de baja latencia (reparto por etapas):** búfers WASAPI de baja latencia (`IAudioClient3`), prioridad MMCSS (`Pro Audio`), buffers circulares SPSC sin bloqueos ni reservas en callbacks, jitter buffer adaptativo real (no tope fijo que acumula retraso), corrección suave de deriva de reloj, audio fuera del bucle general de Tokio.
- **Cada filtro de audio (eco, ruido, etc.)** debe medir su coste real y poder apagarse por completo (coste 0 cuando está apagado).

## Decisiones cerradas por Alejandro (no volver a preguntar ni cambiar sin permiso)
- **Cancelación de eco (AEC):** va en **Alfa** (un amigo usa altavoces).
- **Salas con código (sin ser amigos):** va en **Beta**.
- **Overlay sobre el juego:** va en **Beta**.
- **Compartir pantalla / vídeo:** SÍ se incluye — **Beta 0.11 del roadmap nuevo (26/12/2026)** «Screen Sharing, Audio & Diagnostics», con 0 coste de CPU/RAM/latencia cuando no está activo. (Antes figuraba «al final de la Beta»; dejó de ser lo último de la etapa al fijarse el roadmap.)
- **Encriptación y seguridad reforzada:** va en **Beta** (`iroh` ya cifra QUIC/TLS 1.3 de extremo a extremo; en Beta se audita, se añade verificación de huella/identidad, protección reforzada de `identidad.key` y se muestra el estado E2E en la interfaz).
- **Interfaz actual:** se **mantiene tal cual en Dev y Alfa** (simple, sin terminal, suficiente para ir probando). En **Beta** se hace un **remake completo desde cero** (presentar primero 2-3 propuestas visuales a Alejandro para que elija).
- **Cierre de Dev:** es obligatoria una **prueba real con un amigo en otra casa**.
- **Plataforma:** solo Windows por ahora (dejar la lógica desacoplada de la UI para poder portar a móvil o web en el futuro).
- **Modelo:** P2P, sin servidor propio ni pagos. Se abre solo cuando el usuario quiere (no inicio con Windows).
- **Tamaño de llamada:** normalmente 2-4 personas, máximo 10 en malla completa.

## Reglas de trabajo (leer antes de tocar nada)
1. Lee `PLAN.md`, `PROGRESO.md` y el código afectado antes de editar.
2. Alejandro **no instala compiladores**: todo se compila en GitHub Actions (Windows) y él descarga el `.exe` (idealmente desde GitHub Releases, sin cuenta). Habla siempre en español.
3. Haz **una tarea cada vez**. No avances de etapa hasta cumplir su criterio de cierre.
4. **No digas que algo funciona si no se ha compilado o probado** en el entorno correspondiente.
5. No hagas cambios estéticos en `ui/app.slint` durante Dev ni Alfa (solo controles mínimos funcionales si una tarea lo exige).
6. Añade pruebas automáticas (`cargo test`) para cada módulo de lógica pura o protocolo que toques/arregles.
7. Al terminar cada tarea, actualiza `PROGRESO.md` (casillas, barra, historial con fecha y modelo). Marca `[x]` **solo** lo comprobado.
8. No cambies decisiones de este plan ni metas funciones de "Descartado" sin preguntarle a Alejandro.

## Arquitectura y estado técnico actual
- **Lenguaje / red:** Rust estable. `iroh` 1.x (QUIC/TLS, preset `N0`, repetidores públicos sin garantías de latencia ni ancho de banda). Audio: `cpal` (WASAPI en Windows).
- **Interfaz:** `slint` solo con `renderer-software` en Dev (sin OpenGL/GPU: baja la RAM de `108 MB` WS / `82 MB` privada a `33 MB` WS / `9,8 MB` privada y minimizada a **`6,0 MB` WS**; 0 impacto en GPU/FPS del juego). Reevaluar en Beta si hace falta aceleración gráfica puntual.
  - *Nota de licencia:* revisar antes de la 1.0 si aplica Royalty-Free o GPLv3 según cómo se distribuya (uso personal/open-source vs binario cerrado).
- **Cifrado:** `iroh` (QUIC/TLS) cifra de extremo a extremo (incluyendo tráfico por repetidor). No es WebRTC: no aplica DTLS-SRTP ni TURN.
- **Identidad y datos:** `SecretKey` en `%APPDATA%\WalkieRust\identidad.key`; el código de amigo es el `EndpointId`. **Nunca mostrar, loguear ni subir la clave.** Amigos, grupos y ajustes en `amigos.json`.
- **Protocolo actual (`v0.4.0-alfa-dev`, Opus 48 kHz):**
  - ALPN: `walkierust/alfa1`.
  - Datagramas: `[0, seq u32 LE, opus...]` (Opus 48 kHz mono 10 ms, ~48 kbps, complejidad 5, FEC + DTX), `[4, last_seq u32 LE]` (fin de frase), `[1, ts u64 LE]` (ping), `[2, ts u64 LE, rx_frames u32 LE]` (pong + contador "te reciben").
  - Streams uni de control: `I1 lista`, `J1`, `R1`, `B1`, `V1`, `Q1` (despedida limpia), `N1 nombre` (miniperfil), `A1 id`, chat `[3, len u16 LE, utf8]`.
- **Separación de módulos:** actual `audio`, `call`, `friends`, `hotkeys`, `jitter`, `msg`, `net`, `sounds`, `spsc`, `state`, `ui`.
  - *Mejora recomendada (Dev/Alfa):* extraer `protocol.rs` (codificación/decodificación de paquetes y saludos, con tests unitarios) y, más adelante, separar `chat.rs` / `report.rs` de `call.rs` (hoy `call.rs` tiene 751 líneas mezclando todo).

## Fallos reales confirmados en el código (por lectura, sin compilar aún)

### Audio (`src/audio.rs`, `src/jitter.rs`, `src/main.rs`, `src/spsc.rs`)
- `main.rs:46-48`: `set_devices` solo se llama si `input.is_some() || output.is_some()`. Con dispositivos predeterminados `rebuild` **nunca arranca** y no existen streams.
- `audio.rs:193-256`: el micro se abre siempre (no solo en llamada o prueba de micro). Además, si falla abrir el micro (`rebuild` sale con `?` en línea 184/211), **tampoco se abre la salida** (no se oye el timbre ni a los amigos).
- `audio.rs:239`: el `Resampler` de salida se recrea en **cada callback** → chasquidos constantes.
- `audio.rs:270-285`: en `sender`, `have` se reinicia a 0 en cada iteración del bucle mientras `chunk` se conserva parcialmente → **descarta muestras** cada vez que `ring_in` se vacía.
- `audio.rs:334`: `mixer` llena hasta `AHEAD * 2` = ~80 ms en `ring_out` antes de dormir.
- `audio.rs:294-296` y `340-354`: `sender` mete audio ya remuestreado a 24 kHz en `test_ring` y `mixer` **lo remuestrea otra vez** → prueba de micro acelerada/distorsionada.
- `audio.rs:358-364`: cuando `test` está apagado, `mixer` vacía `test_ring` en bucle aunque debería no escribirse en `sender`.
- `audio.rs:186, 224`: falla si el dispositivo no entrega `f32` (no soporta `i16`/`u16`/`f64`).
- `audio.rs:158-165`: si se desconecta **solo** el micro o **solo** la salida, resetea **ambos** a `None`.
- `audio.rs:312` y `jitter.rs:11`: reserva `Vec` en heap cada 5 ms (200 allocs/s al enviar, + 200 allocs/s por participante en `BTreeMap<u32, Vec<f32>>`).
- `audio.rs:386`: limitador duro (`clamp(-1.0, 1.0)`) → distorsión digital desagradable si dos personas hablan fuerte a la vez.
- `audio.rs:105` y `main.rs:108`: dos hilos distintos tienen el mismo nombre `"voz"`.
- `jitter.rs:57-63`: cualquier silencio (PTT suelto o pausa por voz) entra como underrun, sube `cuts` y aumenta `target` hasta 80 ms.
- `jitter.rs:73-79`: deriva de reloj descarta una trama entera de golpe (5 ms → clic audible). Comparación `seq < self.next` no es segura ante desbordamiento de `u32`.
- `jitter.rs:101-121`: `Resampler` lineal sin filtro paso bajo (aliasing al bajar de 48 kHz → 24 kHz).
- `spsc.rs:12-13`: `head` y `tail` comparten línea de caché (false sharing menor entre hilos; fácil de alinear en Beta).

### Red y llamadas (`src/net.rs`, `src/call.rs`, `src/friends.rs`, `src/hotkeys.rs`, `src/ui.rs`)
- **CRÍTICO (`net.rs:203` vs `304`):** `conn_task` y `ping_loop` usan cada uno su propio `Instant::now()`. Al calcular el ping en `PONG` (`net.rs:269`), resta dos relojes distintos → **el ping está roto** (suele marcar 0 ms).
- **CRÍTICO (`call.rs:648-650` vs `465`):** durante `recon`, `handle_tick` marca `J1` **sin añadir `id` a `st.pending`**. Cuando llega `DialedOk`, `st.pending.get(&id)` es `None` y **cierra su propia reconexión**.
- **CRÍTICO (`call.rs:353-354, 504-505, 515-516`):** `R1` y `B1` se envían con `tokio::spawn` y se llama a `close_conn` al instante → se pierden.
- **CRÍTICO (`call.rs:521-527`):** al reconectar (`Hello::Join`), nunca se borra `id` de `ctx.recon` → sigue marcando cada 2 s durante 30 s y luego dice que se perdió la conexión.
- **CRÍTICO (`call.rs:564-575`):** colgar no envía despedida → el otro lado siempre lo trata como caída y reintenta 30 s.
- **CRÍTICO (`call.rs:162-173, 186-193, 552-559`):** al invitar a un 3.º en mitad de llamada, si un participante ya existente tiene `EndpointId < nuevo`, **ninguno de los dos marca al otro** (fallo de malla).
- **SEGURIDAD (`call.rs:560-563` y `net.rs:179`):** `NetEvent::Chat` no comprueba que el remitente sea amigo ni que esté en la llamada → cualquiera puede inyectar mensajes.
- `net.rs:295`: `voice_thread` mantiene `peers.lock()` mientras llama a `send_datagram`, compitiendo con el mezclador de audio.
- `net.rs:239`: un único stream uni fallido hace `break` y tira toda la conexión.
- `net.rs:13`: `V1` nunca se envía; distinto ALPN da error genérico de conexión en vez de "versión incompatible".
- `call.rs:21-22`: `DIAL_TIMEOUT` (15 s) y `RING_TIMEOUT` (60 s) desalineados.
- `call.rs:723`: `informe_YYYYMMDD.txt` sobrescribe informes del mismo día (falta `HHMMSS`).
- `friends.rs:89-93`: si `amigos.json` está corrupto, carga una lista vacía y el siguiente `save()` **borra todos los amigos** (no hace escritura atómica `.tmp`).
- `hotkeys.rs:98-104`: al capturar tecla, registra globalmente todas las letras/F1-F12/Espacio/Tab/Intro (secuestra el teclado, sin cancelar con `Esc`). Además `global-hotkey` usa `RegisterHotKey`, que **consume la tecla** y no llega al juego/chat.
- `ui.rs:275, 382-383`: refresca y reemplaza todo el `ModelRc` de dispositivos cada 3 s aunque no cambie (resetea desplegables abiertos); `on_set_input`/`output` selecciona por índice en lugar de nombre.
- `ui.rs:237` y `audio.rs:167, 283, 335` y `hotkeys.rs:94`: bucles de sondeo constantes incluso en reposo (50–150 ms, y 1–2 ms en hilos de audio).

---

# Hoja de ruta
Etapas: **Dev** (no se puede usar) > **Alfa** (se usa, incompleta) > **Beta** (funciona bien + interfaz final) > **1.0** (completa) > **Posteriores**.
El orden dentro de cada etapa es el orden de trabajo.
Marcas: `[NUEVO]` idea añadida; `[MEJORA]` idea existente rediseñada/afinada; `[MOVIDO]` cambiada de etapa respecto al plan previo.

## ROADMAP OFICIAL (Alejandro, 26/12/2026 — planificación propuesta, sujeta a cambios)
> Sustituye a la planificación hacia delante de este documento (las fases Dev/Alfa/Beta 1-7 de abajo ya están hechas y quedan como historial). La versión vive SOLO en `Cargo.toml` (ahora `v0.11.0-beta2`).

**CERRADA · Beta 0.10 — `v0.10.0-beta7` · Bug Hunt & Engineering Quality** *(compilada y auditada; falta probarla en vivo)*
- Auditoría estática *(hecha — `AUDITORIA.md`)*.
- Auditoría dinámica *(hecha — `BUG_HUNT.md`)*.
- Seguridad y vulnerabilidades *(cubiertas en `AUDITORIA.md`)*.
- Pruebas de estrés *(hechas — SPSC 200k muestras, jitter 12k tramas con pérdida/reorden/duplicados, fuzzing-lite con 40k entradas malformadas)*.
- Corrección de defectos *(hecha — todas las correcciones de la auditoría y la caza de bugs, con tests de regresión)*.
- Validación integral *(hecha en sandbox: 51/51 tests no-red, clippy 0 avisos, fmt limpio, Release de 24 MB; PENDIENTE: Windows real y prueba con dos PCs)*.
Sin funcionalidades nuevas y sin cambio de versión. CERRADA por Alejandro (26/12/2026) para arrancar la 0.11.

**ACTUAL · Beta 0.11 — Screen Sharing, Audio & Diagnostics** *(v0.11.0-beta2 · 7/7 FASES HECHAS — especificación íntegra de Alejandro en «BETA 0.11 — ESPECIFICACIÓN COMPLETA», sección siguiente)*
- **Fase 1 · Debug Mode Foundation — HECHA** (`v0.11.0-beta1`: `diag.rs` promovido a sistema integrado — activación en Ajustes → Avanzado → Diagnóstico, panel en vivo con gráficas, Call Quality Summary e informe exportable; coste 0 apagado).
- **Fase 2 · Mic Sidetone — HECHA** (copia local en el hilo de mezcla, sin red, volumen 0–200 % propio, solo en llamadas, referencia AEC, ajustes + panel AUDIO de llamada, persistido).
- **Fase 3 · Captura de pantalla y cámara — HECHA** (`src/capture.rs` GDI FFI: monitor/ventana/región/patrón, exclusión de la propia ventana con `SetWindowDisplayAffinity`, escalado de caja; diálogos CABINA completos; enumeración de cámara MF PENDIENTE de la siguiente beta con el carril ya completo).
- **Fase 4 · Transporte de vídeo — HECHA** (`src/video.rs`: JPEG→fragmentos→reensamblador que tira lo incompleto, cola de decodificación acotada, hilo aparte, mosaico receptor con ocultar cámara por persona, voz siempre prioritaria; `protocol.rs` con carril tipado `Lane`).
- **Fase 5 · Audio del escritorio — HECHA** (`src/loopback.rs` WASAPI loopback FFI: jitter aparte, volumen/silencio propios, aviso anti-retroalimentación).
- **Fase 6 · Integración y estrés — HECHA** (tres cadenas simultáneas ×300, fuzz 2000 datagramas + supervivencia, 60 fps sostenidos con parada limpia, panel de diagnóstico con datos reales de vídeo/sidetone).
- **Fase 7 · Pulido final — HECHA** (integración CABINA, 3 rondas de auditoría visual Xvfb+VLM, documentación, `v0.11.0-beta2`, Release 24,9 MB; clippy 0, 74 tests no-red).
- **PENDIENTE de Windows real:** GDI/exclusión, cámara MF, WASAPI loopback y la prueba en vivo con dos PCs (el sandbox es Linux sin UDP real: los E2E de iroh fallan solo aquí, en CI pasan).
- Compartir pantalla y vídeo: selección de ventana, monitor y región (candidatos ya anotados: `windows-capture` + `iroh-live` MoQ; 0 coste apagado).
- **Cámara y webcam (incorporación nueva):** cámaras de Windows, incluido el móvil como webcam; cámara y pantalla simultáneas.
- Compartir audio del escritorio · Controles de privacidad · Call Quality Summary · Exportación de diagnósticos.

**Beta 0.12 — Extreme Performance**
- Reducción extrema de latencia · optimización de RAM · reducción de CPU.
- Arranque instantáneo · cambios de interfaz inmediatos.
- Optimización de hilos, buffers y memoria.
- Mediciones comparativas mediante Debug Mode.

**Beta 0.13 — Open Source & Localization**
- Traducción completa al inglés · README ES/EN · documentación.
- Revisión de licencias (Slint, iroh, Opus, `sonora`…) · limpieza del repositorio.
- Publicación del repositorio · releases públicas.

**Beta 0.14 — Secure Auto Update** ✅ *(hecha por adelantado, 27/12/2026)*
- Comprobación de versiones · descarga automática.
- Verificación criptográfica · instalación segura.
- Recuperación ante fallos · conservación de la versión anterior.

**Beta 0.14.1 → 0.14.x — Final Stabilization**
- Corrección de bugs · pruebas reales prolongadas.
- Ajustes y pulido · validación de todas las funcionalidades.
- Documentación definitiva · últimos retoques que Alejandro decida necesarios.

**LANZAMIENTO ESTABLE · WalkieRust 1.0** — producto terminado, probado y estable.

**POST 1.0 — nuevas líneas de desarrollo**
- Auto Gaming Mode configurable por juego · DND Exceptions.
- Temas y colores personalizados · protección opcional de IP mediante repetidores.
- Privacidad y seguridad reforzadas · evolución hacia WalkieRust 2.0.

*(Sujeto a cambios.)*

---

## BETA 0.11 — ESPECIFICACIÓN COMPLETA (Alejandro, 26/12/2026) · v0.11.0 · Multimedia & Diagnostics
> Especificación recibida de Alejandro el 26/12/2026, transcrita íntegra y organizada por secciones sin perder ningún requisito. El desarrollo se organiza en 7 fases (§4, nada simultáneo). **La congelación de la Beta 0.10 ya está levantada por Alejandro («arrancamos 0.11», 26/12/2026): la 0.11 está en desarrollo, empezando por la Fase 1 (Debug Mode Foundation).**

**Próxima gran actualización: Multimedia & Diagnostics** — ampliación de las capacidades de comunicación, monitorización y diagnóstico de WalkieRust. Bloques: **Screen Sharing** (pantalla, ventanas, regiones y cámara) · **Camera & Video** (webcam y cámaras integradas o conectadas) · **Mic Sidetone** (monitorización local de micrófono) · **Debug Mode** (diagnóstico técnico y rendimiento).

### 1. SCREEN SHARING · Compartir pantalla, cámara y vídeo
**Funcionalidad principal de Beta 0.11 — el bloque más grande de toda la actualización.** Objetivo: que WalkieRust tenga un sistema completo de transmisión multimedia P2P — compartir pantallas, ventanas, regiones, webcams y audio del escritorio, con buena calidad y latencia reducida. No debe parecer un añadido improvisado: **debe integrarse visualmente en CABINA y funcionar como parte natural de la llamada.**

**1.1 Fuentes de captura de pantalla** — el usuario debe poder elegir exactamente qué quiere compartir:
- **Pantalla completa:** uno de los monitores disponibles (identificar cada monitor y mostrar su resolución).
- **Ventana específica:** una aplicación o ventana concreta; aunque cambies de aplicación, solo se transmite la ventana seleccionada.
- **Región personalizada:** un rectángulo de la pantalla transmitido exclusivamente.
- **Excluir WalkieRust de la captura:** opción para evitar mostrar accidentalmente los controles de la propia llamada.

**1.2 Cámara y webcam (incluida en Beta 0.11 — incorporación nueva):** permitir utilizar las cámaras disponibles en Windows para transmitir vídeo durante una llamada.
- Dispositivos compatibles: 1) webcam USB externa; 2) cámara integrada de portátil; 3) cámara integrada o conectada al ordenador; 4) cámaras de móviles que Windows exponga como dispositivos de cámara; 5) otros dispositivos compatibles que Windows permita mediante sus interfaces de captura. En particular: la cámara del móvil como webcam cuando esté conectada mediante las funciones compatibles de Windows, **sin limitar WalkieRust a un modelo concreto de teléfono**.
- La aplicación debe enumerar los dispositivos de cámara disponibles y permitir seleccionar cuál utilizar.
- **Funciones de cámara:** seleccionar cámara · vista previa local antes de transmitir · activar/desactivar rápidamente · cambiar de cámara durante una llamada · detectar desconexiones · recuperar el dispositivo cuando vuelva a estar disponible · activar/desactivar la cámara sin abandonar la llamada · elegir resolución · elegir FPS · configurar calidad y bitrate · activar/desactivar la vista previa propia · recordar el último dispositivo seleccionado · mostrar claramente cuándo la cámara está activa · indicador visible de transmisión.
- **Resoluciones y FPS:** 480p bajo consumo · 720p equilibrada · 1080p alta calidad · 1440p muy alta (si está disponible) · 2160p/4K máxima (si está disponible). FPS: 15 / 30 / 60. **No se ofrecen combinaciones que el dispositivo no soporte como si estuvieran garantizadas: WalkieRust tiene que consultar los formatos reales de cada cámara.**
- **Experiencia de cámara durante la llamada:** **(A) cámara independiente** — transmitir únicamente tu webcam, sin compartir pantalla; **(B) cámara + pantalla simultáneamente** — compartir el escritorio y mantener la webcam activa (el receptor debería ver ambas fuentes: la pantalla como contenido principal y la cámara en una pequeña ventana superpuesta). Cambios de disposición: pantalla principal + cámara pequeña · pantalla y cámara lado a lado · cámara ampliada · ocultar temporalmente la cámara del emisor desde el receptor sin detener la transmisión. La visualización debe adaptarse al tamaño de la ventana.
- **Privacidad de cámara:** no activar nunca la cámara al entrar en una llamada automáticamente · solicitar autorización antes de iniciar la transmisión · indicador inequívoco cuando se transmite · permitir apagar la cámara inmediatamente · no capturar si WalkieRust está minimizado, salvo que el usuario haya iniciado expresamente la transmisión y esa sea la conducta configurada · no almacenar fotografías ni grabaciones. **La cámara y la pantalla deben tener ciclos de vida independientes.**

**1.3 Resolución, FPS y calidad de pantalla:** 480p conexiones limitadas y bajo consumo · 720p equilibrada · 1080p alta calidad · 1440p muy alta · 2160p/4K máxima calidad disponible. FPS: 15 / 30 / 60. Además: bitrate configurable · calidad automática · calidad manual · indicador de resolución real transmitida · FPS reales alcanzados · bitrate efectivo · aviso cuando no se pueda mantener la calidad seleccionada. **No una lista de opciones decorativa:** las combinaciones están condicionadas por las posibilidades reales del dispositivo, el encoder y la conexión. **4K a 60 FPS es un objetivo de compatibilidad cuando el hardware y la red lo permitan, no una garantía universal.**

**1.4 Controles de transmisión** (accesibles desde la pantalla de llamada y desde una pequeña barra específica de compartición): 1) iniciar transmisión · 2) pausar transmisión · 3) reanudar transmisión · 4) detener transmisión · 5) cambiar fuente de captura · 6) cambiar resolución · 7) cambiar FPS · 8) activar/desactivar cursor · 9) activar/desactivar audio del escritorio · 10) consultar el estado de transmisión · 11) activar/desactivar webcam · 12) cambiar de cámara · 13) abrir la previsualización de cámara · 14) cambiar la distribución de pantalla y cámara.

**1.5 Audio del escritorio (incluido en Beta 0.11) — parte importante, NO confundir con el micrófono:** captura independiente del audio que reproduce Windows.
- Escenario de referencia: juegas a GTA · compartes pantalla · activas el audio del escritorio → tu amigo escucha el juego · tu amigo también escucha tu voz por el canal normal de WalkieRust · y si activas la webcam, también puede verte.
- Configuración: activar/desactivar audio del escritorio · volumen del audio compartido · silenciar el audio compartido sin silenciar el micrófono · silenciar la voz sin detener la transmisión · recordar la última configuración utilizada.
- Técnica: captura de audio de loopback de Windows mediante **WASAPI**, si la implementación actual lo permite.
- **La voz conserva prioridad absoluta.** El audio del escritorio será un flujo independiente, con su propia gestión de buffers y sin bloquear la ruta crítica del micrófono. También hay que evitar que el audio remoto vuelva a capturarse accidentalmente y produzca ecos o duplicaciones.

**1.6 Experiencia del receptor** — cuando alguien comparta pantalla o cámara, los demás deben poder: ver la transmisión dentro de WalkieRust · ampliarla a pantalla completa · ajustarla al tamaño de la ventana · verla a resolución original · salir de pantalla completa · consultar quién está compartiendo · consultar la calidad de recepción · silenciar exclusivamente el audio compartido · mostrar u ocultar individualmente la cámara de participantes · cambiar la disposición de los vídeos. En llamadas con varios participantes, la interfaz debe organizar las cámaras sin desbordamientos. **Distinción visual clara entre quien está compartiendo pantalla y quienes únicamente tienen la cámara encendida.**

**1.7 Permisos y privacidad (no dejar para una actualización posterior):** mostrar siempre qué fuente se está compartiendo · previsualizar la captura antes de comenzar · permitir detener la transmisión inmediatamente · no transmitir nada antes de pulsar «Compartir» · permitir controlar quién puede iniciar una transmisión · permitir detener una transmisión cuando sea necesario · no activar nunca la captura de escritorio o cámara automáticamente al entrar en llamada. **Primera implementación:** transmisiones de pantalla limitadas a un emisor simultáneo por sala; cámaras independientes de los participantes según los recursos disponibles.

**1.8 Arquitectura y rendimiento (condiciones estrictas):**
- Estudiar `iroh-live` / Media over QUIC.
- Evaluar `windows-capture` (Windows Graphics Capture).
- Investigar las APIs de captura de cámaras disponibles en Windows.
- Priorizar codificación por hardware cuando esté disponible; considerar **NVENC, Intel Quick Sync y AMD AMF** según dispositivo, con fallback compatible.
- Separar completamente audio de voz, audio del escritorio y vídeo.
- Permitir descartar frames de vídeo atrasados antes que acumular latencia.
- **La voz debe tener siempre prioridad.**
- No reservar recursos de captura ni codificación cuando no se comparte nada; no aumentar el consumo de RAM en reposo.
- Liberar correctamente cámaras, encoders y buffers al detener una transmisión.
- Gestionar varias fuentes de vídeo simultáneas sin que cada participante provoque un consumo desproporcionado. **El vídeo no puede bloquear, retrasar o perjudicar la comunicación de voz.**

### 2. MIC SIDETONE · Escuchar tu propio micrófono
Funcionalidad complementaria: poder escucharte a ti mismo directamente por los auriculares mientras hablas. En **Ajustes → Audio → Monitorización de micrófono:** activar Sidetone (ON/OFF) · volumen de monitorización independiente (p. ej. 35 %) · solo durante llamadas.
- **Requisitos:** 1) interruptor ON/OFF · 2) volumen independiente · 3) funcionamiento en tiempo real · 4) disponible durante llamadas · 5) opción de probarlo antes de entrar · 6) recordar la configuración · 7) adaptarse a los cambios de auriculares · 8) **no transmitir tu voz dos veces** · 9) no afectar al nivel de volumen que reciben los demás · 10) coste adicional prácticamente nulo cuando está desactivado.
- **Precaución técnica:** la monitorización debe tomar una copia local de la captura del micrófono y enviarla a la salida de audio **sin pasar por la red**. Si se usan altavoces puede producirse realimentación acústica → advertencia y comportamiento prudente cuando el sistema detecte esa configuración. Tampoco debe introducir esperas en el procesamiento de la voz que se transmite a los demás.

### 3. WALKIERUST DEBUG MODE · El laboratorio técnico
**Una de las funciones más importantes de la beta** — la funcionalidad que más hay que aprovechar para el desarrollo futuro. Base actual: instrumentación temporal en `diag.rs`, que registra métricas cuando se activa `WALKIERUST_DEBUG=1`. Propuesta: convertirla en **sistema de diagnóstico integrado** en WalkieRust. Objetivo: poder investigar problemas técnicos sin tener que modificar código cada vez. *(Nota: no es el «monitor de recursos en pantalla» descartado — este panel es bajo demanda, apagado por defecto y coste 0 apagado.)*
- **3.1 Activación — Ajustes → Avanzado → Diagnóstico → Modo Debug:** activar modo Debug · desactivar modo Debug · abrir panel de diagnóstico · exportar informe · restablecer estadísticas de la sesión. Desactivado por defecto; cuando está desactivado no mantiene timers, consultas, buffers históricos ni procesos adicionales innecesarios.
- **3.2 Panel general de rendimiento:** CPU (uso del proceso WalkieRust) · RAM Working Set (memoria física residente) · Private Bytes (memoria privada comprometida) · Threads (hilos activos) · Process Uptime (tiempo de ejecución) · UI Refresh (frecuencia real de refresco de interfaz, si se instrumenta) · Allocation (estadísticas de asignación, únicamente si pueden medirse sin instrumentación invasiva).
- **3.3 Diagnóstico de red (por participante):** RTT (ida y vuelta) · jitter (variación temporal de paquetes) · packet loss · late packets · route (directo o repetidor) · TX (datos transmitidos por segundo) · RX (datos recibidos por segundo) · Connection State (estado real de conexión) · Reconnects (reconexiones de la sesión). Gráficas temporales de RTT y jitter para identificar picos.
- **3.4 Diagnóstico de audio:** Input Level · Output Level · Input/Output Sample Rate · Input Overruns · Output Underruns · Dropped Frames · PLC (recuperaciones por pérdida) · FEC (recuperaciones por redundancia) · Jitter Buffer (tamaño y evolución) · Opus Encode/Decode (tiempo de codificación/decodificación) · AEC Cost (coste del cancelador de eco) · NS Cost (coste de reducción de ruido) · Leveler (actividad del igualador de volumen) · Sidetone (estado y coste de monitorización). Estadísticas individuales de cada participante.
- **3.5 Diagnóstico de vídeo y cámara:** fuente de vídeo activa · dispositivo de captura · resolución configurada/efectiva · FPS configurados/reales · bitrate configurado/efectivo · frames capturados/descartados · tiempo de captura/codificación/decodificación/renderizado · encoder utilizado · estado de captura · estado de la cámara · estado del audio del escritorio · número de fuentes de vídeo activas · si el dispositivo utiliza codificación por hardware o software.
- **3.6 Gráficas en directo:** no únicamente tablas de números — pequeñas gráficas de evolución (RTT de red, CPU, RAM privada…) y consulta del historial de los últimos minutos de una llamada. Buffer circular limitado en memoria que conserve únicamente las métricas recientes y se elimine al cerrar la sesión (no hace falta histórico infinito).
- **3.7 Exportación de informes (botón EXPORTAR INFORME DEBUG):** genera un archivo `.txt` con versión de WalkieRust · sistema operativo · duración de llamada · estadísticas de memoria y CPU · métricas de red · métricas de audio · métricas de vídeo y cámara · eventos relevantes · errores encontrados. **No guardará conversaciones, grabaciones de audio ni claves privadas; tampoco expondrá secretos de invitación o información sensible de los participantes.**
- **3.8 Call Quality Summary (integrado con Debug Mode; también mostrable como resumen al finalizar la llamada):** duración total · RTT medio · pérdida de paquetes · underruns · participante remoto · informe técnico disponible para exportar. **El RTT nunca debe presentarse como latencia boca-a-oído.** Opción en Ajustes para mostrarlo automáticamente al finalizar cada llamada. Informes locales: el usuario decide si conservarlos o exportarlos.

### 4. Cómo organizar el desarrollo de Beta 0.11
**No implementar todos los sistemas simultáneamente** — la actualización tiene complejidad suficiente para necesitar un orden de trabajo cuidadoso:

| Fase | Contenido |
|---|---|
| **1 · Debug Mode Foundation** | Reutilizar `diag.rs`, conectar las métricas existentes, instrumentar las necesarias y crear la interfaz del panel de diagnóstico. Permite medir las siguientes fases desde el principio. |
| **2 · Mic Sidetone** | Monitorización local de micrófono, su volumen independiente y su integración con los dispositivos de audio. |
| **3 · Screen Capture & Camera Capture** | Captura de pantalla completa, ventanas, regiones y cámaras: enumeración y selección de dispositivos, previsualización y controles de privacidad. |
| **4 · Video Transport** | Codificación, transporte P2P, decodificación, resolución, FPS, bitrate y reproducción en el receptor. Compatibilidad con pantalla y cámaras simultáneas. |
| **5 · Desktop Audio Sharing** | Captura WASAPI loopback, transporte independiente, reproducción remota y controles de volumen. |
| **6 · Integration & Stress Testing** | Llamada + vídeo + cámara + audio del escritorio + Debug Mode simultáneos. Revisión de consumo, latencia, memoria y estabilidad. |
| **7 · Final Polish** | Integración completa en CABINA, ajustes, documentación, tests y compilación Windows. |

### 5. Condiciones de aceptación de Beta 0.11
**No dar la beta por terminada simplemente porque haya siete apartados implementados:**

| Área | Condición para darla por terminada |
|---|---|
| Captura de pantalla | Pantalla, ventana y región funcionan correctamente |
| Cámara | Webcams USB, cámaras integradas y dispositivos reconocidos por Windows funcionan |
| Vista previa | Se ve exactamente la fuente seleccionada antes de transmitir |
| Vídeo | Resoluciones y FPS seleccionables y verificados |
| Cámara + pantalla | Ambas fuentes pueden transmitirse simultáneamente |
| Calidad | Adaptación cuando hardware o red no soportan la configuración |
| Audio escritorio | Se escucha sin duplicaciones ni interferencias con el micrófono |
| Voz | No pierde prioridad cuando se comparte pantalla o cámara |
| Sidetone | Monitorización local sin duplicar la transmisión remota |
| Debug | Métricas fiables y diferenciadas por subsistema |
| Summary | Resumen correcto al terminar la llamada |
| Rendimiento | Medición comparativa con Debug desactivado y activado |
| Seguridad | Sin captura ni transmisión accidental; archivos de diagnóstico saneados |
| Estabilidad | Sin fugas, bloqueos ni errores importantes tras pruebas prolongadas |
| Windows | Compilación y pruebas reales en Windows |

**Pruebas que se exigen especialmente:** compartir 1080p mientras se habla · 4K mientras se habla en hardware compatible · webcam y pantalla simultáneamente · cambiar de webcam durante una llamada · desconectar la webcam y volver a conectarla · cámara integrada del portátil · móvil como cámara cuando Windows lo reconozca · compartir audio del escritorio y micrófono simultáneamente · cambiar de ventana compartida durante una llamada · cambiar de monitor · pausar y reanudar · desconectar Internet durante una transmisión · recuperar una conexión · cerrar WalkieRust con una transmisión activa · compartir pantalla y cámara en llamada grupal · activar Debug durante una llamada y medir cuánto coste añade · desactivar Debug y comprobar que desaparece el trabajo adicional.

**Grupos:** empezar validando 2, 3 y 4 participantes y después ampliar las pruebas. **No dar por hecho que la calidad 4K es viable para todos los participantes de una malla P2P.**

*(Especificación de Alejandro, 26/12/2026 — sujeta a cambios.)*

---

## Dev (0.3.x): que compile, que suene bien y que no pierda datos
No tocar el diseño estético de la interfaz.

1. **GitHub Actions + `cargo test`:** compilar en Windows y añadir pruebas unitarias (`Resampler`, `Jitter`, `protocol.rs`). Cada fallo arreglado añade su test cuando aplique.
2. **Extraer `protocol.rs` `[NUEVO]`:** mover codificación/decodificación de datagramas y saludos desde `net.rs` con tests automáticos (incluye comparar secuencias de forma segura frente a wraparound `u32`).
3. **Arreglar arranque de audio con dispositivos predeterminados** (`main.rs`).
4. **Ciclo de vida correcto de micro y salida:** micro abierto solo en llamada o prueba de micro; salida abierta para llamada, prueba o timbre. Si el micro falla, **la salida debe seguir funcionando** `[NUEVO]`. Si se desconecta un dispositivo, resetear solo ese `[NUEVO]`.
5. **Arreglar chasquidos de `Resampler`**, conservar muestras parciales en `sender` (`have`/`chunk`), quitar doble remuestreo en prueba de micro y no escribir en `test_ring` si `ctl.test == false`.
6. **Bajar búfer fijo de `mixer`** (`AHEAD * 2` → objetivo bajo medible, evitando acumulación de ~80 ms) y añadir **soft-clipper** suave en vez de `clamp` duro `[NUEVO]`.
7. **Corregir `Jitter`:** no contar silencios como cortes (añadir flag `fin de frase` / marcador en cabecera o detección limpia de silencio `[MEJORA]`), no descartar tramas enteras de golpe por deriva, y quitar `Vec` por trama cuando sea sencillo.
8. **Admitir formatos de dispositivo distintos de `f32`** (`i16`, `u16`, `f64`).
9. **Arreglar ping roto (`net.rs:203` vs `304`)** usando un único origen monotónico de tiempo (o enviando el timestamp en el payload y guardándolo en la conexión) `[NUEVO]`.
10. **Guardado seguro mínimo de `amigos.json` `[MOVIDO de Beta]`:** escritura atómica (`.tmp` → rename) y no sobrescribir nunca un archivo dañado (renombrar a `.corrupto` y avisar). Evita perder amigos durante las pruebas.
11. **Log automático + `panic hook` + nombres de hilo únicos** (sin claves ni IPs); timestamp `HHMMSS` en `informe_YYYYMMDD_HHMMSS.txt` `[MEJORA]` e incluir el log y tipo de ruta `iroh` (directo vs repetidor) `[NUEVO]` en "Guardar informe".
12. **Sin ventana negra de consola en release `[MOVIDO de Alfa]`:** `#[cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` (los errores/panics ya quedan en el log del paso 11).
13. **Publicar `.exe` en GitHub Releases** con nombre claro (`WalkieRust-v0.3.x-dev.exe`), para que el amigo descargue sin cuenta de GitHub. Recortar features innecesarias de `tokio` si reduce tiempo de compilación/tamaño `[NUEVO]`.
14. **Prueba real con un amigo en otra casa.**

**Cierre de Dev:** dos PCs en casas distintas hablan 10 minutos, se entienden sin chasquidos ni cortes raros, y el ping y el informe muestran datos reales.

## Alfa (0.4–0.6): usable con amigos y altavoces
Mantener la interfaz actual (solo añadir controles mínimos: eco, prueba en solitario, indicador de fallo de envío si hace falta).

1. **Arreglar protocolo y máquina de estados de llamada:**
   - Garantizar envío de `R1`/`B1` (flush/espera breve antes de cerrar conexión) y añadir mensaje explícito de despedida (`BYE` / `Q1`) para distinguir colgar de caída.
   - Arreglar reconexión (`recon` → añadir a `st.pending` y limpiar `recon` al completar `Hello::Join`).
   - Arreglar malla al invitar a un 3.º en mitad de llamada (`Announce` + regla clara de quién marca a quién).
   - Autenticar `NetEvent::Chat` (solo aceptar de participantes activos / permitidos).
   - Corregir `conn_task` para que un stream uni malo no tire la conexión entera.
   - Evitar que `voice_thread` retenga `peers.lock()` durante `send_datagram`.
   - Negociación explícita de versión (`V1` o mensaje claro en error de ALPN) `[MEJORA]`.
   - Alinear `DIAL_TIMEOUT` y `RING_TIMEOUT`.
2. **Opus 48 kHz mono (tramas de 10 ms) + cabecera con flags `[MEJORA]`:**
   - En la mayoría de PCs (48 kHz) **desaparece el remuestreo entero** (adiós aliasing, menos CPU y latencia).
   - **Librerías candidatas (investigación open-source):** probar primero Opus en **Rust puro** (`rusty-opus` / `opus-pure` / `opus-rs`: 0 CMake, 0 toolchain C en Windows, compilación trivial) frente a `audiopus` estático (`libopus`, requiere CMake). Elegir el que dé mejor calidad, menor CPU y soporte de FEC/PLC en 10 ms.
   - Empezar en **10 ms** (~48 kbps, objetivo baja latencia); **medir** frente a 20 ms en pérdida simulada antes de fijarlo.
   - **FEC adaptativo** (activarlo cuando hay pérdida > 1-2 %, no siempre) y DTX / flag `fin de frase` `[MEJORA]`.
   - PLC nativo de Opus cuando falta un paquete (sustituye los ceros con clic).
   - Subir ALPN y asegurar aviso claro si el otro usa versión antigua.
3. **Cancelación de eco (AEC3) en Alfa (decisión cerrada):**
   - Interruptor claro ("Uso altavoces" / activar AEC) **apagado por defecto** para que quien usa auriculares pague 0 CPU y 0 ms `[MEJORA]`.
   - Referencia = mezcla real de salida sincronizada en **48 kHz** con medición/estimación de retardo entre salida y entrada.
   - **Cambio clave (investigación open-source):** usar **[`sonora-aec3`](https://github.com/dignifiedquire/sonora)** (o `sonora`, **BSD-3-Clause, Rust puro** — port de WebRTC AEC3 ya usado por `iroh-live`) en lugar de `webrtc-audio-processing` (C++, problemático en Windows). Benchmarks oficiales en 48 kHz mono 10 ms: ~13 µs (1,24× el C++ oficial). Además incluye NS + AGC2 + high-pass filter si en Beta compensa unificarlos frente a `nnnoiseless`.
   - Comprobar en Windows cuánto suma al tamaño del `.exe` y RAM (manteniendo la prioridad de RAM ridícula). Plan B ligero si infla demasiado: `fdaf-aec` (Rust puro).
4. **Miniperfil local (tu nombre visible) `[NUEVO]`:** poder elegir tu propio nombre (sin servidor ni cuentas), que se envía en el saludo/anuncio para que al llamar o unirte a una sala vean tu nombre real en vez de 8 letras del código (si el otro no te tiene guardado o te añade por primera vez).
5. **Indicador "te reciben" sin paquetes extra `[MEJORA]`:**
   - Añadir contador de tramas recibidas en el `PONG` que ya viaja cada 2 s (0 paquetes extra).
   - Mostrar aviso **solo** si tú estás hablando (no silenciado) y llevas > 2-3 s sin que el otro reciba voz tuya.
5. **Seguir el cambio de dispositivo predeterminado de Windows en llamada** + corregir `ui.rs` para elegir dispositivos por nombre (no índice) y no reconstruir el `ModelRc` si la lista no cambió `[NUEVO]`.
6. **Atajos en Windows que NO roben la tecla + botones laterales de ratón `[MEJORA + MOVIDO]`:**
   - Sustituir `global-hotkey` (`RegisterHotKey`) por mecanismo pasivo en Windows (hook `WH_KEYBOARD_LL` / `WH_MOUSE_LL` o `GetAsyncKeyState` de solo lectura) que **no consuma la tecla** (el juego y el chat la siguen recibiendo).
   - Soportar desde ya modificadores, `F13-F24` `[NUEVO]` y botones laterales de ratón (`Mouse4`/`Mouse5`) — es el mismo código en Windows, así no se rehace en Beta.
   - Captura de teclas segura (solo con foco en Ajustes y cancelable con `Esc`; nunca bloquear todas las teclas globalmente).
   - Documentar riesgo/compatibilidad con antitrampas (solo lectura pasiva, estilo Discord/Mumble/TeamSpeak; nunca inyección).
7. **Sonidos y ergonomía de voz:**
   - Sonido propio discreto al silenciar/ensordecer/activar.
   - Cola ajustable al soltar pulsar para hablar (ej. 0–400 ms) para no cortar la última palabra.
   - Aviso discreto opcional si hablas > 2 s estando silenciado, y aviso en prueba de micro si el pico es casi 0 o satura `[NUEVO]`.
8. **Prueba en solitario con simulación de mala red `[MEJORA]`:**
   - Loopback que pasa tu voz por toda la cadena real (Opus, jitter, AEC si está activo) con presets simulados: *Limpio*, *Wifi regular (5 % pérdida + jitter)*, *Mala red (15 % pérdida)*.
9. **Prueba de grupo de 3-4 personas:** llamada, invitar en mitad de llamada, chat, reconexión y altavoces.
10. **Mediciones reales y diagnóstico `[MEJORA]`:** medir latencia boca a oído, CPU y RAM (en llamada y en reposo); incluirlos en el informe `.txt` y añadir un pequeño botón "Diagnóstico rápido" (red/directo/repetidor, micro vivo, salida, Hz) `[NUEVO]`.

**Cierre de Alfa:** una partida entera con 3 personas, una con altavoces, sin reiniciar, con atajos funcionando dentro del juego y sin eco molesto.

## Beta (0.7–0.9): dividida en 5 fases
> Decisión de Alejandro: dividir Beta en fases pequeñas para mantener calidad, RAM ridícula y latencia mínima.

### Beta 1 — Estabilidad, semáforo de calidad, chat pulido y copias de seguridad *(EN CURSO)*
- Logger temporal `diag.rs` desactivado por defecto (solo con `WALKIERUST_DEBUG=1` → 0 disco/hilo/RAM).
- **Supresión de ruido (`sonora` WebRTC NS + filtro paso alto)** con intensidad `OFF`/`SUAVE`/`MEDIA`/`ALTA` + mezcla `0–100 %` (0 RAM/CPU apagado).
- **Ganancia de micro (`0–200 %`)**, **volumen maestro (`0–200 %`)** y **No molestar (`DND`)**.
- **Semáforo de calidad por persona** (verde/amarillo/rojo) con ruta (`directo`/`repetidor`), ping, búfer, cortes, PLC y FEC.
- **Chat pulido:** hora discreta en cada mensaje y contador de mensajes sin leer fuera de la pestaña de llamada.
- **Exportar e importar identidad y amigos** en Descargas (con respaldo `.bak`, escritura atómica y aviso de que es secreto).
- **Aviso nativo ligero al recibir llamada minimizado** (`FlashWindowEx` en barra de tareas de Windows).

### Beta 2 — Salas con código y añadir amigo desde llamada
- Ticket compacto `walkie://...` (base58/base32 sin caracteres ambiguos) con `EndpointId` del anfitrión + secreto aleatorio.
- **Flujo rápido (filtrado ChatGPT):** botón *copiar invitación/código en 1 clic*, campo *Quick Join* desde cualquier pantalla, detección opcional de ticket en portapapeles (solo al enfocar la ventana, 0 polling), **panel de info de sala** (participantes, código, ruta, cifrado), **bloquear sala** y **transferir anfitrión**.
- Anfitrión: aprueba/rechaza, expulsa, cierra sala, **regenera código** sin colgar y límite anti-spam de solicitudes pendientes. Gracia de 30 s si cae el anfitrión.
- Añadir como amigo desde la llamada (con aceptación mutua).

### Beta 3 — Ultra-baja latencia (`IAudioClient3`) y seguridad reforzada
- `IAudioClient3` (modo compartido mínimo en Windows vía `wasapi-rs`) con fallback seguro a `cpal`.
- Alineado de caché en `spsc.rs` y ajuste fino de deriva / evaluar `neteq` frente al `Jitter` propio.
- **Audio/ergonomía (filtrado ChatGPT):** **Prevent Sleep** (`SetThreadExecutionState` solo en llamada, opcional), **ajustes por dispositivo** (recordar ganancia/umbral/eco por micro), **tono de prueba de salida** (reutiliza `sounds.rs`, 0 deps) y **recordar si entras silenciado**.
- Auditoría E2E (`iroh` QUIC/TLS 1.3), protección reforzada de `identidad.key` (permisos / opción DPAPI) y **huella visual de amigo** (anti-MITM).

### Beta 4 — Interfaz nueva definitiva desde cero + Bandeja + Overlay
- **Primero:** presentar 2–3 propuestas visuales completamente distintas para que Alejandro elija.
- Rehacer toda la UI en Slint (con salas, semáforo, DND, vol. maestro, estado E2E, `Por Dragon56YT`, 0 animaciones oculta).
- **UI/QoL (filtrado ChatGPT):** divisoria **ajustable** llamada/chat, **chat colapsable**, recordar **tamaño/posición/monitor**, **modo compacto/foco**, **silenciar a todos** en 1 clic, **activar/desactivar sonidos de entrar/salir y avisos en llamada**, **confirmación opcional al colgar**, **elegir minimizar a bandeja vs salir (`Q1`)**, **restablecer categoría de ajustes**, **enlaces `https://` clicables** (abre navegador, sin webview), **tooltips opcionales** y errores con solución clara.
- **Bandeja del sistema** (ocultarse junto al reloj de Windows con consumo ~0).
- **Overlay sobre el juego** (ventana aparte click-through, solo quién habla y silenciado, auto-ocultable, atajo rápido, 0 inyección).
- **Icono definitivo** (26/12): `assets/icon.ico` multicapa incrustado en el `.exe` con `winresource` (solo build, 0 RAM/CPU de ejecución; en Linux no-op). winit, la bandeja y el explorador usan el recurso ID 1. Logo también en `README.md`. NOTA: añade una dependencia de BUILD (`winresource`, ya en `Cargo.lock` para CI con `--locked`).
- **Lecciones Slint grabadas a fuego para futuras IAs (bugs reales de la 4.2, arreglados en 4.3):**
  1. Un hijo suelto dentro de un `Rectangle` (fuera de layout) **sin `x:`/`y:` explícitos queda CENTRADO**, no en (0,0). El relleno de los sliders debe llevar `x: 0px` y el carril `x: 0px; width: 100%`, o la gorra y el relleno se desincronizan (fue el bug «las barras no se mueven acorde al selector»).
  2. Un `Rectangle` con `width:` en un `HorizontalLayout` puede recibir MÁS ancho si su contenido interior eleva el mínimo (las burbujas del chat sin wrap). Fijar con `min-width` + `max-width` iguales al ancho deseado (Slint no permite `width` junto a `min/max`).
  3. Los `Text` de anchura variable llevan SIEMPRE `overflow: TextOverflow.elide` si comparten fila con controles, o el layout los desborda («textos fuera de cajas»).
  4. La mesa de mezclas vertical (tiras de ancho fijo por participante) **desborda** con 5+ personas y chat abierto: la pantalla de llamada es ahora un **rack de filas horizontales** (una por persona, ancho adaptativo, scroll vertical si hiciera falta).

### Beta 5 — QoL 1: últimas llamadas, igualar volúmenes, walkie:// y presencia local *(v0.9.0-beta5, COMPILADA)*
- **Volver a la última llamada con un clic:** al colgar se apunta a quién se llamó (`Store.recent`, máx. 6, deduplicado por conjunto, sin guardar contenido de chat). En Amigos salen chips «↻ gente · hace X»: clic = rellamar a esa gente (grupo o persona). `RecentCall` en `friends.rs` + `Action::Redial(i)`.
- **Igualar volúmenes entre personas (suave, opcional):** `Leveler` por participante en `state.rs` — EMA del RMS **solo de tramas con voz** (puerta 0.012), rampa máx. 20 %/s hacia un objetivo común, corrección 0.5–2× que **solo se aplica durante voz** (rodilla suave: el ruido de fondo NUNCA se amplifica). Corre dentro del bucle de mezcla: 0 hilos, 0 paquetes, 0 memoria extra. Ajuste «Igualar volúmenes (suave)» en Ajustes (por defecto ON).
- **Enlace rápido `walkie://`:** `src/deeplink.rs` — argumento `walkie://…` al arrancar entra directo a la sala; registro idempotente del protocolo en `HKCU\Software\Classes\walkie` (FFI Reg*, sin deps nuevas, fallo silencioso) para que un clic en el enlace abra la app; **instancia única** con mutex con nombre (trae al frente la ventana viva si ya estaba abierta; con enlace SÍ se permite 2.ª para entrar a la sala).
- **Ver quién está conectado / en llamada / no molestar (presencia local, 0 sondeo de red):** `Friend.last_seen` se toca cuando un amigo nos llama / entra / chatea; chips «EN LLAMADA» para quien está en tu llamada; «hace X min» bajo el código; DND propio visible en el dock. **Favoritos** (★ por amigo) + **ordenación inteligente**: favoritos → más recientes → alfabético (la selección viaja con el amigo, el índice de fila sigue válido). Sin polling: refresco de «hace X» cada ~36 s solo con datos ya en memoria.
- **PTT:** modo **por pulsación** (una abre, otra cierra; ajuste nuevo) + **Safety Release** (si el micro quedó abierto por el atajo físico y la tecla ya no está pulsada >600 ms, se libera solo con aviso) — cubre el caso «el juego se comió el keyup».
- **Recordar ventana:** tamaño y posición se guardan al cerrar/salir y se restauran al arrancar (con comprobación de que la posición sigue en pantalla, `GetSystemMetrics`), tamaño mínimo respetado según DPI.
- **Icono del logo en la cabecera** junto a «WALKIERUST» (Image embebida, 22 px, discreto) + avisos de quien entra con su nombre («Rubén está en la llamada.»).
- **CI/CD (desde beta7):** dos flujos separados. `.github/workflows/ci.yml` — en cada push/PR: `fmt --check` estricto, clippy informativo, **tests E2E con `--test-threads=2` que SÍ bloquean** y artefacto del `.exe`; nunca publica (permisos de solo lectura). `.github/workflows/release.yml` — **publicación MANUAL** (Actions → Run workflow): lee la versión de `Cargo.toml`, comprueba que la etiqueta `v*` no exista (nunca sobrescribe), pasa los tests, compila Release, crea la etiqueta y la GitHub Release (estable o pre-release, notas manuales) con el `.exe` versionado adjunto. La versión vive SOLO en `Cargo.toml`.

### Beta 6 — QoL 2 *(v0.10.0-beta6, COMPILADA; pantalla/vídeo pasó a Beta 0.11 del roadmap nuevo)*
- **QoL 2 (filtrado ChatGPT) — TODO metido a petición de Alejandro:** **conmutación rápida de micro/auriculares desde la llamada** (botón AUDIO, 4), **llamada en espera** (‖ Espera/SEGUIR + aviso de 2ª llamada con «Colgar y contestar», 8), **reconexión rápida** (ventana de 30 s automática + chips ↻ de últimas llamadas, 9), **volumen temporal** (SOLO por persona al 15 % el resto + rueda del ratón sobre la fila, 13), **editar grupos guardados** (modal con miembros, 24), **menú contextual de contacto** (clic derecho en amigo: llamar/copiar/renombrar/favorito/eliminar, 26), **siempre encima** (nativo winit + espejo, 5), **modo gaming** (combo encima+overlay+compacto+avisos fuera con restauración, 7), **sonda «¿quién está?»** (P1/P2 manual con rtt, 0 polling), **avisos de dispositivo desaparecido** (53/54, ya estaba y se verifica), **buscador de ajustes** por palabras clave (38), **presets** Juego/Charla/Noche + propios guardados (44).
- **Adelantado desde la 1.0 a petición de Alejandro (26/12/2026):** **guía de primera vez** (nombre → micro+prueba → código, repetible desde Ajustes), **bandeja completa** (icono dinámico 1/2/3 según estado, menú con silenciar/ensordecer/siempre encima/overlay/colgar y **contestar/rechazar desde la notificación** con globo de Windows al llamar minimizado), **overlay configurable** (esquina ↖↗↙↘, opacidad, S/M/L, monitor, mostrar ping/nombres, auto-ocultar tras 10 s de silencio), **ajustes inteligentes** (Básico/Avanzado, explicaciones, restablecer por categoría ↺, subexplicaciones).
- **Pulido de interfaz 3ª ronda:** deck de transporte a TODO el ancho (cabe siempre con chat y ventana mínima), fila propia alineada arriba en el acordeón, medidor/lámpara coherentes con EN ESPERA, PTT muestra su tecla (PTT · Ratón4), título de ventana «— EN LLAMADA», filas reconectando deshabilitadas.
- **Pantalla/vídeo** queda APLAZADO — ahora es **Beta 0.11 (SIGUIENTE)** del roadmap nuevo (evaluar `iroh-live` MoQ y `windows-capture`): Alejandro pidió primero todo el QoL.

**Cierre de Beta:** dos semanas de uso real sin fallos graves; latencia < 40 ms añadidos; CPU < 2 % en llamada de 4 (~0 % en reposo); RAM < 80 MB.

## 1.0: completa y pulida *(llega tras Beta 0.14.x del roadmap nuevo; su contenido se reparte entre las fases nuevas)*
1. **Aviso de versión nueva `[MEJORA]` → pasa a Beta 0.14 (comprobación de versiones + descarga):** consulta ligera a GitHub Releases una vez al arrancar (timeout corto, sin molestar sin internet) o botón manual; botón abre la descarga.
2. **Acabado y accesibilidad (filtrado ChatGPT) → se reparte:** idioma (ES/EN) → **Beta 0.13**; color de acento, escala de UI / tamaño de fuente, alto contraste, deshacer borrado de amigo/grupo (toast 5 s), Markdown básico (`*`, `_`, `` ` ``), responder/borrar mensaje propio y buscar en el chat de la sesión → **Beta 0.14.x (ajustes y pulido)**.
3. **Auditoría DPI (47/64) — 100/125/150/200 % — y checklist formal de las garantías de UI (63: sin desbordes, 62: auto-layout de participantes, 66–75: coherencia de controles/focus/hover/disabled/espaciado/sin saltos) → Beta 0.14.x.**
4. **Pulido final:** README claro y revisión de licencia de Slint → **Beta 0.13 (Open Source & Localization)**; checklist de pruebas en Windows limpio → **Beta 0.14.x**.

> Nota: «Volver a la última llamada», «igualar volúmenes» y el enlace `walkie://` estaban en 1.0 y se adelantaron a Beta 5; la **guía de primera vez, la bandeja completa, el overlay configurable y los ajustes inteligentes** estaban en 1.0 y se adelantaron a **Beta 6** (26/12/2026, Alejandro: «seguimos en beta»).

## Posteriores (después de la 1.0 — «POST 1.0» del roadmap nuevo)
1. **Auto Gaming Mode configurable por juego** `[NUEVO 26/12/2026]` (el «modo gaming» actual es manual; aquí se automatiza por juego).
2. **DND Exceptions** `[NUEVO 26/12/2026]` (excepciones al No molestar: quién o qué sala sí te avisa).
3. **Temas claros/personalizados y transparencia de ventana principal.**
4. **Audio ducking en Windows** (bajar otras apps al hablar alguien vía sesiones WASAPI) y **AGC2 muy suave opcional** (`sonora`).
5. **Bloques de código, editar/fijar mensaje temporal y QR de sala (si se porta a móvil).**
6. **Ocultar IP usando solo repetidor** (opcional; avisar de peor latencia y límites de repetidores públicos de `iroh`).
7. **Privacidad y seguridad reforzadas** (línea del roadmap POST 1.0).
8. **2.0 (dividido para no bloquearse) `[MEJORA]` — «Evolución hacia WalkieRust 2.0»:**
   - **2.0a:** caja de efectos cortos/sonidos dentro del mezclador.
   - **2.0b:** compartir música del sistema con atenuación (ducking) al hablar (evaluar WASAPI loopback, estéreo, bitrate y respeto a condiciones de la fuente).
   - **2.0c:** moduladores de voz (último por riesgo de latencia y calidad).
- **Movidos a fases previas por el roadmap nuevo (26/12/2026):** compartir pantalla/vídeo y audio del escritorio → **Beta 0.11**; actualización automática segura → **Beta 0.14**.

## HOJA DE RUTA QoL — filtrado de las 75 ideas de ChatGPT (26/12/2026, Alejandro pidió repartirlas)
> Números = lista de Alejandro. Reglas de corte: nada que añada polling continuo, RAM, hilos ni paquetes; todo apagado = 0 coste.

**✔ Ya estaba hecho (no se rehace):** 2 mute local por persona · 3 volumen por amigo recordado · 12 feedback visual de PTT (lámpara EN AIRE + overlay) · 19 nombres locales (renombrar) · 20 última interacción (Beta 5) · 21 últimas llamadas (Beta 5) · 22 llamar desde la ficha · 23 llamada de grupo en 1 clic · 50 confirmación de copia (toasts) · 55 detección de invitación (PEGAR Y ENTRAR, por diseño sin olfatear el portapapeles) · 59 avisos no bloqueantes (raíl, caducan solos) · 61 responsive (auditoría 4.3) · 65 tamaño mínimo de ventana (860×560) · 67 sliders coherentes (arreglado 4.3) · 69/70/72/73 estados hover/vacío/espaciado auditados · 6 modo compacto (foco básico).

**Ahora en Beta 5 (v0.9.0-beta5, hecho):** volver a la última llamada con un clic (redial) · igualar volúmenes suave sin subir ruido · walkie:// con 1 clic + instancia única (56) · ver quién está conectado/en llamada local (chips + «hace X») · 17 favoritos · 18 fijados (favoritos arriba) · 25 ordenación inteligente · 10 PTT safety release · 11 PTT toggle · 15 feed de eventos (avisos al entrar/salir con nombre) · 45 recordar ventana · icono del logo en la cabecera.

**Beta 6 (v0.10.0-beta6, HECHO):** 4 conmutación rápida de micro/auriculares en llamada · 5 siempre encima · 7 modo gaming · 8 llamada en espera (hold + aviso de 2ª) · 9 reconexión rápida · 13 volumen temporal (SOLO + rueda) · 24 editar grupos · 26 menú contextual · 38 buscador de ajustes · 44 presets · 46 posición en pantalla verificada · 53/54 avisos de dispositivo desaparecido · presencia remota «¿quién está?» bajo demanda · 58/60 estados rematados. **Adelantados de la 1.0:** guía de primera vez · 27 icono de bandeja dinámico · 28 controles rápidos de bandeja · 29 aceptar/rechazar desde el aviso de Windows · 30–33 esquina/opacidad/tamaño/monitor del overlay · 34 qué muestra · 35 auto-ocultar · 40 ajustes avanzados · 41 explicaciones · 42 restablecer por categoría · 43 guía/consejos de primera vez. No entró: 39 panel rápido aparte (lo cubren presets + buscador).

**Antigua 1.0, repartida por el roadmap nuevo (26/12/2026):** aviso de versión nueva → Beta 0.14 · idioma ES/EN → Beta 0.13 · 47/64 auditoría DPI 100–200 % · 48 sin animaciones (opción) · 49 interfaz contextual · 14 diagnóstico de micrófono por persona · 16 acciones rápidas al pulsar participante · 51 deshacer · 52 recuperación de errores con botón de solución · 62 auto-layout de participantes · 63 garantía sin desbordes · 66/68/74/75 coherencia de tamaños/foco/sin saltos/estabilidad de resize · 71 transiciones ligeras · 36 indicador PTT del overlay (mejorar) · 37 tooltip de estado en bandeja → **Beta 0.14.x (ajustes y pulido)**, salvo el 14 (diagnóstico por persona), que encaja en **Beta 0.11 (Diagnostics)**.

**POST 1.0 (roadmap nuevo):** Auto Gaming Mode configurable por juego · DND Exceptions · temas · ocultar IP (solo repetidor) · privacidad y seguridad reforzadas · 2.0 por partes (efectos, música con ducking, voces). *(Pantalla/vídeo pasó a Beta 0.11 y la auto-actualización a Beta 0.14. El susurro a una persona se retiró: Alejandro, 26/12/2026: «no se va a meter al final».)*

**Descartadas (contrarias a los átomos o ya cubiertas):** presencia continua con sondeo periódico (viola 0 polling → sustituida por sonda manual) · subida agresiva automática de volumen (ya la cubre el igualador con puerta de voz) · puerta de ruido aparte (modo «por voz») · contraseña de sala (secreto + aprobación) · perfiles de audio complejos · monitor de recursos en pantalla.

## Descartado (no implementar sin que Alejandro lo pida)
- **ChatGPT #118–#123 (herramientas de desarrollo):** generador QR genérico, selector de color, JSON formatter, text diff, timestamp converter, analizador de texto. *Fuera de tema en una app de voz para jugar.*
- **ChatGPT #83–#102 (transferencia completa de archivos):** colas subida/bajada, reanudar, preview PDF, arrastrar al escritorio, álbumes, duplicados. *Convierte WalkieRust en un cliente pesado.*
- **ChatGPT #115 (Link Previews):** peticiones HTTP externas → fuga de IP, más RAM y riesgo de seguridad.
- **ChatGPT #79 (editor de dibujo sobre imágenes), #5 (drag-and-drop total de widgets), #35/#69 (perfiles de audio/ajustes complejos), #56/#57 (inicio con Windows / iniciar minimizado), #109–#111/#116 (multiselección/menús contextuales pesados).**
- Compartir archivos, reacciones, orador prioritario, puerta de ruido aparte (ya la cubre el modo "por voz"), contraseña de sala (basta secreto + aprobación), monitor de recursos en pantalla, FEC obligatorio fijo, AGC agresivo.

## Referencias open-source evaluadas (25/12/2026)
- **Usar / evaluar directamente (licencias permisivas MIT / Apache-2.0 / BSD-3-Clause):**
  - `dignifiedquire/sonora` (`sonora-aec3`, BSD-3-Clause): WebRTC AEC3 (+ NS + AGC2) en **Rust puro** — resuelve el eco en Windows sin C++.
  - `HEnquist/wasapi-rs`: wrappers seguros de `IAudioClient3` modo compartido baja latencia en Windows.
  - `n0-computer/iroh-live` (MIT/Apache-2.0): audio/vídeo en tiempo real sobre `iroh` + Media over QUIC (referencia directa para compartir pantalla/vídeo en Beta).
  - `NiiightmareXD/windows-capture`: Windows Graphics Capture / DXGI de bajo CPU (solo Windows). `CapSoftware/scap` si algún día se porta a macOS/Linux.
  - `rusty-opus` / `opus-pure` / `opus-rs` vs `audiopus`: comparar Opus en Rust puro frente a `libopus` estático al iniciar Alfa.
  - `neteq` (port Rust puro de WebRTC NetEq): estudiar/comparar con nuestro `Jitter` ligero (solo adoptar si mejora cortes/latencia sin disparar RAM ni CPU).
  - `rustp2p/rustp2p`: referencia de enrutamiento P2P con datagramas QUIC.
- **Solo estudiar algoritmos (NO copiar código sin revisar licencia):**
  - **SonoBus**, **JackTrip** (auto queue length / buffer adaptativo por par), **Mumble** (GPLv3 — ojo si WalkieRust elige licencia distinta al abrir el código).

## Quién hace qué (orientación)
- Modelos más capaces: motor de audio (`audio.rs`, `jitter.rs`, Opus/AEC3), máquina de estados/protocolo (`call.rs`, `net.rs`, `protocol.rs`), diseño de la nueva UI y revisión de cierre de cada etapa.
- Tareas pequeñas y aisladas (tests unitarios, correcciones puntuales, fallos de compilación con log completo): cualquier modelo.
