# WalkieRust · Estado del proyecto

> **Versión actual:** `0.12.7` (lista para repo público)  
> Este documento es solo para ti: rápido, claro y sin tecnicismos.  
> El detalle técnico para las IAs está en [`PLAN.md`](PLAN.md).

---

## ¿En qué punto estamos?

| Etapa | Resumen | Estado |
|---|---|---|
| **Prototipo inicial** | Compila en Windows, se conecta y se oye | ✅ Completada |
| **Voz y llamadas básicas** | Llamadas P2P estables, eco, ruido y grupos | ✅ Completada |
| **Salas, chat, archivos y extras** | Salas con enlace, overlay, bandeja, presets, guía inicial | ✅ Completada |
| **Pantalla, cámara y diagnóstico** | Compartir pantalla/cámara, audio del PC, modo Debug | ✅ Hecho *(falta validar en tu PC con la nueva versión)* |
| **Actualización automática** | Comprobación, descarga firmada y aviso visual al actualizar | ✅ Hecho |
| **Pulido visual (rediseño UI)** | Nueva interfaz modular, limpia, sin desbordes ni exceso de botones | ✅ Hecho *(falta revisar capturas en `qa`)* |
| **QA automatizado** | Pruebas automáticas + capturas en GitHub Actions | ✅ Listo *(falta lanzar la primera pasada)* |
| **Rendimiento extremo** | RAM, CPU y fluidez en llamadas, vídeo y reposo | ✅ Primera pasada hecha *(falta medir en `qa` y con 2 PCs)* |
| **Idioma inglés y publicación** | App bilingüe (EN por defecto / ES en guía y ajustes), docs GitHub en inglés, `0.12.7` | ✅ Hecho *(lista para publicar)* |
| **Versión 1.0** | Todo probado en uso real y estable | ⏳ Meta final |

---

## Qué funciona hoy en `0.12.7`

### Lo principal (voz y llamadas)
- Llamadas directas entre PCs sin servidores propios, cifradas de extremo a extremo.
- Grupos de varias personas y salas rápidas con enlace `walkie://` (tú apruebas quién entra).
- Cancelación de eco, reducción de ruido, igualar volúmenes suave, ganancia de micro y volumen por persona.
- **Pulsar para hablar** (manteniendo o por pulsación) con atajos que no le roban la tecla al juego.
- **Oírte hablar** (sidetone) sin pasar por la red.
- **Llamada en espera**, **Solo** por persona, aviso de segunda llamada entrante y **No molestar**.
- Reconexión automática si se corta la red y cambio automático al desenchufar/enchufar auriculares.

### Pantalla, cámara, audio del PC y chat
- Compartir **monitor, ventana o región** con opciones de resolución, FPS y calidad.
- **Ampliar** y **pantalla completa** en los vídeos que recibes (con `Esc` o doble clic para salir).
- **Cámara / webcam** con recuperación y avisos claros si no hay cámara o está ocupada.
- **Audio del escritorio** separado de la voz, evitando eco de las voces de la llamada.
- Chat de la sesión con **imágenes y archivos de hasta 1 GB**: puedes aceptar, elegir dónde guardar o rechazar; tarjetas para **Ver**, **Abrir** o **Guardar como…**.

### Comodidad y sistema
- **Overlay** sobre el juego (esquina, opacidad, tamaño, monitor y auto-ocultar).
- **Bandeja del sistema** con icono dinámico y menú rápido.
- **Modo juego**, **Siempre encima** y **Modo compacto**.
- **Presets de audio** (Juego, Charla, Noche y los tuyos), **buscador de ajustes** y **guía inicial**.
- **Modo Debug** bajo demanda (apagado = 0 consumo) con informe exportable.
- **Actualización automática firmada** con aviso claro antes de reiniciar.

---

