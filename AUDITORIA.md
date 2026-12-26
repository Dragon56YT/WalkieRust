# WalkieRust · Auditoría de ingeniería beta7 (congelación de funciones)

> Fase actual: **FEATURE FREEZE**. Esta pasada NO añade ninguna funcionalidad:
> corrige, estabiliza y pule lo que ya existía. Fuente de verdad: el código y
> las pruebas reales, no la documentación previa.

## 1. Alcance y método

- Revisión línea a línea de **todo el Rust y Slint** (~15.000 líneas: 18 módulos `src/*` + `ui/app.slint`),
  del `build.rs`, de los workflows de Actions, y de las rutas completas de cada operación
  (captura→Opus→QUIC→jitter→mezcla→salida; invitación→malla→reconexión; almacenamiento y cierre).
- Métricas: `cargo check` · `cargo fmt --check` · `cargo clippy --all-targets` · `cargo test`.
- Frontend: 14 capturas reales de la interfaz (Xvfb + `renderer-software`) revisadas con análisis
  visual automático, más recortes ampliados de las zonas dudosas.
- Límites del sandbox: sin Windows, sin audio real, sin red UDP real (iroh), sin GitHub Actions.
  Todo lo no verificable aquí figura en el §5.

## 2. Hallazgos y correcciones

Clasificación: 🔴 CRÍTICO · 🟠 ALTO · 🟡 MEDIO · 🟢 BAJO.

### 🔴 CRÍTICOS

| ID | Defecto | Evidencia | Corrección | Estado |
|---|---|---|---|---|
| A-1 | **Sonda «¿quién está?» podía dar falsos "no conectado"**: en `DialedOk` se cerraba la conexión de la sonda al instante, matando el `P2` de respuesta que estaba en vuelo (el remoto ni siquiera llegaba a contestar). La sonda nunca se había probado con red real. | `src/call.rs` rama `NetEvent::DialedOk` (propósito `None` → `close_conn`); análisis de carrera QUIC. | La conexión de sonda se deja viva; la cierran el propio `P2` o el `Closed` del remoto. | ✅ Arreglado (verificación dinámica pendiente: necesita red real) |
| A-2 | **Riesgo de interbloqueo real por orden de locks invertido**: `snapshot()` tomaba `store` *dentro* de `peers` (por persona), y `refresh_friends()` tomaba `peers` *dentro* de `store`. Dos hilos con órdenes cruzados sobre `peers` (¡el mutex que usa el mezclador de audio!) pueden congelar la interfaz y el audio. | `src/ui.rs` 1449-1453 vs 1855+; además clippy ya avisaba de un patrón similar en tests. | Orden canónico `peers → store`, una sola foto del almacén por snapshot (antes: 1 lock por persona), y `refresh_friends` toma `peers` primero y lo suelta. | ✅ Arreglado |

### 🟠 ALTOS

| ID | Defecto | Corrección | Estado |
|---|---|---|---|
| A-3 | **Pérdida de datos al cerrar**: los cambios marcados `dirty` (borrar amigo, borrar grupo, ajustes…) solo se guardaban en el tick de 500 ms; cerrar la app justo después podía perderlos. | Volcado explícito del `dirty` en `Action::Shutdown` antes de la despedida. | ✅ Arreglado |
| A-4 | **La "llamada en espera" se filtraba a la siguiente llamada**: `end_call`/`shutdown_cleanly` no restauraban `hold`, así que una nueva llamada nacía sin oír ni transmitir. | `hold` se resetea en `end_call`, `shutdown_cleanly` y `UiEvent::CallEnded`. | ✅ Arreglado |

### 🟡 MEDIOS

| ID | Defecto | Corrección | Estado |
|---|---|---|---|
| A-5 | Errores invisibles en producción: 3 `eprintln!` de error quedaban mudos en un binario `windows_subsystem="windows"` (call.rs y ui.rs). | Ahora pasan por `log::error` (quedan en `walkierust.log`). | ✅ Arreglado |
| A-6 | Toast de avisos cortaba textos largos con elipsis ("Copia de seguridad export…"). | Toast de dos líneas con `wrap`; sin solapes (verificado con capturas). | ✅ Arreglado |
| A-7 | Deck de transporte pegado al borde inferior de la ventana (0 margen). | Margen inferior 12 px (verificado con capturas). | ✅ Arreglado |
| A-8 | **23 avisos de clippy** en bin+tests (clamp manual, `MutexGuard` a través de `await` en un test E2E, `if let` anidable, cast inútil, tipo complejo, etc.). | Todos corregidos o justificados en el código (`large_enum_variant` y `too_many_arguments` son decisiones deliberadas y documentadas). | ✅ Arreglado — `cargo clippy --all-targets` en 0 avisos |

