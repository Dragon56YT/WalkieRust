# WalkieRust (v.Dev): instrucciones para cualquier IA

## PRIORIDAD ABSOLUTA (manda sobre todo lo demás)
1. Latencia mínima y sin cortes. 2. Consumo mínimo. Ninguna función se acepta si los empeora sin que Alejandro lo apruebe.
- Objetivo: menos de 40 ms añadidos por la app (boca a oído, sin contar la red). Medirlo, no suponerlo.
- Escrito en src/jitter.rs (comprobar): buffer adaptativo, deriva, MMCSS, envío aparte. Protocolo de audio: [0, seq u32, 240 bytes PCM].
- Pendiente antes de la fase 3: búfers WASAPI de baja latencia (IAudioClient3), hilo de audio con prioridad MMCSS, buffer circular sin bloqueos ni reservas de memoria, jitter buffer adaptativo (sustituye el tope fijo de 80 ms, que puede acumular retraso), corrección de deriva de reloj, audio fuera del bucle general de Tokio.
- Cada filtro (ruido, eco) debe medir su coste y poder apagarse.

## Reglas (leer antes de tocar nada)
1. Lee este archivo, PROGRESO.md y el código.
2. El usuario (Alejandro) no instala compiladores: todo se compila en GitHub Actions y él descarga el .exe. Habla en español.
3. Haz una tarea cada vez. No avances de fase hasta que la anterior compile. Antes de la fase 3 es obligatoria una prueba real con un amigo (decisión de Alejandro).
4. No digas que algo funciona si no se ha compilado o probado.
5. Al terminar, actualiza PROGRESO.md (casillas, barra, historial con fecha y modelo). Marca [x] solo lo comprobado.
6. No cambies decisiones de este plan sin preguntarle.

## Producto
App de llamadas de voz para jugar. Solo Windows por ahora (quizá móvil o web después). Consumo mínimo y latencia baja. P2P, sin servidor propio ni pagos. Se abre solo cuando él quiere. 2-4 personas normalmente, máximo 10. Algún amigo usa altavoces.

## Técnica
- Rust estable. Red: iroh 1.x (QUIC, preset N0, repetidores públicos sin garantías). Audio: cpal (WASAPI).
- Interfaz: Slint (revisar su licencia gratuita). Sin Electron ni webview.
- Separar en módulos: net, audio, friends, call, chat, ui. La lógica no depende de la interfaz (para portar a móvil).
- Nada de bloquear ni reservar memoria de más dentro de los callbacks de audio (el código de fase 1 aún lo hace; corregir en fase 2 con un buffer circular).
- Objetivos (medir, no suponer): CPU < 2 % en llamada de 4, RAM < 80 MB.

## Fase 1: voz entre dos PCs (hecha, falta probar)
PCM 16 bit mono 24 kHz, datagramas de 5 ms, byte 0 = tipo (0 audio, 1 ping, 2 pong). Buffer de recepción máx. 80 ms. Código de sesión aleatorio en cada arranque. Sin control de acceso: quien tenga el código puede llamar.
Hecho cuando: compila, se oyen en redes distintas y se anota el ping.

## Fase 2: amigos y grupos
Hecho en consola (v0.2.0-dev): identidad, amigos, llamadas en malla. Falta: Opus y jitter buffer (sigue en PCM 24 kHz) y avisos claros de rechazo.
- **Opus**: crate `opus`, 48 kHz mono, tramas de 10 ms, ~48 kbps, FEC activado. Cabecera con número de secuencia. Jitter buffer adaptativo (20-80 ms) que reordena y disimula pérdidas.
- **Identidad**: guardar la SecretKey de iroh en %APPDATA%\WalkieRust. El código de amigo es el EndpointId. Nunca mostrar ni subir la clave secreta.
- **Amigos**: JSON local (nombre, id, volumen). Añadir, renombrar, borrar. Rechazar conexiones de ids que no estén en la lista.
- **Llamadas**: mensajes de control por un stream QUIC fiable (invitar, aceptar, rechazar, colgar, lista de participantes). Malla completa: cada participante conecta con todos. Selección múltiple en la lista y botón Llamar. Si un invitado no conoce a otro, el anfitrión envía los ids y solo se aceptan durante esa llamada.
- Solo se reciben llamadas con la app abierta (puede estar en la bandeja).