## Qué se está mejorando ahora mismo
1. **Rediseño visual completo de la interfaz:**
   - Cabecera y menú lateral mucho más limpios y proporcionados, con el logo grande y nítido.
   - **Pantalla de llamada despejada:** barra inferior única con los controles esenciales y menú **«Más»** para las opciones secundarias.
   - **Tarjetas de participantes alineadas:** sin botones que se descuadren ni textos que se salgan; menú **«⋯»** para las acciones de anfitrión o añadir amigo.
2. **Optimización de RAM, CPU y velocidad (recién hecha):**
   - Eliminadas copias gigantes repetidas de vídeo (en pantalla 1080p se estaban copiando decenas de megas por segundo innecesariamente).
   - Al colgar o dejar de compartir pantalla, la app **devuelve la memoria a Windows al momento**.
   - Captura de pantalla, conversión de color y pintado en pantalla mucho más rápidos y ligeros en portátiles.
   - Menos despertares del procesador en reposo y arranque todavía más rápido.
3. **Red, retardo y calidad al límite (recién hecho):**
   - La voz arranca directamente en **10 ms** de margen (antes 20 ms), vuelve antes a 10 ms tras un microcorte y sube calidad de Opus de 48 a **64 kbps**.
   - Conexión más agresiva para mantener ruta directa entre PCs, búfers UDP más holgados para ráfagas de vídeo 1080p/60 fps y ping cada 1 s.
   - Vídeo más nítido (hasta **12 Mbps**) y más inmediato: keyframes en ráfagas el doble de rápidas, cola de decodificación máxima de **2 frames** (sin retardo acumulado) y actualización hasta **60 fps**.
4. **Validación automática:** lanzar el nuevo flujo **`qa`** en GitHub Actions para ver las capturas reales y las nuevas cifras de arranque, RAM y CPU.

---

## Qué queda antes de poder publicar (1.0)
- [ ] Revisar las capturas y el informe del flujo **`qa`** tras el rediseño de interfaz.
- [ ] Una pasada real rápida en tu sobremesa y portátil (cámara, auriculares, pantalla/vídeo y actualización automática).
- [ ] Ajustes finos de velocidad, RAM y CPU donde el informe lo marque.
- [ ] Traducción al inglés, `README` final y revisión de licencias para hacer el repositorio público.
- [ ] Lanzamiento estable **WalkieRust 1.0**.

---

## Qué no se va a meter (para mantener la app ligera)
- Reacciones, perfiles complejos de audio, contraseñas de sala extra, herramientas ajenas a hablar/compartir, ni arranque automático con Windows.
- Todo lo pesado (vídeo, eco, ruido, modo Debug) se mantiene con **coste cero cuando está apagado**.

---

## Últimas versiones (resumen rápido)
- **`0.12.7` (actual):** app **bilingüe** (**inglés por defecto**, cambio a **español** en el paso 1 de la guía inicial o en **Ajustes**), documentación pública completa de GitHub en inglés (`README`, `CONTRIBUTING`, `SECURITY`, `CHANGELOG`, `LICENSE`, plantillas de Issues/PRs) y `.gitignore` limpio.
- **`0.12.6-beta1`:** arreglos del reporte de pruebas (vídeo, cámara, pantalla completa, archivos hasta 1 GB con aceptar/guardar, auriculares, eco de escritorio, actualización visible), segunda tanda de fallos, QA automatizado, **rediseño visual CABINA v2**, optimización fuerte de RAM/CPU y ajuste de latencia/calidad (10 ms, Opus 64 kbps, vídeo hasta 12 Mbps).
- **`0.12.2–0.12.5`:** vídeo H.264 por Media Foundation, mejoras de estabilidad y pruebas reales.
- **`0.12.0–0.12.1`:** soporte de cámara en Windows y control de capturas desconectadas.
- **`0.11.0`:** pantalla, cámara, audio del escritorio, sidetone y Modo Debug.
- **`0.10.0`:** pulido de calidad, auditoría y caza de fallos, presets, overlay configurable, bandeja y guía inicial.
- **`0.9.0` y anteriores:** motor de voz Opus, eco/ruido, salas `walkie://`, chat y archivos P2P, últimas llamadas.
