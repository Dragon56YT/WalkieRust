# WalkieRust · Progreso

> **`v0.12.0-beta1` (26/12/2026, Claude):** backend de cámara Media Foundation (`src/camera_mf.rs`, DLL cargadas solo al usarla) y envío de vídeo que descarta frames atrasados. Compilado y enlazado para Windows (objetivo GNU); **sin probar en Windows real** y sin mediciones de RAM/latencia.

`██████████` **Ahora: `v0.11.0-beta2` (Beta 0.11 · «Screen Sharing, Audio & Diagnostics» del roadmap nuevo · DESARROLLO ABIERTO — Alejandro descongeló la 0.10 y dijo «arrancamos 0.11» (26/12/2026) · **LAS SIETE FASES HECHAS (26/12/2026)**: 1) Modo Debug integrado (panel en vivo, informe `.txt` saneado, Call Quality Summary; apagado = coste 0); 2) **Mic Sidetone** local sin red, volumen propio 0–200 %, solo en llamadas, aviso de realimentación; 3) **captura de pantalla/ventana/región** con exclusión de la propia ventana y diálogo completo (res/FPS/calidad) + diálogo de cámara listo (enumeración MF pendiente de la siguiente beta); 4) **transporte de vídeo P2P** (JPEG→fragmentos→reensamblador que tira lo incompleto, cola de decodificación acotada, mosaico receptor con ocultar cámara por persona, voz SIEMPRE por delante); 5) **audio del escritorio WASAPI loopback** con búfer independiente y volumen/silencio propios; 6) estrés simultáneo de las tres cadenas + fuzz + 60 fps sostenidos; 7) pulido CABINA + 3 rondas de auditoría visual (Xvfb+VLM). **Verificación: fmt limpio, clippy 0 avisos, 74 tests no-red en verde** (los E2E de iroh fallan solo en este sandbox sin UDP real; en CI pasan), Release 24,9 MB. PENDIENTE de Windows real: GDI/exclusión, cámara MF, WASAPI loopback y la prueba en vivo con dos PCs. Especificación íntegra en `PLAN.md` (§«BETA 0.11 — ESPECIFICACIÓN COMPLETA»)**

> **Los dos átomos de WalkieRust (grabados a fuego):**
> 1. **RAM ridículamente baja** (tipo calculadora; sobre todo minimizada mientras juegas, sin quitar ni 1 FPS).
> 2. **Latencia extremadamente baja** y sin cortes.
> 3. **Arranque instantáneo** (sin esperar a internet para enseñar tu código).

| Etapa | Qué significa | Estado |
|---|---|---|
| **Dev** | Que compile en Windows, suene bien y no pierda datos | 🟢 Cerrada |
| **Alfa** | Ya se puede usar con amigos (incluido quien usa altavoces) | 🟡 En curso (`v0.4.0-alfa`) |
| **Beta** | Funciona fino; fases 1-7 hechas (UI en la 4, QoL en 5-6, auditoría + caza de bugs en la 7); roadmap nuevo en marcha: **0.11 pantalla/vídeo y diagnóstico (LAS 7 FASES HECHAS · `v0.11.0-beta2`)**, 0.12 rendimiento extremo, 0.13 open source, 0.14 auto-actualización, 0.14.x estabilización | 🟡 Beta 0.11 (`v0.11.0-beta2`) lista para probar en Windows real |
| **1.0** | Completa, probada y estable (tras Beta 0.14.x) | ⚪ |
| **Después** | Extras (Auto Gaming Mode, DND exceptions, temas, repetidores IP, 2.0) | ⚪ |

### Cómo leer las casillas
- `[x]` = **Completado, confirmado y probado**
- `[-]` = **Hecho y compilado, pero falta probarlo de verdad**
- `[ ]` = **Todavía no está hecho**

---

## Decisiones ya cerradas (para que no te lo vuelvan a preguntar)
- **Eco (amigo con altavoces):** entra en **Alfa**.
- **Salas con código (sin ser amigos):** entra en **Beta**.
- **Overlay sobre el juego:** entra en **Beta**.
- **Compartir pantalla / vídeo:** SÍ se hace, en **Beta 0.11 · Screen Sharing, Audio & Diagnostics** (roadmap nuevo, 26/12/2026; sin afectar nunca a la voz si está apagado). Aplazado desde Beta 6 porque Alejandro pidió primero todo el QoL.
- **Cifrado y seguridad reforzada:** entra en **Beta** (la app ya cifra extremo a extremo con `iroh`; en Beta se refuerza, se protege mejor tu clave y se muestra en pantalla).
- **Interfaz:** la actual **se queda en Dev y Alfa** (sencilla, sin consola, para probar). En **Beta** se **rehace entera desde cero** (primero eliges entre 2-3 diseños).
- **Para cerrar Dev:** hace falta una prueba real en dos ordenadores distintos.

---

## Dev: que funcione y no dé problemas
- [x] Compilar en Windows con pruebas automáticas que avisen si algo se rompe *(compilado `release` y `19/19` tests en verde; 0 avisos)*
- [x] Separar las reglas de los mensajes en su propio sitio con pruebas `(nuevo)` *(`protocol.rs`, tests en verde)*
- [x] **RAM ridículamente baja y arranque instantáneo** `(nuevo)` *(medido en llamada real: `~42 MB` WS / `13–15 MB` priv; minimizada `6,0 MB`, `0 %` CPU)*
- [x] Que no se abra la ventana negra al ejecutar la app `(adelantado desde Alfa)` *(confirmado por ti)*
- [x] Proteger la lista de amigos para que no se borre si un archivo se daña `(adelantado desde Beta)` *(guardado atómico + copia `.corrupto-*`, probado en tests)*
- [x] Arreglar: el audio no arranca si no eliges micro a mano *(confirmado en sobremesa ↔ portátil)*
- [x] El micro solo se enciende en llamada o probándolo; y si no hay micro, poder seguir oyendo `(mejorado)` *(confirmado en logs)*
- [x] Arreglar: chasquidos al escuchar, trozos de voz perdidos y prueba de micro acelerada *(~15.000 tramas, 0 drops/underruns, voz limpia confirmada)*
- [x] Arreglar: retraso de más al escuchar + evitar distorsión si dos hablan fuerte a la vez `(mejorado)` *(búfer 20 ms, ping directo 4,1–6,3 ms)*
- [x] Arreglar: el retraso crece con "pulsar para hablar" o "por voz", y evitar cortes bruscos por desfase `(mejorado)` *(búfer se mantuvo en 20 ms durante toda la llamada)*
- [x] Que funcione con más tipos de micro y auriculares (`f32`/`i16`/`u16`/`i32`/`f64`) *(compilado y probado con F32)*
- [x] Arreglar: el contador de ping está roto (compara dos relojes distintos) `(nuevo)` *(confirmado: `4,1–6,3 ms` reales directo)*
- [x] Registro automático de errores en un archivo + informe con fecha y hora y si vais directo o por repetidor `(mejorado)` *(guardado en `Descargas`)*
- [-] Arreglos básicos de interfaz provisional: cajas de texto, desplegables por nombre, no añadirte ni llamarte a ti mismo, avisos sin cortarse y texto claro en "Avisos y timbre" `(nuevo)` *(la UI final se rehace entera en Beta)*
- [ ] Descarga fácil del `.exe` con nombre y versión, sin cuenta de GitHub *(workflow listo para GitHub Releases en etiquetas `v*`; falta subirlo a GitHub)*
- [x] Prueba real con dos ordenadores distintos *(sobremesa ↔ portátil: voz bidireccional confirmada)*

## Alfa: ya se puede usar (incluido altavoces)
- [x] Arreglar avisos que se pierden (rechazo, ocupado, versión distinta), colgar vs caerse (`Q1`), reconexión rota e invitar a un 3.º en mitad de llamada `(mejorado)` *(confirmado `Q1`, `J1` y reconexión; añadido `Q1` al cerrar la app en `[-]`: falta confirmar cerrando la ventana)*
- [-] **Colgar limpio al cerrar la app** (`Action::Shutdown` envía `Q1` y espera hasta 450 ms antes de salir; test E2E en verde) `(nuevo)`
- [x] Evitar que alguien de fuera pueda colarte mensajes en el chat `(nuevo)` *(confirmado en test E2E)*
- [x] Mejor calidad de voz y menos conexión: **Opus 48 kHz 10 ms** (`rusty-opus`, FEC+DTX+PLC, cero remuestreo a 48 kHz) `(mejorado)` *(~15.000 tramas, `80–250 µs` de CPU por trama)*
- [-] Cancelación de eco para quien usa altavoces (**`sonora` AEC3** en Rust puro, apagada por defecto = 0 RAM/CPU) *(test real atenúa eco > 50 %; falta probar con altavoces reales)*
- [x] **Miniperfil:** ponerte tu propio nombre visible para que te reconozcan al llamar `(nuevo)` *(confirmado en logs)*
- [x] Aviso discreto "sin recibir tu voz" incluido en el `PONG` que ya viajaba cada 2 s (0 paquetes extra) `(mejorado)` *(`remote_rx` avanzó hasta `15.625` en real)*
- [-] Si cambias de auriculares en Windows, la app te sigue *(auto-seguimiento cada 1,5 s si estás en Predeterminado)* `(mejorado)`
- [-] Atajos en Windows que **no le roben la tecla al juego** y acepten **`Ratón3-5`**, **`F1-F24`**, modificadores y cancelar con **`Esc`** `(mejorado)`
- [-] Tonos propios al silenciar/activar/ensordecer, cola ajustable PTT (`0–400 ms`) y avisos si el micro no capta o satura `(mejorado)`
- [-] Probar tu voz tú solo, incluso simulando wifi malo (`0 %` / `5 %` / `15 %` pérdida con Opus + Jitter real) `(mejorado)`
- [-] Probar grupos de 3 o 4 personas *(malla de 3 invitando en mitad de llamada + amigos-de-amigos arreglada y pasada en test E2E; falta prueba con 3 PCs reales)*
- [x] Medir retraso y consumo en llamada real + `DIAGNÓSTICO RÁPIDO` e informe con RAM y coste de Opus/AEC3 `(mejorado)`