## Fase 3: audio y controles
Cadena del micro, en este orden: captura 48 kHz > cancelación de eco > supresión de ruido > ganancia > puerta de voz o pulsar > Opus.
- **Eco**: AEC3 de WebRTC (crate `webrtc-audio-processing`; comprobar primero que compila en Windows, si no, proponer alternativa). Referencia = la mezcla que sale por los altavoces. Interruptor para desactivarlo.
- **Ruido**: crate `nnnoiseless` (tramas de 480 muestras). Interruptor.
- **Modos de micro**: abierto, por voz (umbral ajustable, 200 ms de cola), pulsar para hablar.
- **Atajos**: globales, que funcionen con el juego delante (crate `global-hotkey`; pulsar para hablar necesita detectar al soltar). Silenciar micro y silenciar todo. Configurables.
- **Volumen**: micro 0-200 %, cada amigo 0-200 %, con limitador en la mezcla.
- Selector de micro y salida; si se desconecta uno, pasar al predeterminado.
- Ping y aviso de conexión directa o por repetidor, por persona.

## Fase 4: diseño y chat
- Estilo walkie-talkie moderno: fondo grafito #1C1D20, paneles #26282C, texto #EDEDED, un solo acento naranja #FF7A1A. Botones grandes, anillo naranja en quien habla, sin neón.
- Pantallas: amigos (con botón Llamar), llamada (participantes, volumen, ping, silenciar, colgar, chat) y ajustes.
- Minimizar a la bandeja. No redibujar si nada cambia.
- **Chat**: solo texto por stream fiable, máx. 2000 caracteres, botón de copiar, solo en memoria; se borra al colgar.

## 2.0 (no empezar aún)
Efectos de sonido, música que se atenúa al hablar, moduladores de voz y atajos, mezclados en la propia llamada (sin micro virtual). La fuente de música online se decide con Alejandro, respetando las condiciones de cada plataforma.

## Quién hace qué
Orientativo, por dificultad; no son pruebas comparativas.

| Tarea | Modelo recomendado |
|---|---|
| Opus, jitter buffer, eco, protocolo de grupo | Claude; si no hay mensajes, GLM 5.3 en pasos pequeños |
| Amigos, ajustes, atajos, volumen, ping, chat | GLM 5.3 o Claude |
| Interfaz en Slint | GLM 5.3, Claude o Gemini |
| Errores de compilación | Cualquiera, con el log completo |
| Revisar cada fase antes de cerrarla | Claude, si es posible |

Gemini (Helium): empezar por tareas pequeñas y aisladas y revisar el resultado.

## Ampliación de funciones (pedida por Alejandro)
Todas respetan la PRIORIDAD ABSOLUTA.

**Fase 2 (llamadas fiables)**
- Reconexión automática si se corta, durante 30 s, sin volver a llamar.
- Invitar a alguien con la llamada en curso.
- Aviso claro si el otro tiene una versión incompatible, rechaza, está ocupado o no contesta.

**Fase 3 (audio y pruebas)**
- Prueba de micro (oírse a uno mismo) y medidor de nivel.
- Aviso "estás silenciado" si habla con el micro apagado.
- Ensordecer (silenciar todo) con atajo.
- Botón "Guardar informe": versión, dispositivos, ping, búfer y cortes en un .txt para pasarlo a una IA. Sin claves ni IPs.

**Fase 4 (comodidad)**
- Grupos guardados: llamar a "squad" con un clic.
- Estado de amigos: conectado, en llamada, no molestar (solo consulta directa, sin servidor propio).
- Tono de llamada y sonidos de entrar/salir, con volumen propio.
- En el chat, detectar códigos de sala y copiarlos con un clic.
- Indicador de calidad y de conexión directa o por repetidor.

**Fase 5 (extras de juego)**
- Overlay pequeño con quién habla (medir su efecto en FPS; apagado por defecto).
- Susurro: hablar solo a una persona manteniendo una tecla.
- Volumen y silencio recordados por amigo.
- Color de acento a elegir.