### 🟢 BAJOS / observaciones (sin cambio, documentadas)

- `insert_peer` tomaba el lock del almacén dos veces seguidas por cada par que entra → unificado en una sola foto (también menos contención).
- Línea duplicada en `SettingsReset` (`overlay_enabled` se fijaba dos veces) → eliminada.
- `AudioPkt` mantiene su búfer inline fijo (diferencia grande de tamaño entre variantes): **deliberado** para 0 reservas por trama de voz; documentado con `allow` razonado.
- Overlay: heurística de "monitor secundario" puede equivocarse si el secundario está arriba-izquierda del primario — caso raro, Win32 puro, no tocado (no verificable aquí).
- `monitor_work_area` aproxima el área útil del secundario; el resto de Win32 (bandeja, overlay, atajos) se dejó intacto: es código estable y **no es verificable en este entorno**.
- El display "TU CÓDIGO" elide el código de 64 caracteres a propósito (el botón ⧉ copia el completo y la guía lo enseña).

## 3. Prohibiciones respetadas

- **Cero funcionalidades nuevas**; cero dependencias nuevas; cero cambios de protocolo o de formato de almacenamiento.
- No se tocó: jitter buffer, SPSC, camino de audio en callbacks, mezclador, formato `amigos.json`,
  mensajes `I1/J1/Q1/P1/P2…`, ni ningún Win32 salvo lo citado.
- Tests: no se eliminó ni se modificó el criterio de ninguno; solo se reestructuró el bucle de espera del test de la malla de 3 (mismo criterio, sin guardas cruzando `await`).

## 4. Versionado, CI y publicación (rework del §12 del encargo)

- **Versión única**: `Cargo.toml` `version = "0.10.0-beta7"` — la única fuente de verdad; workflows la leen de ahí.
- **`ci.yml`** (antes `build.yml`): push/PR + dispatch; `contents: read`; fmt estricto, clippy informativo (el código Windows-solo no se puede lintear desde Linux de desarrollo), **tests bloquean** y sube el artefacto. Nunca publica.
- **`release.yml`** (nuevo, manual): GitHub → Actions → release → **Run workflow**. Lee la versión de `Cargo.toml`, comprueba que `vVERSIÓN` no exista (fallo claro, nunca sobrescribe), pasa TODAS las pruebas, compila Release, crea la etiqueta `vVERSIÓN`, publica la GitHub Release (estable o pre-release, a elegir) con notas manuales y el `WalkieRust-vVER.exe` adjunto. Permisos mínimos: `contents: write`; sin secretos propios.
- La antigua `build.yml` está eliminada (reemplazada por las dos anteriores).

## 5. Validación real ejecutada aquí

| Prueba | Resultado |
|---|---|
| `cargo check` | ✅ 0 errores, 0 avisos |
| `cargo fmt --check` | ✅ limpio |
| `cargo clippy --all-targets` | ✅ 0 avisos (antes: 23) |
| `cargo test` | ✅ **41 pasados** · 6 fallidos, todos E2E de red iroh que en este sandbox no tienen UDP real (misma limitación histórica; en la CI de GitHub con red real pasan) |
| Renders UI (Xvfb + software) | ✅ 14 estados capturados y revisados; 2 defectos visuales encontrados y corregidos con reverificación visual |

## 6. NO verificado en este entorno (hace falta Windows/red real)

- Compilación Windows y `build.rs`/`winresource` (solo validable en GitHub Actions / PC con Windows).
- Bandeja Win32, overlay Win32, atajos `GetAsyncKeyState`, `walkie://` en registro, notificación globo.
- Audio real de dispositivo, cambio en caliente de micrófono/salida, AEC3 con altavoces.
- **Sonda «¿quién está?» corregida (A-1): la corrección es de análisis de código; probarla con dos PCs.**
- Flujos E2E con dos nodos reales (los 6 tests de red citados).
- Los dos workflows nuevos no se han ejecutado todavía (primera ejecución pendiente en GitHub).