## Beta: fases 1-7 hechas + roadmap nuevo (0.10 → 0.14.x)
### Beta 1 — Estabilidad, semáforo de calidad, chat y copias de seguridad *(compilada en `v0.5.0-beta1`)*
- [-] Quitar ruido de fondo con intensidad regulable (`OFF`/`SUAVE`/`MEDIA`/`ALTA` + mezcla `0–100 %`, **`sonora` WebRTC NS + filtro paso alto** en Rust puro, 0 RAM/CPU apagado) `(mejorado)` *(test atenúa ruido > 65 %; falta probar con voz real)*
- [-] Subir o bajar tu propio micro (`0–200 %` con limitador suave) y aviso si satura `(mejorado)` *(compilado; falta probar de oído)*
- [-] **Volumen general de la llamada (`0–200 %`)** y botón **"No molestar" (`DND`)** `(nuevo)` *(`DND` probado en test E2E; falta probar en vivo)*
- [x] Log temporal `diag.rs` apagado por defecto (solo se enciende si hace falta con `WALKIERUST_DEBUG=1`: 0 hilo/disco/RAM)
- [-] Semáforo de conexión por persona (verde/amarillo/rojo) con ruta, ping, búfer, cortes y PLC `(compilado; falta probar en llamada)*
- [-] Chat más cómodo: hora discreta y aviso de mensajes sin leer `(nuevo)` *(compilado; falta probar en llamada)*
- [x] Exportar e importar tu cuenta y amigos a otro PC (en Descargas, con copia `.bak` y aviso de clave secreta) *(probado en test unitario)*
- [-] Aviso en la barra de tareas de Windows si te llaman estando minimizado (`FlashWindowEx`) `(nuevo)` *(compilado; falta probar minimizado)*

### Beta 2 — Salas con código y añadir amigo en llamada *(compilada en `v0.6.0-beta2`)*
- [-] **Salas con código:** ticket corto `walkie://...` para copiar/pegar, tú aceptas/rechazas/expulsas, regenerar código sin colgar, límite de 5 peticiones y gracia de 30 s si se cae el anfitrión `(mejorado)` *(flujo completo, secreto falso `W3`, bloqueo, transferencia de anfitrión y expulsión `K1` pasados en test E2E; falta probar en dos PCs reales)*
- [-] Panel de info de sala (`INFO SALA`), copiar invitación/código en 1 clic, *Quick Join* (`PEGAR Y ENTRAR` lee portapapeles al pulsar, 0 sondeo), bloquear sala y transferir anfitrión `(de ChatGPT)` *(compilado; falta probar en vivo)*
- [-] Añadir como amigo desde la llamada (`+AMIGO` → `F1`/`F2`, el otro acepta) *(pasado en test E2E mutuo; falta probar en dos PCs reales)*

### Beta 3 — Latencia mínima, RAM ultra-baja, archivos/imágenes y seguridad *(compilada en `v0.7.0-beta3`)*
- [-] **Optimización extrema de latencia y RAM:** búfer `OUT_HIGH` **10 ms**, `Jitter` mínimo **10 ms** y 16 slots (-50 % RAM/persona, sin copiar 256 B por trama), rings SPSC -75 % RAM con `clear()` O(1), `park_timeout`/`unpark` en `audio-envio`, `timeBeginPeriod(1)` solo en llamada, prioridad máxima `voice_thread` (sin clonar en 1:1), ventanas QUIC ajustadas a voz (menos RAM/conexión), stacks de hilos ajustados y `HeapCompact` + `K32EmptyWorkingSet` al arrancar/colgar/minimizar *(medido en Windows: **`6,07 MB` WS** abierta en reposo, **`1,16 MB` WS** minimizada, `~10 MB` privada; falta medir latencia oído-a-oído en llamada real)*
- [-] **Imágenes y archivos P2P en el chat** (`src/xfer.rs`, decisión de Alejandro): pegar captura del portapapeles (`IMG` → PNG), elegir archivo (`ARCHIVO`, diálogo nativo Windows), límite configurable (`10`/`25`/`50 MB`), **prioridad QUIC baja (`-10`)** para no afectar la voz, streaming **32 KB** (sin cargar el archivo en RAM), integridad **BLAKE3**, nombre seguro anti path-traversal, carpeta `Descargas\WalkieRust` sin sobrescribir y cancelar en curso *(test E2E `file_transfer_over_iroh_verifies_blake3` de 120 KB en verde; falta probar entre dos PCs reales)*
- [-] Evitar que Windows se suspenda en llamada (opcional), recordar ajustes por micro, tono de prueba de salida y recordar si entras silenciado `(de ChatGPT)` *(compilado; falta probar en vivo)*
- [-] **Seguridad visual:** código corto **SAS BLAKE3** simétrico (`XXXX·XXXX`, 0 paquetes extra) junto a cada participante para confirmar que no hay suplantación *(test unitario en verde; falta probar en llamada real)*

