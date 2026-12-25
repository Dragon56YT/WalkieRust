# WalkieRust · Progreso

`██████████` **Ahora: `v0.9.0-beta5` (Beta 5 · QoL 1: últimas llamadas, igualar volúmenes, walkie://, presencia y PTT; 35/35 tests no-red ok, 4 E2E de red fallan solo por el sandbox); siguiente: Beta 6 (pantalla/vídeo + QoL 2)**

> **Los dos átomos de WalkieRust (grabados a fuego):**
> 1. **RAM ridículamente baja** (tipo calculadora; sobre todo minimizada mientras juegas, sin quitar ni 1 FPS).
> 2. **Latencia extremadamente baja** y sin cortes.
> 3. **Arranque instantáneo** (sin esperar a internet para enseñar tu código).

| Etapa | Qué significa | Estado |
|---|---|---|
| **Dev** | Que compile en Windows, suene bien y no pierda datos | 🟢 Cerrada |
| **Alfa** | Ya se puede usar con amigos (incluido quien usa altavoces) | 🟡 En curso (`v0.4.0-alfa`) |
| **Beta** | Funciona fino, en 6 fases (UI nueva en Beta 4, QoL en Beta 5) | 🟡 Beta 5 compilada (`v0.9.0-beta5`) |
| **1.0** | Completa y pulida | ⚪ |
| **Después** | Extras (susurro, temas, 2.0) | ⚪ |

### Cómo leer las casillas
- `[x]` = **Completado, confirmado y probado**
- `[-]` = **Hecho y compilado, pero falta probarlo de verdad**
- `[ ]` = **Todavía no está hecho**

---

## Decisiones ya cerradas (para que no te lo vuelvan a preguntar)
- **Eco (amigo con altavoces):** entra en **Alfa**.
- **Salas con código (sin ser amigos):** entra en **Beta**.
- **Overlay sobre el juego:** entra en **Beta**.
- **Compartir pantalla / vídeo:** SÍ se hace, al **final de la Beta** (sin afectar nunca a la voz si está apagado).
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

## Beta: dividida en 5 fases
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

### Beta 6 — Pantalla/vídeo + QoL 2 *(plan)*
- [ ] **Compartir pantalla / vídeo** *(apagado por defecto y separado de la voz para no añadir retraso)* `(decisión)`
- [ ] Conmutación rápida de audio en llamada, llamada en espera, reconexión rápida, volumen temporal, editar grupos, menú contextual, siempre encima, modo gaming, sonda «¿quién está?», buscador de ajustes, presets y avisos de dispositivo desaparecido `(de ChatGPT)`

## 1.0: completa
- [ ] Guía la primera vez que abres la app (nombre, micro, prueba y tu código)
- [ ] Aviso cuando hay versión nueva (botón para abrir la descarga)
- [ ] Bandeja completa: icono dinámico, controles rápidos y aceptar/rechazar desde notificación de Windows `(de ChatGPT)`
- [ ] Overlay configurable: esquina, opacidad, tamaño, monitor, qué muestra y auto-ocultar `(de ChatGPT)`
- [ ] Ajustes inteligentes: avanzado/básico, explicaciones, restablecer por categoría y consejos de primera vez `(de ChatGPT)`
- [ ] Instrucciones claras y últimos retoques *(«volver a la última llamada», «igualar volúmenes» y «walkie://» ya entraron en Beta 5 a petición de Alejandro)*

## Después de la 1.0
- [ ] Susurro a una sola persona manteniendo una tecla
- [ ] Colores y temas (con la nueva interfaz será mucho más fácil)
- [ ] Ocultar tu IP pasando solo por repetidor (opcional, aviso: suele ir más lento)
- [ ] Actualizarse sola (con comprobación de seguridad antes de instalar)
- [ ] **2.0 por partes:** (a) caja de sonidos/efectos, (b) música bajando el volumen al hablar, (c) voces raras/moduladores `(mejorado)`

---

## Temporal (quitar tras el testeo)
- `[-]` **Log detallado de métricas (`src/diag.rs` → `%APPDATA%\WalkieRust\test_debug.log`):** guarda cada 1 s ping, ruta, búfer, cortes, PLC, FEC, paquetes perdidos/tarde, RMS/pico del micro, overflows/underruns, coste de Opus y AEC3 (µs) y RAM. **Eliminar `src/diag.rs` y las líneas `TEMP-TEST` en cuanto acabemos el testeo.**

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
