<div align="center">

<img src="assets/icon.png" alt="WalkieRust" width="128"/>

# WalkieRust

**Llamadas de voz P2P en Rust para jugar: RAM de calculadora, latencia de radio.**

</div>

WalkieRust nace porque las apps de voz habituales consumen demasiada RAM y añaden demasiada latencia. Todo aquí se juzga por dos objetivos irrenunciables:

1. **RAM mínima** — sensación de calculadora abierta: ~6 MB minimizada en Windows, 0 impacto en el FPS del juego.
2. **Latencia mínima** — Opus 48 kHz mono 10 ms directo P2P con `iroh` (cifrado extremo a extremo, sin servidor propio).

## Descarga

- **Windows:** descarga el `.exe` desde [GitHub Releases](../../releases) (no necesita cuenta ni instalación: doble clic y listo).
- **Las versiones se publican a mano** desde GitHub → pestaña **Actions** → flujo **release** → **Run workflow**: la versión se lee sola de `Cargo.toml`, eliges versión estable o pre-release, escribes las notas y el flujo crea la etiqueta `v…` y la Release con el `.exe` adjunto.
- Al abrirlo por primera vez se genera tu **identidad** local; comparte tu **código de amigo** o un enlace `walkie://` para jugar.
- Los enlaces `walkie://…` abren WalkieRust con un clic (el protocolo se registra solo al arrancar).

## Lo que hace

- Llamadas 1:1 y salas con código corto (`walkie://…`), malla P2P con amigos o invitados.
- **Volver a la última llamada con un clic** (chips de últimas llamadas) y llamada directa a un contacto o grupo guardado (**editable**: renombrar y cambiar miembros).
- **Igualar volúmenes entre personas** de forma suave y automática: cada voz se acerca al mismo nivel **sin amplificar el ruido de fondo** (desactivable).
- **Ves quién está en llamada** (chips «EN LLAMADA»), cuándo hablaste con cada amigo, tus favoritos fijados arriba y **sonda «¿quién está?»** para ver quién tiene la app abierta (con su latencia) antes de llamar.
- **Clic derecho en cada amigo**: llamar, copiar su código, renombrar, favorito o eliminar; doble clic = llamar.
- **Llamada en espera** (pausa micro y oído sin colgar) y **aviso de segunda llamada** mientras estás en otra: contestar, rechazar o seguir.
- **Escucha SOLO a una persona** (el resto baja solo) y **volumen por rueda del ratón** sobre su fila.
- **Cambiar micro o auriculares en mitad de la llamada** sin salir (botón AUDIO).
- **Modo juego** (siempre encima + overlay + compacto + avisos fuera) y **presets de audio** (Juego/Charla/Noche + los tuyos guardados).
- **Overlay configurable:** esquina, opacidad, tamaño, monitor y auto-ocultar; **bandeja con icono dinámico** y contestar/rechazar desde el menú del icono.
- **Guía de primera vez** (nombre → micro → tu código) y **buscador de ajustes** por palabras.
- **Compartir pantalla** (monitor, ventana o patrón de prueba) con resolución/FPS/calidad a elegir y tu propia ventana excluida de la captura; **audio del escritorio** por WASAPI con volumen y silencio propios; **cámara** (canal completo; la enumeración de dispositivos llega en la siguiente beta).
- **Oírte hablar (Sidetone):** tu voz vuelve a tus oídos en local, sin pasar por la red, con volumen propio.
- **Modo Debug** (Ajustes → Avanzado → Diagnóstico): panel en vivo de CPU/RAM/red/audio/vídeo, resumen de calidad al colgar e informe `.txt` exportable. Apagado por defecto: coste cero.
- Chat con imágenes y archivos P2P (BLAKE3, prioridad de red por debajo de la voz).
- Supresión de ruido, cancelación de eco, ganancia por micro, umbral de voz o **PTT por mantener o por pulsación**, con atajos que **no roban teclas al juego** y liberación de seguridad si se pierde la tecla.
- Overlay sobre el juego, bandeja del sistema (~1 MB), modo compacto, ventana y tamaño recordados, y copias de seguridad de tu cuenta.
- Medido en llamada real de 4: CPU < 2 %, minimizada `0 %`, ping directo ~4–6 ms.

## Autor

Creado por **Dragon56YT**. Icono y estética «CABINA Estudio» incluidos.

## Licencia

Consulta el archivo [LICENSE](LICENSE).

- **Créditos obligatorios a Dragon56YT** en cualquier uso, modificación, distribución o fork.
- **Uso no comercial:** prohibido monetizar o usar comercialmente sin permiso expreso y por escrito de **Dragon56YT**.
- **Sin retirada de créditos ni suplantación:** nadie puede quitar o reemplazar la atribución a **Dragon56YT** alegando ser el autor.