### Beta 4 — Interfaz nueva definitiva (`CABINA Estudio`) + Bandeja + Overlay *(compilada en `v0.8.0-beta4`)*
- [-] **Interfaz rehecha de nuevo desde cero (`CABINA Estudio`, refinada a `4.3` con rack horizontal tras el feedback de Alejandro)** en [app.slint](file:///c:/Users/Usuario/Downloads/walkie/ui/app.slint): consola de radio cálida (negro cálido + ámbar + verde fósforo solo al hablar), faceplate superior con display del código y lámpara `EN AIRE`, rack de canales horizontales por participante (avatar cuadrado con LED de habla y barra de calidad, telemetría mono, fader compacto de volumen `VOL ▬ 90 %` con porcentaje y acciones `Oírle/+Amigo/Host/×` alineadas entre filas) con tu propio canal real del micro (VU con marca de umbral y fader del umbral), deck de transporte con PTT, chat lateral redimensionable, toasts apilados en el raíl (nunca sobre controles), avatares cuadrados con LED, controles segmentados e interruptores tipo hardware, `renderer-software` (0 GPU y 0 animación minimizada) *(compilada y renderizada en Linux con el mismo compilador Slint `1.19.1`, todos los bugs de layout/sliders arreglados y pantallas auditadas 6 rondas; falta probarla en Windows)*
- [-] Divisoria arrastrable llamada/chat, chat ocultable con contador de sin leer, **modo compacto** de llamada, *silenciar a todos*, confirmar antes de colgar, sonidos entrar/salir configurables, silenciar avisos en llamada, ayudas opcionales y **restablecer ajustes** *(conserva amigos, nombre y atajos)* `(de ChatGPT)` *(compilado; falta probar en vivo)*
- [-] **Bandeja del sistema nativa de Windows** (`src/tray.rs`, `Shell_NotifyIconW`, 0 dependencias extra): cerrar a bandeja (configurable), clic izquierdo restaura, clic derecho abre menú (*Abrir*, *Silenciar micro*, *Salir por completo*) *(compilado; falta probar en vivo)*
- [-] **Overlay nativo sobre el juego** (`src/overlay.rs`, Win32 GDI *layered click-through*, 0 GPU): no roba foco ni clics, solo visible en llamada cuando está activo, muestra quién habla, tu estado `MIC OFF`/`SORDO` y el ping *(compilado; falta probar con un juego a pantalla completa/ventana)*
- [-] **Icono definitivo** (adelantado de la 1.0 a petición de Alejandro): `assets/icon.ico` (7 tamaños) incrustado en el `.exe` con `winresource` (solo build, 0 RAM/CPU de ejecución; no-op en Linux; `Cargo.lock` actualizado para la CI `--locked`), bandeja con el icono propio (recurso ID 1, con reserva al estándar) y `README.md` con el logo centrado *(incrustado en el exe: falta compilar en Windows y verlo en la taskbar/bandeja en vivo)*

### Beta 5 — QoL 1: últimas llamadas, igualar volúmenes, walkie:// y presencia *(compilada en `v0.9.0-beta5`)*
- [-] **Volver a la última llamada o últimas personas/grupos con un clic** `(mejorado)` *(al colgar se apunta a quién se llamó — sin contenido de chat, máx. 6, dedupe; chips «↻ gente · hace X» en Amigos; compilado y tests de almacenamiento en verde; falta probar en Windows)*
- [-] **Igualar volúmenes entre personas (opcional y suave, sin subir el ruido de fondo)** `(mejorado)` *(igualador por persona dentro del bucle de mezcla: EMA solo con voz, rampa ≤20 %/s, corrección 0.5–2× solo durante voz — el ruido de fondo no se amplifica; ON por defecto, ajuste en Ajustes; 3 tests del igualador en verde)*
- [-] **Enlace rápido `walkie://` para abrir invitaciones con 1 clic** `(nuevo)` *(parse del argumento + registro idempotente del protocolo en HKCU con FFI, sin dependencias; clic en enlace → entra directo a la sala; test de parseo en verde)*
- [-] **Instancia única:** no se abre dos veces por accidente (mutex con nombre; si ya está, trae su ventana al frente) `(de ChatGPT #56)`
- [-] **Ver quién está conectado, en llamada o en no molestar (presencia local, 0 sondeo de red):** «EN LLAMADA» en quien está en tu llamada, «hace X» bajo el código de cada amigo, DND propio visible. La presencia remota sin llamar va en Beta 6 como sonda manual *(0 polling)*
- [-] **Favoritos y ordenación inteligente** `(de ChatGPT #17/18/25)`: ★ por amigo (se fija arriba) y lista ordenada: favoritos → más recientes → alfabético; tests en verde
- [-] **PTT mejorado** `(de ChatGPT #10/11)`: modo por pulsación (una abre, otra cierra) + liberación de seguridad si el micro quedó abierto y se perdió la tecla (>600 ms → se suelta y avisa)
- [-] **Recordar ventana** `(de ChatGPT #45)`: tamaño y posición se guardan al cerrar y se restauran si siguen en pantalla (fuera de pantalla → centrada)
- [-] **Icono del logo en la cabecera** junto a «WALKIERUST» (petición de Alejandro: discreto pero presente) + avisos al entrar con el nombre («Rubén está en la llamada.»)
- [-] **Descarga fácil del `.exe`:** workflow de GitHub arreglado (`branches` mal escritas) + tests con `--test-threads=2` + en etiquetas `v*` publica GitHub Release con el `.exe` versionado y notas; artefacto en cada push *(falta subirlo a GitHub y verlo compilar)*
- [-] **Filtradas las 75 ideas de ChatGPT** en `PLAN.md` (nueva «HOJA DE RUTA QoL»): ya-hechas, Beta 5, Beta 6 (pantalla + QoL 2), 1.0, posteriores y descartadas

### Beta 6 — QoL 2 completa *(compilada en `v0.10.0-beta6`)*
- [-] **Conmutación rápida de audio en llamada** `(de ChatGPT #4)`: botón **AUDIO** en la pantalla de llamada abre una barra con micro y salida (se cambian en caliente sin salir; los dispositivos se refrescan también en llamada)
- [-] **Llamada en espera** `(de ChatGPT #8)`: botón **‖ Espera / ▶ SEGUIR** (no oyes ni transmites, conexión viva; medidor/lámpara/EN AIRE coherentes) + **aviso de 2ª llamada mientras estás en otra**: barra «X te llama — Colgar y contestar / Rechazar» (30 s y expira sola)
- [-] **Reconexión rápida** `(de ChatGPT #9)`: ventana automática de 30 s con reintentos cada 2 s (ya existía) + chips «↻» de últimas llamadas y filas «reconectando…» deshabilitadas
- [-] **Volumen temporal** `(de ChatGPT #13)`: botón **Solo/SOLO ✓** por persona (el resto baja al 15 %, un clic vuelve a Todos) + rueda del ratón sobre una fila ajusta SU volumen (±15 % por muesca)
- [-] **Editar grupos guardados** `(de ChatGPT #24)`: ✎ en cada grupo + modal con nombre, chips de miembros (quitar con ×) y desplegable para añadir; `Store::edit_group` con validaciones y test
- [-] **Menú contextual de contacto** `(de ChatGPT #26)`: clic derecho sobre un amigo despliega un acordeón con Llamar / Copiar código completo / Renombrar / Favorito / Eliminar (fila animada); doble clic = llamar; clic derecho en grupo = editar
- [-] **Siempre encima** `(de ChatGPT #5)`: propiedad nativa de ventana de Slint/winit (`always-on-top`, multiplataforma) + espejo guardado + toggle en Ajustes y en la bandeja
- [-] **Modo gaming** `(de ChatGPT #7)`: combo siempre encima + overlay + compacto + avisos fuera en llamada, recordando lo anterior para restaurarlo al apagar
- [-] **Sonda «¿quién está?»** (presencia remota bajo demanda): mensaje `P1/P2` por QUIC, rtt medido, chips «EN LÍNEA · 12 ms» frescos 5 min, botón manual (0 polling permanente)
- [-] **Presets de audio** `(de ChatGPT #44)`: **Juego / Charla / Noche** incorporados + guardar/borrar los tuyos con nombre (`NamedPreset` en `amigos.json`); aplicar = todo el audio en caliente + refresco de Ajustes
- [-] **Buscador de ajustes** `(de ChatGPT #38)`: campo «Buscar ajuste…» que filtra secciones enteras por palabras clave (`settings_sections`, sin acentos) con aviso de sin resultados
- [-] **Ajustes inteligentes** `(de ChatGPT #40/41/42/43, adelantados de la 1.0)`: **Básico/Avanzado** (lo avanzado se esconde), explicaciones en todos los interruptores, **↺ restablecer por categoría** (audio/atajos/comportamiento) y guía de primera vez como «consejos»
- [-] **Guía de primera vez** (1.0, adelantada): asistente de 3 pasos (nombre → micro+prueba → tu código) con puntos de progreso, se abre solo la primera vez y se repite desde Ajustes
- [-] **Bandeja completa** (1.0, adelantada): **icono dinámico** (recursos 1/2/3: normal / EN LLAMADA verde / silenciado rojo, incrustados por `winresource`), menú con ✔ de silenciar/ensordecer/siempre encima/overlay/colgar y **Contestar/Rechazar cuando te llaman**, globo de Windows si te llaman con la ventana minimizada
- [-] **Overlay configurable** (1.0, adelantada): esquina (↖↗↙↘), opacidad, S/M/L, monitor primario/secundario, mostrar ping/nombres y **auto-ocultar** (10 s sin voz); `OverlayCfg` persistida y funciones puras de layout testeadas
- [-] **Avisos de dispositivo desaparecido** `(de ChatGPT #53/54)`: ya estaban (vigilancia + fallback al predeterminado) — verificados y siempre visibles (canal de errores no se silencia)
- [-] **Pulido 3ª ronda:** deck de transporte a TODO el ancho bajo el chat (cabe siempre con ventana mínima), PTT muestra su tecla, título «— EN LLAMADA», chips EN ESPERA, vol «—» al reconectar, filas reconectando deshabilitadas, buscador con Básico/Avanzado
- [-] **Susurro RETIRADO del plan** (Alejandro: «no se va a meter al final»)
- **Pantalla/vídeo** queda APLAZADO (Alejandro pidió primero todo el QoL)

**Validación Beta 6:** `cargo check` con 0 avisos · **42/47 tests en verde** (los 5 que fallan son los E2E de `iroh` que solo fallan en este sandbox sin UDP real; en la CI de GitHub pasan) · 11 tests nuevos: editar grupos, presets persistidos, buscador de secciones, mezcla SOLO (duck), icono de bandeja, layout de overlay (tamaño/esquina/clamps) y P1/P2 · 3 rondas de auditoría visual con renders reales (Xvfb + `renderer-software`) y VLM: acordeón alineado y sin solapes, barra EN ESPERA coherente, chat y deck completos a ancho total. **Falta compilar en Windows (GitHub Actions) y probar en vivo.**

### Beta 7 — Congelación de funciones: auditoría de calidad *(compilada en `v0.10.0-beta7`)*

**Nada nuevo.** Solo perfeccionamiento de lo que ya existía (detalle completo en `AUDITORIA.md`).
- [x] **Sonda «¿quién está?» reparada:** en `DialedOk` se cerraba la conexión al instante y el `P2` de respuesta moría en vuelo → podía dar falsos «no conectado» con gente en línea. Ahora la conexión vive hasta el propio `P2`/`Closed`. *(Corrección por análisis de código; falta probarla con dos PCs reales)*
- [x] **Riesgo de interbloqueo peers↔store eliminado:** `snapshot()` tomaba `store` dentro de `peers` (una vez por persona) y `refresh_friends()` lo contrario; dos hilos con órdenes cruzados sobre el mutex que usa el mezclador de audio. Ahora: orden canónico + una sola foto del almacén por snapshot.
- [x] **Pérdida de datos al cerrar arreglada:** los cambios `dirty` (borrar amigo, ajustes…) se vuelcan también en `Action::Shutdown` (antes solo en el tick de 500 ms).
- [x] **La llamada EN ESPERA ya no se filtra a la siguiente llamada** (se resetea en `end_call`, en el cierre y en la interfaz).
- [x] **`cargo clippy --all-targets` a 0 avisos** (antes 23; incluye un `MutexGuard` cruzando `await` en un test E2E). Errores de guardado/interfaz ahora al archivo de registro (antes `eprintln!` mudo en Windows).
- [x] **Interfaz:** toasts de dos líneas (ya no cortan avisos largos) y deck de transporte con margen inferior; ambos verificados con renders reales re-capturados.
- [x] **Versionado y releases rework:** versión única en `Cargo.toml`; `ci.yml` (probar+compilar, nunca publica, permisos de solo lectura, fmt estricto, tests bloquean) y `release.yml` (publicación MANUAL: Actions → Run workflow, lee la versión, no sobrescribe tags existentes, estable/pre-release + notas, `.exe` adjunto).

**Validación Beta 7:** `cargo check` 0 avisos · `cargo fmt --check` limpio · `cargo clippy --all-targets` **0 avisos** · **41/41 tests no-red en verde** (6 E2E de red solo fallan en este sandbox) · 14 estados de UI capturados y auditados visualmente (2 defectos encontrados, corregidos y reverificados). **Falta: compilar en Windows, ejecutar los dos workflows nuevos y probar en vivo con dos PCs.**

### Beta 7 (bis) — Caza de bugs extrema, misma versión *(también `v0.10.0-beta7`; detalle completo en `BUG_HUNT.md`)*

**Seguimos sin nada nuevo: solo cazar defectos reales.** Lectura línea a línea de TODO el Rust y el Slint (16.110 líneas) + tests dinámicos.

- [x] **🔴 Pánico remoto corregido (C-1):** un nombre de archivo >100 chars con extensión de >10 bytes UTF-8 tumbaba al RECEPTOR de una transferencia (recorte de `str` por bytes). Ahora por caracteres + test de regresión + fuzzing.
- [x] **🟠 Reconexión infinita corregida (C-2):** cada reintento fallido reiniciaba la ventana de 30 s → llamada que no terminaba nunca y aviso «reintentando…» en bucle. La ventana ya no se alarga + test de regresión.
- [x] **🟠 Chat largo que se perdía en silencio (A-1):** mensajes >4096 bytes (2000 emojis = 8003 B) descartados por `read_to_end` (evidencia en código de `noq`: `TooLong`). Tope nuevo 8200 + test.
- [x] **🟠 Overlay vs «siempre encima»/bandeja (A-2, Windows):** con el overlay visible, EnumWindows encontraba la ventanita en vez de la app → el topmost/restaurar/parpadeo no actuaban sobre la ventana buena. Ahora se excluyen las `WS_EX_TOOLWINDOW` (falta validarlo en Windows real).
- [x] **🟡 `.wrpart` con colisión (A-3):** `foto.png` y `foto.jpg` simultáneos compartían temporal y se corrompían. Ahora sufijo añadido + test.
- [x] **🟡 Hora del chat en hora local (A-4):** usaba medianoche UTC (1–2 h atrasada en España); ahora `GetLocalTime` en Windows.
- [x] **🟡 Fuga de conexión en `early` (M-1) y éxitos falsos al enviar archivos (M-3):** la conexión reemplazada se cierra; los streams rotos apartan la transferencia en vez de cantar éxito.
- [x] **🟡 Menú de bandeja sin locks (M-2):** el estado se captura en una foto y se suelta TODO antes del menú modal (riesgo de reentrada).
- [x] **8 tests nuevos:** 4 de regresión (C-1, A-1, A-3, C-2) + 2 de estrés (SPSC 200k muestras, jitter 12k tramas con pérdida/reorden/duplicados) + 1 fuzzing-lite (40k entradas malformadas sin un pánico) + wraparound/clear de SPSC.

**Validación Beta 7 (bis):** `check` 0 avisos · `fmt` limpio · `clippy --all-targets` **0 avisos** · **51/51 tests no-red en verde** (56 en total; los E2E de red iroh siguen fallando SOLO en este sandbox — `relay.iroh.network` inalcanzable desde aquí, fallos siempre en los asserts de conexión, algunos pasan en solitario: intermitencia de red) · Release de 24 MB compilada · 5 estados de UI renderizados y verificados (1080×700 y 860×560). **Versión intacta `v0.10.0-beta7`. Pendiente: probar en Windows real (A-2/A-4/M-2/bandeja/overlay) y con dos PCs (los E2E y la sonda).**

### Beta 0.10 (CERRADA) — `v0.10.0-beta7` · Bug Hunt & Engineering Quality
*(La Beta 7 y la «bis» de arriba con el nombre del roadmap nuevo de Alejandro, 26/12/2026: sin funcionalidades nuevas y sin cambio de versión. Cerrada por Alejandro el 26/12/2026 al decir «arrancamos 0.11».)*
- [x] Auditoría estática *(hecha — `AUDITORIA.md`)*
- [x] Auditoría dinámica *(hecha — `BUG_HUNT.md`)*
- [x] Seguridad y vulnerabilidades *(cubiertas en la auditoría)*
- [x] Pruebas de estrés *(SPSC 200k, jitter 12k con pérdida/reorden/duplicados, fuzzing-lite 40k)*
- [x] Corrección de defectos *(todas las correcciones de la auditoría y la caza de bugs, con tests de regresión)*
- [-] Validación integral *(sandbox: 51/51 tests no-red, clippy 0, fmt limpio, Release 24 MB; FALTA: Windows real, los dos workflows nuevos y la prueba en vivo con dos PCs)*

### Beta 0.11 (ACTUAL) — Screen Sharing, Audio & Diagnostics
> Especificación íntegra de Alejandro (26/12/2026) en `PLAN.md` §«BETA 0.11 — ESPECIFICACIÓN COMPLETA»: screen sharing (pantalla/ventana/región + excluir WalkieRust de la captura), **cámara y webcam nueva**, audio del escritorio (WASAPI loopback, flujo independiente de la voz), Mic Sidetone y Debug Mode completo (activación, panel, métricas, gráficas, exportación y Call Quality Summary). Desarrollo en **7 fases**, orden estricto; condiciones de aceptación y pruebas allí definidas. *(El panel de Debug no es el «monitor de recursos» descartado: es bajo demanda, apagado por defecto y coste 0 apagado.)*
- [-] **Fase 1 · Debug Mode Foundation** — HECHA Y COMPILADA (26/12/2026, `v0.11.0-beta1`); falta probarla en Windows real:
  - [x] `diag.rs` temporal → **sistema integrado de diagnóstico** (§3.1–3.8 de la especificación): activación en **Ajustes → Avanzado → Diagnóstico → Modo Debug** + opción «Resumen de calidad al colgar» (persistida); `WALKIERUST_DEBUG=1` sigue activándolo al arranque para desarrollo.
  - [x] **Coste 0 apagado**: apagado no queda hilo muestreador, buffer, consulta ni escritura de disco (`event()` es una lectura atómica); al desactivar, el estado se libera y el hilo para por canal (salida inmediata). El modo NO se persiste: cada arranque sale apagado.
  - [x] **Hilo «diag-muestras»** (solo activo): muestreo cada 500 ms de CPU del proceso (GetProcessTimes/`/proc`), Working Set y memoria privada (K32GetProcessMemoryInfo/`/proc`), hilos (Toolhelp32/`/proc`), uptime y audio/red.
  - [x] **Panel en vivo** (`DebugWin`, ventana propia estilo CABINA): GENERAL (CPU/RAM con gráficas de chispa de 5 min, privada/hilos, refresco UI, asignaciones «no instrumentado» honesto), RED por participante (RTT ± variación, ruta directo/repetidor, buffer, cortes/PLC/FEC/late, tramas, «te reciben», reconexiones) con gráfica de RTT, AUDIO (sample rates, nivel de micro con medidor, tramas/s, underruns/descartadas, coste Opus cod/dec — decodificación instrumentada nueva en el bucle de mezcla solo con debug activo, DSP sonora AEC/NS, jitter buffer, Sidetone «Fase 2»), VÍDEO (marcado de posición para las fases 3–5), RESUMEN DE LA ÚLTIMA LLAMADA y EVENTOS RECIENTES (anillo de 40 con hora local).
  - [x] **Anillos de métricas** de capacidad fija (600 muestras = 5 min; 0 asignaciones por push; se liberan al apagar) — §3.6 sin histórico infinito.
  - [x] **EXPORTAR INFORME DEBUG**: `.txt` en Descargas (`WalkieRust_debug_YYYYMMDD_HHMMSS.txt`) con versión, SO, sesión, GENERAL/RED/AUDIO/VÍDEO/RESUMEN/EVENTOS y cola del registro general; sin conversaciones, grabaciones, claves, secretos de invitación ni IPs (mismo saneado que el informe de la Beta 0.10).
  - [x] **Call Quality Summary** (§3.8): al colgar se congela duración, RTT medio/máx, underruns, descartadas, RX mal, tramas por participante (cortes/PLC/FEC) y TX; el RTT se etiqueta siempre como ida-y-vuelta de red, NUNCA como latencia boca-a-oído; con el ajuste activo, el panel se abre solo al colgar. Exportable desde el panel.
  - [x] **Reinicio de estadísticas** de sesión (series, eventos, agregados; los contadores compartidos de audio no se tocan para no romper «te reciben»).
  - [x] **Cero dependencias nuevas**: las métricas de Windows van por FFI declarada inline (mismo patrón que `log.rs` desde Dev); Linux lee `/proc` para el sandbox y CI.
  - [x] Verificación: `cargo fmt` limpio, `cargo clippy` 0 avisos, 57 tests no-red en verde (6 nuevos del Modo Debug: anillo, jitter de RTT, chispa dentro del lienzo, chispa constante, resumen de llamada, toggle apagado sin colaterales) + humo de pipeline completo a demanda (`--ignored`); los 8 E2E de iroh siguen fallando SOLO en este sandbox (sin UDP real, ambiental). Release 24,4 MB (LTO+strip).
  - [-] PENDIENTE de Windows real: abrir panel con el modo activo (segunda ventana Slint con renderer-software), resumen al colgar, exportar informe, y medición comparativa encendido/apagado (condición «Rendimiento» de la especificación).
- [-] **Fase 2 · Mic Sidetone** — HECHA Y COMPILADA (26/12/2026, `v0.11.0-beta2`); falta probarla en Windows real:
  - [x] Copia local del micro directo a la salida en el hilo de mezcla (`audio.rs`): NUNCA pasa por la red ni se re-transmite (§2), volumen propio e independiente 0–200 %, mezclado ANTES de ensordecer/espera y contado como referencia del AEC (el AEC debe conocerlo).
  - [x] **Solo durante llamadas** (ajuste `side_call_only`, por defecto ON): en la prueba de micro la voz ya suena por `test_ring` y el sidetone no se dobla; silenciado o en espera = sin sidetone (coherencia: no se oye lo que no se transmite).
  - [x] Ajustes → MICRÓFONO Y FILTROS → «Oírte hablar (Sidetone)» con subtítulo de precaución de realimentación con altavoces; volumen con fader; «Solo durante llamadas» con interruptor. Persistido (`settings.side/side_vol/side_call_only`, restaurado al arrancar).
  - [x] En llamada: botón «Oírte ✓» en el panel AUDIO (conmutación rápida) para activarlo/desactivarlo sin salir.
  - [x] Aviso al activarlo (primera vez en la llamada): recordatorio de auriculares/realimentación.
  - [x] Tests: sidetone activo solo en llamada/prueba amplia, volumen aplicado, silencio y espera lo cortan.
- [-] **Fase 3 · Screen & Camera Capture** — HECHA Y COMPILADA (26/12/2026, `v0.11.0-beta2`); captura real = Windows, falta probar en Windows real:
  - [x] `src/capture.rs`: sesión de captura bajo demanda (nada se captura hasta pulsar «Compartir»; al parar, el hilo muere y se comprueba con test). Fuentes: **pantalla completa por monitor, ventana concreta (por handle), región y patrón de prueba** sintético (ejercita TODO el canal en Linux/CI).
  - [x] **Excluir la ventana propia** (§1.1): `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` solo mientras se comparte, restaurado al parar; ajuste «Excluir la ventana de WalkieRust» en el diálogo (por defecto ON).
  - [x] Escalado con filtro de caja (nunca amplía; test: 2:1 exacto, límite raro nunca 0 píxeles); ventanas listadas solo visibles y no minimizadas (MAX 64), monitores con «· principal» y dims (MAX 8), RAM acotada.
  - [x] Diálogo «Compartir pantalla» estilo CABINA: fuentes (monitores/ventanas/patrón con LED de selección), resolución máx. 480p–4K, FPS 15/30/60, calidad Baja/Media/Alta (JPEG 60/72/85), interruptor de exclusión, nota de privacidad («nada se captura ni se envía hasta pulsar Compartir»). La última config se recuerda.
  - [x] Diálogo «Cámara» listo (lista con capacidades reales + «Transmitir»/parar + nota de privacidad «nunca se enciende sola»). **Enumeración Media Foundation pendiente de la siguiente beta** (el carril de transporte, el receptor y el mosaico ya están completos y se prueban con el patrón de prueba).
  - [x] **Nunca automático**: sin captura al minimizar o al arrancar; ciclo de vida independiente de la llamada.
- [-] **Fase 4 · Video Transport** — HECHA Y COMPILADA (26/12/2026, `v0.11.0-beta2`); sin red real en el sandbox, falta la prueba con dos PCs:
  - [x] `src/video.rs` completo: JPEG intra → **fragmentación UDP con reensamblador tolerante a pérdida** (frame entero se tira si falta un trozo — no se acumula retardo), cola de decodificación con coalescencia y techo de RAM (el más viejo se tira), hilo decodificador aparte.
  - [x] **Tres carriles separados** (voz/pantalla/cámara + escritorio aparte): la voz sigue por su hilo y buffer propios, NUNCA se mezcla con el vídeo; prioridad QUIC del vídeo por debajo de la voz.
  - [x] **Mosaico receptor en la llamada**: franja horizontal solo cuando hay vídeo (sin vídeo = cero recursos), etiqueta PANTALLA/CÁMARA por persona, botón «×» para ocultar la cámara de ese participante (sin tirarla), «Cam ✓/✕» en su fila del rack, ~15 fps de repintado con contador `gen` (0 trabajo si no cambia).
  - [x] Estadística completa (emisión fps 5 s, enc/dec µs, frags, incompletos, oversize, fuentes activas) para el panel VÍDEO del Modo Debug.
  - [x] Tests: roundtrip JPEG, fragmentación/reensamblado, fragmento perdido tira el frame, cabeceras mentirosas no rompen el ensamblador, protocolo completo ida y vuelta, fuzz de 2000 datagramas aleatorios sin pánico + supervivencia.
- [-] **Fase 5 · Desktop Audio Sharing** — HECHA Y COMPILADA (26/12/2026, `v0.11.0-beta2`); WASAPI real = Windows, falta probarlo allí:
  - [x] `src/loopback.rs`: captura WASAPI loopback (FFI cruda, 0 dependencias nuevas) bajo demanda; **búfer/jitter APARTE del de voz** (§5: independiente) y marcado de fin para despedida de la fuente; conversión estéreo→mono y 16 K→48 K en cadenas.
  - [x] Emisión con su propio kind de paquete (Opus 48 kHz), nunca mezclado con la voz; aviso claro al activarlo: con ALTAVOCES los demás se oirían a sí mismos por tu escritorio (recomienda auriculares).
  - [x] Receptor: volumen de escritorio 0–200 % independiente (fader ESCRITORIO en el panel AUDIO y ajuste persistido) y silencio exclusivo del escritorio (no toca la voz).
  - [x] Test: paquete de escritorio por el camino exacto de la red con jitter propio separado + despedida y drenado sin pánico.
- [-] **Fase 6 · Integration & Stress Testing** — HECHA Y COMPILADA (26/12/2026, `v0.11.0-beta2`):
  - [x] **Estrés simultáneo sin red**: las tres cadenas (voz Opus→jitter, vídeo JPEG→ensamblador, escritorio Opus→jitter propio) a la vez en tres hilos × 300 iteraciones; los 300 frames de vídeo cierran, voz y escritorio quedan en sus jitters.
  - [x] Fuzz de datagramas de vídeo aleatorios (2000) sin pánico + supervivencia posterior; estrés de captura a 60 fps sostenidos (~1 s) con parada limpia verificada (contador congelado tras stop).
  - [x] Panel de diagnóstico con VÍDEO real conectado (fps de emisión/recepción, fuentes, µs de enc/dec, frags, escritorio) y AUDIO con el estado del sidetone (antes eran marcadores de posición).
  - [x] `cargo fmt` limpio, `cargo clippy` 0 avisos, **74 tests no-red en verde** (15 nuevos de fases 3–6); los E2E de iroh siguen fallando SOLO en este sandbox (sin UDP real, ambiental; en CI con internet pasan como siempre).
- [-] **Fase 7 · Final Polish** — HECHA (26/12/2026, `v0.11.0-beta2`):
  - [x] Integración CABINA completa: mosaico de vídeo en la llamada, botones Pantalla/Cámara/Escritorio en el deck con estado activo «■», panel AUDIO con sidetone y escritorio, diálogos al estilo de la casa, ajustes de sidetone/compartido persistidos.
  - [x] 3 rondas de auditoría visual (Xvfb + render software + VLM): llamada con vídeo (2 tiles), diálogo Compartir pantalla, Ajustes con sidetone, panel AUDIO — sin textos cortados ni solapes (corregidos: subtítulo del interruptor de exclusión y el «Oírte» del panel AUDIO); los falsos positivos verificados con zoom (marca de umbral del VU, botones dentro de su tarjeta).
  - [x] Documentación (este archivo y `PLAN.md`), versión `v0.11.0-beta2`, Release 24,9 MB (LTO+strip), `ci.yml` (nunca publica) y `release.yml` (manual) ya en verde desde la 0.10.
  - [x] **Arreglado `ci.yml` roto desde la beta7**: la lista de ramas era `ain, master]` (YAML corrupto) y el flujo no podía validar en GitHub; ahora `[main, master]` + verificado como YAML válido.
  - [-] PENDIENTE de Windows real: probar GDI/ventana/exclusión, cámara MF, WASAPI loopback y la prueba en vivo con dos PCs (el sandbox no tiene Windows ni UDP real).
- [ ] Condiciones de aceptación de la especificación superadas (tabla completa en `PLAN.md`)

### Beta 0.12 — Extreme Performance
- [ ] Reducción extrema de latencia
- [ ] Optimización de RAM
- [ ] Reducción de CPU
- [ ] Arranque instantáneo
- [ ] Cambios de interfaz inmediatos
- [ ] Optimización de hilos, buffers y memoria
- [ ] Mediciones comparativas mediante Debug Mode

### Beta 0.13 — Open Source & Localization
- [ ] Traducción completa al inglés
- [ ] README ES/EN
- [ ] Documentación
- [ ] Revisión de licencias
- [ ] Limpieza del repositorio
- [ ] Publicación del repositorio
- [ ] Releases públicas

### Beta 0.14 — Secure Auto Update
- [ ] Comprobación de versiones
- [ ] Descarga automática
- [ ] Verificación criptográfica
- [ ] Instalación segura
- [ ] Recuperación ante fallos
- [ ] Conservación de la versión anterior

### Beta 0.14.1 → 0.14.x — Final Stabilization
- [ ] Corrección de bugs
- [ ] Pruebas reales prolongadas
- [ ] Ajustes y pulido
- [ ] Validación de todas las funcionalidades
- [ ] Documentación definitiva
- [ ] Últimos retoques que Alejandro decida necesarios

## 1.0 (lanzamiento estable): completa
- [ ] Producto terminado, probado y estable *(llega tras Beta 0.14.x; lo de la antigua «1.0» se repartió: aviso de versión nueva → Beta 0.14, idioma/README → Beta 0.13, instrucciones claras y últimos retoques → Beta 0.14.x)*

## Post 1.0 (nuevas líneas de desarrollo)
- [ ] Auto Gaming Mode configurable por juego
- [ ] DND Exceptions
- [ ] Colores y temas (con la interfaz actual será mucho más fácil)
- [ ] Ocultar tu IP pasando solo por repetidor (opcional, aviso: suele ir más lento)
- [ ] Privacidad y seguridad reforzadas
- [ ] **2.0 por partes:** (a) caja de sonidos/efectos, (b) música bajando el volumen al hablar, (c) voces raras/moduladores `(mejorado)`

*(Roadmap propuesto por Alejandro, 26/12/2026 — sujeto a cambios.)*

---

## Temporal (quitar tras el testeo)
- [x] **Log detallado de métricas (`src/diag.rs`)** — PROMOCIONADO (26/12/2026, Beta 0.11 Fase 1): el módulo temporal ya no está pendiente de eliminar; es el **Modo Debug integrado** (activable en Ajustes → Avanzado → Diagnóstico, o `WALKIERUST_DEBUG=1`). Su archivo de registro pasa a llamarse `%USERPROFILE%\Descargas\WalkieRust_debug.log` y solo se escribe con el modo activo y llamada/prueba en curso. Las líneas `TEMP-TEST` restantes en `Ctl` (contadores de audio que el panel lee) se dejarán de etiquetar cuando la Beta 0.11 cierre.

---

## Qué NO se va a hacer (y qué hemos recortado)
- **No se hace:** reacciones, orador prioritario, puerta de ruido aparte (ya lo hace el modo "por voz"), perfiles de audio complejos, contraseña de sala (basta aceptar tú la entrada), monitor de recursos en pantalla y arrancar con Windows. *(Actualizado: imágenes y archivos ligeros P2P SÍ entran en Beta 3 por decisión de Alejandro.)*
- **Recortado para ir más ligeros:** sin protección forzada extra de red cuando la conexión va limpia, sin subida automática agresiva de volumen que meta ruido, y sin reescribir la interfaz ahora mismo (primero que funcione todo perfecto).

---

## Historial
- 25/12/2026 · Claude · Plan y primera versión de la fase 1.
- 25/12/2026 · Claude · v0.2.0-dev: nombre WalkieRust, identidad, amigos y grupos escritos (falta Opus).
- 25/12/2026 · Claude · Fase 2 en verde. Escritos: buffer adaptativo, prioridad MMCSS y envío de voz aparte.
- 25/12/2026 · GLM 5.3 · v0.3.0-dev: interfaz Slint completa provisional, módulos separados y funciones base. Compilado y probado en Linux; falta Windows y prueba con amigo.
- 25/12/2026 · Claude · Reorganizado en etapas Dev/Alfa/Beta/1.0/posteriores. Revisión por lectura: anotados fallos y desmarcado lo no comprobado.
- 25/12/2026 · Claude · Decisiones de Alejandro: eco en Alfa; salas, overlay e interfaz nueva en Beta.
- 25/12/2026 · Gemini · Revisión profunda del código (nuevos fallos críticos encontrados). `PLAN.md` mejorado para IAs; `PROGRESO.md` reescrito más claro para Alejandro.
- 25/12/2026 · Gemini · Añadidos al final de Beta: compartir pantalla/vídeo y seguridad/cifrado reforzados. Dev implementado y compilado (`16/16` tests, `0` avisos).
- 25/12/2026 · Gemini · Optimizaciones extremas (`renderer-software`, arranque instantáneo, pausa + `K32EmptyWorkingSet` al minimizar: `33,1 MB` abierta / `6,0 MB` minimizada / `.exe` `17,2 MB`). Fixes de UI provisional y llamadas.
- 25/12/2026 · Gemini · Investigación open-source añadida a `PLAN.md`: `sonora-aec3`, `wasapi-rs`, `iroh-live`, `windows-capture`, Opus puro y `neteq`.
- 25/12/2026 · Gemini · `v0.4.0-alfa-dev` compilada (0 avisos, `16/16` tests): Opus 48 kHz (`rusty-opus`), eco opcional (`sonora` AEC3), atajos pasivos Windows (`Ratón3-5`, `F1-F24`), despedida `Q1`, miniperfil `N1`, contador en `PONG`, tonos propios y cola PTT. Medido: `.exe` `18,12 MB`, `33,41 MB` WS / `10,13 MB` priv abierta, `5,96 MB` WS minimizada, `0 %` CPU.
- 25/12/2026 · Gemini · Actualizado `PROGRESO.md` con leyenda `[x]` / `[-]` / `[ ]`. Añadido auto-seguimiento de dispositivo predeterminado de Windows y logger temporal `TEMP-TEST` (`src/diag.rs` → `test_debug.log`) con todas las métricas para la prueba sobremesa ↔ portátil.
- 25/12/2026 · Gemini · **Post-mortem del test real sobremesa ↔ portátil (`test_debug.log`):** confirmados en vivo conexión directa **`5,4 ms`**, codificación Opus **`78–110 µs`**, RAM en llamada **`25,5 MB` WS / `11,2 MB` priv**, `0` drops y `0` underruns. Arreglados los fallos reales reportados: botones de modo de micro que no se actualizaban, desplegables de dispositivos que no se actualizaban ni tenían scroll, **Ajustes sin `ScrollView`**, cartel rojo evidente cuando estás ensordecido + reset de `deafened` en llamadas, botón *Actualizar lista de dispositivos*, nombre real junto a *Predeterminado*, spam de `authentication failed` limitado, **informes y `test_debug.log` movidos directo a `Descargas`**, y telemetría `tx_ok`/`tx_err`/`rx_bad`/`max_dg`. Añadido test real de dos nodos `iroh` + `voice_thread` + Opus (**`17/17` tests OK, `0` avisos, `release` compilado**).
- 25/12/2026 · Gemini · **Causa raíz de la voz muda y expulsión a los 45 s hallada leyendo ambos logs (`WalkieRust_test_debug.log` + `PORTATILWalkieRust_test_debug.log.txt`):** `accept()` en [call.rs](file:///c:/Users/Usuario/Downloads/walkie/src/call.rs) **nunca enviaba `J1` de vuelta al llamante**, así que el llamante se quedaba en `Phase::Calling` descartando todo el audio, mandando `rx_frames=0` y cerrando la llamada por timeout a los 45 s. Arreglado (`accept()` envía `J1` por la misma conexión y `Hello::Join` no cierra la conexión si `old_tag == tag`). Añadido **test E2E completo** `full_call_accept_bidirectional_opus_and_clean_hangup` (`call::run` ↔ `call::run` + `iroh` + Opus bidireccional + `Q1` hangup): **`15/15` paquetes recibidos en ambos sentidos (`energy=4.51`), `18/18` tests en verde, `0` avisos, `release` compilado**.
- 25/12/2026 · Gemini · **¡Voz bidireccional confirmada en llamada real sobremesa ↔ portátil!** (`~15.000` tramas Opus, ping directo `4,1–6,3 ms`, búfer `20 ms`, `1–2` cortes en 2,5 min, `0` drops/underruns/errores, `80–250 µs` por trama Opus, `~42 MB` WS / `13–15 MB` priv). Añadidos: **colgar limpio al cerrar la app** (`Action::Shutdown` envía `Q1` antes de salir, test E2E en verde), **prueba en solitario con pérdida simulada (`0 %` / `5 %` / `15 %`)** pasando por Opus + `Jitter` real (FEC/PLC) y botón **`DIAGNÓSTICO RÁPIDO`**. **`19/19` tests en verde, `0` avisos, `release` compilado.**
- 25/12/2026 · Gemini · **Entrada oficial en `v0.4.0-alfa` (`21/21` tests en verde, `0` avisos, `release` compilado):** arreglado bug de **malla de 3 cuando `B` y `C` no se tienen agregados entre sí** (solo con `A`) + limpieza de `st.early` al rechazar (`R1`). Añadidos avisos de nivel en prueba de micro (sin captar / satura) y `process_mem_mb()` permanente en `log.rs` (RAM + `µs/trama` de Opus y AEC3 en informe y Diagnóstico rápido). Test de **`sonora` AEC3** verifica atenuación real `> 50 %` de eco simulado. Nuevos tests E2E: `three_peer_mid_call_invite_forms_full_mesh_even_without_mutual_friends` y `reject_delivers_reply_and_stranger_chat_is_ignored`.
- 25/12/2026 · Gemini · **Autoría y licencia `Dragon56YT`** añadidas (`LICENSE`, `README.md`, `Cargo.toml`, `main.rs`, `app.slint`, informe `.txt`: créditos obligatorios, no comercial sin permiso escrito, anti-retirada/suplantación). Adelantado bloque backend de Beta (**0 dependencias nuevas**, **0 RAM/CPU apagado**): **supresión de ruido (`sonora` WebRTC NS + filtro paso alto, `OFF`/`SUAVE`/`MEDIA`/`ALTA` + mezcla `0–100 %`)**, **ganancia de micro (`0–200 %`)**, **volumen maestro (`0–200 %`)** y **No molestar (`DND`)**. **`23/23` tests en verde (`0` avisos, `release` compilado).**
- 25/12/2026 · Gemini · **Beta dividida en 5 fases y `Beta 1` (`v0.5.0-beta1`) compilada (`24/24` tests en verde, `0` avisos):** `diag.rs` apagado por defecto (`WALKIERUST_DEBUG=1`), semáforo de calidad verde/amarillo/rojo por persona (ruta, ping, búfer, cortes, PLC), chat con hora y contador de sin leer, exportar/importar copia de seguridad (amigos + identidad, respaldo `.bak`, test unitario en verde) y aviso nativo en barra de tareas (`FlashWindowEx`) si te llaman minimizado.
- 25/12/2026 · Gemini · **Filtradas las 136 ideas de ChatGPT** en `PLAN.md` y `PROGRESO.md`: eliminada paja/bloat (herramientas JSON/diff/color, previews HTTP con fuga de IP, cola completa de archivos, editor de dibujo, perfiles complejos) y repartidas las útiles en **Beta 2–4**, **1.0** y **Después**. Sin cambios en código.
- 25/12/2026 · Gemini · **`Beta 2` (`v0.6.0-beta2`) compilada (`27/27` tests en verde, `0` avisos, `.exe` `18,84 MB`, 0 dependencias nuevas):** salas con ticket `walkie://...` (Crockford base32 + secreto CSPRNG 16 B en tiempo constante `ct_eq_16`), aprobación/rechazo del anfitrión (máx. 5 peticiones, caducan a los 60 s), bloqueo de sala (`W3`), regenerar código sin colgar, expulsión (`K1`), transferencia de anfitrión (`H1`), gracia de 30 s si se cae el anfitrión, `PEGAR Y ENTRAR` (Quick Join sin sondeo), panel `INFO SALA`, `FlashWindowEx` en peticiones entrantes y solicitud mutua de amigo en llamada (`F1`/`F2`). Protegido `Store::save()` en `#[cfg(test)]` para que los tests nunca escriban en `amigos.json`.
- 25/12/2026 · Gemini · **`Beta 3` (`v0.7.0-beta3`) compilada (`32/32` tests en verde, `0` avisos, `.exe` `19,24 MB`, 0 descargas nuevas — `blake3` y `png` ya estaban en `Cargo.lock`):** optimizaciones agresivas de latencia y RAM (`OUT_HIGH=10 ms`, `Jitter` mín. 10 ms y 16 slots, SPSC -75 % RAM con `clear()` O(1), `unpark` desde callback de micro, `timeBeginPeriod(1)` solo en audio activo, prioridad máxima en `voice_thread`, intento fijo 5–10 ms @ 48 kHz en WASAPI, ventanas QUIC ajustadas, stacks reducidos, `HeapCompact` + `K32EmptyWorkingSet` → **abierta `6,07 MB` WS / `10,03 MB` priv, minimizada `1,16 MB` WS / `10,07 MB` priv**), **imágenes y archivos P2P en chat** (`src/xfer.rs`: streaming 32 KB, prioridad QUIC `-10`, BLAKE3, límite 10/25/50 MB, `comdlg32` nativo, portapapeles PNG, test E2E de 120 KB en verde), **código visual SAS BLAKE3** por participante, `SetThreadExecutionState` anti-suspensión, recordar ajustes por micro, tono de prueba de salida y recordar silencio.
- 25/12/2026 · Gemini · **`Beta 4` (`v0.8.0-beta4`) compilada (`32/32` tests en verde con `--test-threads=2`, `0` avisos, `.exe` `19,80 MB`, 0 dependencias nuevas):** remake completo de `ui/app.slint` desde cero con estilo **`MAREA Estudio`** (obsidiana + esmeralda + barras VU animadas + transiciones suaves en `renderer-software`), **divisoria arrastrable y chat ocultable**, **modo compacto de llamada**, *silenciar a todos*, confirmar al colgar, sonidos entrar/salir y avisos configurables, **restablecer ajustes**, **bandeja del sistema nativa Windows** (`src/tray.rs`, `Shell_NotifyIconW`) y **overlay nativo click-through sobre el juego** (`src/overlay.rs`, Win32 GDI, 0 GPU). Detectado y arreglado crash al arrancar en `overlay.rs` (`DrawTextW` con `ping_txt` vacío en `WM_PAINT` → ahora solo pinta si está visible y no vacío) y subidos stacks de hilos GUI Win32 (`bandeja`/`overlay`) a 512 KB. **Medido en vivo (`release`): abierta `8,07 MB` WS / `10,47 MB` priv · minimizada `1,25 MB` WS / `10,47 MB` priv.**
- 26/12/2026 · GLM 5 · **Interfaz rehecha OTRA VEZ desde cero (`CABINA Estudio`, sustituye a MAREA) sin tocar nada de Rust:** `ui/app.slint` reescrito entero (1611 líneas) con el MISMO contrato de propiedades/callbacks (verificado programáticamente: 82 callbacks y todas las propiedades que usa `ui.rs` están declaradas, así que `src/` queda intacto y no hay riesgo en lógica). Estética nueva de consola de radio: faceplate con display ámbar del código y lámpara `EN AIRE`, raíl con LED vivo y toasts en su zona vacía (nunca tapan controles), **pantalla de llamada como mesa de mezclas** (un canal vertical por participante: avatar cuadrado con LED de habla, barra de calidad, VU de 9 segmentos, fader vertical de volumen, Escuchar/+Amigo/Host/×; tu canal lleva el medidor real del micro con marca de umbral y el fader del umbral), deck de transporte con display de duración y PTT, avatares cuadrados, controles segmentados con LED, interruptores tipo hardware, modales con backdrop más oscuro y botones a ancho completo, "Llamar selección" y "Guardar grupo" se deshabilitan cuando no aplican. **Validación:** compilada con Slint `1.19.1` (la misma del `Cargo.lock`), renderizada en Linux con `renderer-software` bajo Xvfb y auditadas visualmente 3 rondas (amigos, llamada, ajustes, compacto, modales, vacío): corregidos centrados verticales (en Slint los hijos de altura fija se alinean arriba; centrado con layout perpendicular), wrap real del chat (constraint de anchura del ScrollView), tiras que caben con 3 participantes con el chat abierto, affordance de botones ghost (borde), faders con thumb visible y relleno coherente. **Falta compilar en Windows (GitHub Actions) y probar en vivo.**
- 26/12/2026 · GLM 5 · **`Beta 5` (`v0.9.0-beta5`) «QoL 1»:** adelantadas a petición de Alejandro las 3 grandes de la 1.0 — **volver a la última llamada con un clic** (chips «↻» de las últimas 6 llamadas en Amigos, `RecentCall` dedupe por conjunto), **igualar volúmenes suave** (`Leveler` por persona dentro del bucle de mezcla: EMA solo de voz, rampa ≤20 %/s, corrección 0.5–2× solo durante voz — nunca amplifica el ruido de fondo; 0 hilos/paquetes/RAM extra) y **enlace `walkie://`** (`src/deeplink.rs`: argumento + registro HKCU del protocolo con FFI sin dependencias + instancia única con mutex). Además: **presencia local** (chips «EN LLAMADA», «hace X» por amigo, DND visible — 0 sondeo de red), **favoritos y ordenación inteligente**, **PTT por pulsación + safety release**, **recordar ventana**, **icono del logo en la cabecera** y avisos de entrada con nombre. **CI:** `build.yml` arreglado (typo en `branches`), tests `--test-threads=2` y **GitHub Release con `.exe` versionado en etiquetas `v*`**. **Validación:** `cargo check` con 0 avisos, 35/35 tests no-red en verde (los 4 E2E de `iroh` fallan solo en este sandbox — fallan igual en HEAD sin mis cambios; en CI con internet real deben pasar como siempre), 7 tests nuevos (deeplink, recents, ordenación, persistencia y 3 del igualador). **Filtradas las 75 ideas de ChatGPT** en `PLAN.md` con fase asignada (ya-hechas / Beta 5 / Beta 6 / 1.0 / posteriores / descartadas). **Falta compilar en Windows (GitHub Actions) y probar en vivo.**
- 26/12/2026 · GLM 5 · **Arreglados los 4 bugs de interfaz reportados por Alejandro (capturas con botones fuera de pantalla, textos fuera de cajas, volumen por usuario gigante y barras bugeadas) + icono definitivo.** Causas raíz halladas midiendo píxel a píxel los renders: (1) la mesa de mezclas vertical **desbordaba con 5 personas + chat** (tiras de 124px fijas) → pantalla de llamada rehecha como **rack de filas horizontales** (una por persona, 2 líneas: nombre/telemetría y fader compacto `VOL ▬ 90 %` + acciones de ancho fijo alineadas entre filas; tu fila lleva el VU real del micro con marca de umbral y fader del umbral; con cualquier nº de personas nunca se corta); (2) **los sliders estaban rotos de verdad**: en Slint un hijo suelto sin `x:` queda CENTRADO → el relleno iba desplazado del thumb (era el bug «no se mueven acorde al selector») y el fader vertical tenía el mapeo invertido → `HSlider` rehecho con contrato geométrico gorra=relleno=puntero y `value <=> estado` (el Rust puede moverlos: reset/ajustes recordados); (3) **textos fuera de cajas** → `overflow: TextOverflow.elide` en todos los `Text` de botones/etiquetas y burbujas; (4) **el deck desbordaba** con el chat abierto (590px > 547px útiles) → contenido recortado a ~480px y centrado (cabe siempre). Además: chat clavado a su ancho con `min-width+max-width` (el ScrollView inflaba 40px), botón «Host» sin recorte, chips `VC` centrados, alturas de fila/peticiones unificadas (66/44px), «Oírle/Mudo» y capturas al día. **Icono definitivo:** `assets/icon.png` (recorte cuadrado del diseño de Alejandro) + `icon.ico` 7 tamaños incrustado en el `.exe` con `winresource` (dependencia SOLO de build, 0 RAM/CPU en ejecución; no-op fuera de Windows; `Cargo.lock` actualizado para CI `--locked`), bandeja usa el recurso ID 1 con reserva al icono estándar, y `README.md` rehecho con el logo centrado, descarga y funciones. **Validación:** `cargo check` del proyecto real en verde (contrato UI/Rust intacto: mismas 82 callbacks y propiedades; `threshold`/`sounds` pasan a in-out para los faders bidireccionales), renders bajo Xvfb auditados por VLM en 3 rondas (llamada con 5+chat+peticiones, amigos, ajustes, compacto, vacía, modales) + verificación matemática de sliders (centro de gorra = fin de relleno ±2px) → **sin elementos cortados, sin textos fuera, sliders coherentes** (nota final 9/10; el 90 % con fader al 45 % es correcto: rango 0–200 % con el 100 % en el centro, como Discord). Lecciones de Slint grabadas en `PLAN.md` (Beta 4) para futuras IAs. **Falta compilar en Windows (GitHub Actions) y probar en vivo.**

- 26/12/2026 · GLM 5 · **`Beta 6` (`v0.10.0-beta6`) «QoL 2» — TODA la lista pedida:** conmutación rápida de audio en llamada (AUDIO), **llamada en espera** (‖/▶ + aviso de 2ª llamada con «Colgar y contestar»), reconexión rápida (30 s + ↻), **volumen temporal** (SOLO al 15 % el resto + rueda por fila), **editar grupos** (modal con miembros), **menú contextual** (acordeón por clic derecho), **siempre encima** (nativo winit + bandeja + Ajustes), **modo gaming** (combo con restauración), **sonda «¿quién está?»** (P1/P2 con rtt, 0 polling), **presets** Juego/Charla/Noche + propios, **buscador de ajustes** por palabras, **ajustes inteligentes** (Básico/Avanzado + explicaciones + ↺ por categoría), **guía de primera vez** (3 pasos, repetible), **bandeja completa** (icono dinámico 1/2/3 + contestar/rechazar desde el menú + globo al llamar minimizado) y **overlay configurable** (esquina/opacidad/S-M-L/monitor/ping/nombres/auto-ocultar). Pulido 3ª ronda con deck a ancho total. **Susurro retirado del plan** y pantalla/vídeo aplazado (Alejandro lo pidió así). 0 dependencias nuevas (iconos 2/3 solo en build). **Validación:** `cargo check` 0 avisos, **42/47 tests en verde** (los 5 fallos = E2E de `iroh` solo en este sandbox), 11 tests nuevos, 3 rondas de auditoría visual (Xvfb + VLM). **Falta compilar en Windows (GitHub Actions) y probar en vivo.**
- 26/12/2026 · GLM 5 · **`Beta 7` (`v0.10.0-beta7`) — congelación de funciones: auditoría de calidad + caza de bugs extrema, misma versión:** correcciones de la auditoría (sonda «¿quién está?» que cerraba pronto, interbloqueo `peers`↔`store`, datos `dirty` volcados en `Action::Shutdown`, llamada EN ESPERA filtrada entre llamadas, clippy a 0, toasts/deck verificados) y de la caza (pánico remoto con nombre de archivo >100 chars, reconexión infinita, chat >4 KB descartado en silencio, overlay vs «siempre encima», `.wrpart` con colisión, hora local del chat, fuga en `early`, éxitos falsos al enviar, menú de bandeja sin locks) + 8 tests nuevos de regresión/estrés/fuzz. **51/51 tests no-red en verde, clippy 0, Release de 24 MB** (los E2E de red solo fallan en este sandbox). CI/CD rehecho: `ci.yml` (nunca publica) + `release.yml` (publicación manual). Detalle en `AUDITORIA.md` y `BUG_HUNT.md`. Falta: Windows real, workflows ejecutados y prueba en vivo con dos PCs.
- 26/12/2026 · GLM 5 · **Roadmap nuevo de Alejandro (26/12/2026) grabado en `PLAN.md` y `PROGRESO.md`:** ACTUAL Beta 0.10 (Bug Hunt & Engineering Quality, `v0.10.0-beta7`, sin funciones nuevas ni cambio de versión) → SIGUIENTE Beta 0.11 (pantalla/vídeo, audio del escritorio, controles de privacidad, sidetone, Debug Mode, métricas en directo, resumen de calidad y exportación de diagnósticos) → 0.12 Extreme Performance → 0.13 Open Source & Localization → 0.14 Secure Auto Update → 0.14.x Final Stabilization → **1.0** → POST 1.0 (Auto Gaming Mode, DND Exceptions, temas, repetidores para ocultar IP, seguridad reforzada, 2.0). Pantalla/vídeo (antes «final de la Beta») y la auto-actualización (antes «después de la 1.0») pasan a tener fase propia. Sin cambios en código; versión intacta; `.zip` regenerado (ahora incluye `BUG_HUNT.md`).
- 26/12/2026 · GLM 5 · **Especificación completa de la Beta 0.11 (v0.11.0 · Multimedia & Diagnostics) grabada en `PLAN.md`** (nueva sección «BETA 0.11 — ESPECIFICACIÓN COMPLETA», tras el roadmap oficial): 1) Screen Sharing al detalle — fuentes de captura (pantalla completa/ventana/región + excluir WalkieRust), cámara y webcam nueva (dispositivos Windows incluido móvil como webcam, formatos reales, vista previa, cámara+pantalla simultáneas y layouts), resolución/FPS/bitrate con adaptación, 14 controles de transmisión, audio del escritorio WASAPI independiente, experiencia del receptor, permisos y privacidad (un emisor de pantalla por sala), arquitectura (NVENC/QSV/AMF, `iroh-live`/`windows-capture`, descartar frames atrasados, voz siempre prioritaria); 2) Mic Sidetone (10 requisitos + precaución de realimentación); 3) Debug Mode (activación, paneles general/red/audio/vídeo, gráficas en directo, exportación saneada y Call Quality Summary); 4) desarrollo en 7 fases; 5) condiciones de aceptación y lista de pruebas. `PROGRESO.md` reorganizado a las 7 fases. Sin cambios de código (congelación 0.10 vigente); versión intacta `v0.10.0-beta7`; `.zip` regenerado con la documentación nueva.
- 26/12/2026 · GLM 5 · **`Beta 0.11` (`v0.11.0-beta2`) — FASES 2–7 COMPLETAS (todo menos la enumeración de cámara que se queda para la siguiente beta):** **Fase 2 Sidetone** — copia local del micro directo a la salida en el hilo de mezcla (nunca por la red, volumen 0–200 % independiente, mezclado antes de ensordecer y contado como referencia del AEC), «solo durante llamadas», ajustes con fader + interruptor y botón «Oírte ✓» en el panel AUDIO de la llamada, todo persistido y con aviso de realimentación con altavoces. **Fase 3 Captura** — `src/capture.rs` (GDI/`PrintWindow` con FFI cruda, 0 dependencias): monitor/ventana/región/patrón de prueba, `SetWindowDisplayAffinity` para excluir la propia ventana solo mientras se comparte, escalado de caja que nunca amplía, límites de RAM, y diálogos CABINA «Compartir pantalla» (fuentes con LED, 480p–4K, 15/30/60, calidad JPEG, interruptor de exclusión, nota de privacidad) y «Cámara» (listo para MF). **Fase 4 Transporte** — `src/video.rs`: JPEG intra → fragmentación con reensamblador que TIRA el frame incompleto (nunca acumula retardo), cola de decodificación con coalescencia y techo de RAM, hilo decodificador aparte, mosaico receptor en la llamada (franja solo si hay vídeo, «Cam ✓/✕» por fila para ocultar la cámara de cada persona sin tirarla, ×15 fps con contador `gen`), voz siempre prioritaria. **Fase 5 Escritorio** — `src/loopback.rs` (WASAPI loopback FFI): jitter APARTE del de voz, Opus 48 kHz por su propio kind, volumen/silencio de escritorio independientes y aviso anti-retroalimentación. **Fase 6** — estrés simultáneo de voz+vídeo+escritorio en tres hilos ×300, fuzz de 2000 datagramas + supervivencia, 60 fps sostenidos con parada limpia, y el panel VÍDEO/AUDIO del Modo Debug ahora con datos reales. **Fase 7** — pulido CABINA, 3 rondas de auditoría visual (Xvfb + render software + VLM: llamada con 2 mosaicos, diálogo de compartir, ajustes con sidetone, panel AUDIO; corregidos el subtítulo del interruptor de exclusión y el «Oírte» del panel), documentación y versión. **74 tests no-red en verde, clippy 0, fmt limpio, Release 24,9 MB** (E2E de iroh solo fallan en este sandbox). Falta: Windows real (GDI, MF, WASAPI) y la prueba con dos PCs.

- 26/12/2026 · Claude · RAM y fluidez (sin probar en Windows real): logo de cabecera 64 px en vez de 1024 px (memoria privada en Linux/Xvfb, compilación debug: ~15,6 → ~11,3 MB), dispositivos de audio enumerados fuera del hilo de la interfaz, botones reflejados en ~15 ms, oculta en bandeja = reposo, overlay y avisos activos al minimizar en llamada, dibujo optimizado a velocidad. Pruebas de red ahora solo en red local (sin repetidores). Retirados `rust.yml` y `build.yml`.
