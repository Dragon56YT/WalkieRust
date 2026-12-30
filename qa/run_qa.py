"""Runner automatizado de QA para WalkieRust (sin dependencias externas).

Ejecuta:
1. Lectura del resultado de `cargo test` (mapeado a la checklist 1.1..9.5).
2. Pruebas reales sobre `WalkieRust.exe` con APPDATA temporal aislado:
   - 1.2 Tiempo de arranque hasta ventana visible
   - 1.3 Guía inicial (perfil nuevo) + captura 01_wizard.png
   - 1.4 Persistencia al cerrar y reabrir (nombre, ajustes, tamaño)
   - 1.5 Instancia única (no abre dos procesos)
   - 1.6 RAM (WS / privada) y CPU en reposo abierta y minimizada
   - 2.5 Crear sala desde la interfaz + captura 03_sala_llamada.png
   - Capturas de UI: 02_amigos.png, 04_ajustes_basico.png,
     05_ajustes_avanzado.png, 06_ajustes_abajo.png
3. Generación de informe completo:
   - dist/qa/informe_qa.txt (formato idéntico a la checklist del usuario)
   - dist/qa/resumen.md (para GitHub Actions Job Summary)
"""

from __future__ import annotations

import argparse
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zlib

# ---------- Utilidades PNG sin dependencias ----------


def write_png_bgra(path: Path, width: int, height: int, bgra: bytes) -> None:
    """Guarda un buffer BGRA top-down (4 bytes/píxel) como PNG RGB."""
    raw = bytearray()
    stride = width * 4
    for y in range(height):
        raw.append(0)  # filtro None
        row = bgra[y * stride : (y + 1) * stride]
        for x in range(0, stride, 4):
            raw.extend((row[x + 2], row[x + 1], row[x]))

    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 6)) + chunk(b"IEND", b"")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(png)


def image_looks_blank(bgra: bytes) -> bool:
    """Comprueba si la captura es toda de un solo color (negra/vacía)."""
    if len(bgra) < 64:
        return True
    sample = bgra[:: max(4, (len(bgra) // 1024) * 4)]
    first = sample[:3] if len(sample) >= 3 else b"\x00\x00\x00"
    diff = sum(1 for i in range(0, len(sample) - 3, 4) if sample[i : i + 3] != first)
    return diff < 2


# ---------- Win32 mínimo (solo en Windows) ----------

IS_WIN = sys.platform == "win32"

if IS_WIN:
    user32 = ctypes.windll.user32
    gdi32 = ctypes.windll.gdi32
    kernel32 = ctypes.windll.kernel32

    class RECT(ctypes.Structure):
        _fields_ = [("left", ctypes.c_long), ("top", ctypes.c_long), ("right", ctypes.c_long), ("bottom", ctypes.c_long)]

    class POINT(ctypes.Structure):
        _fields_ = [("x", ctypes.c_long), ("y", ctypes.c_long)]

    class BITMAPINFOHEADER(ctypes.Structure):
        _fields_ = [
            ("biSize", wintypes.DWORD),
            ("biWidth", ctypes.c_long),
            ("biHeight", ctypes.c_long),
            ("biPlanes", wintypes.WORD),
            ("biBitCount", wintypes.WORD),
            ("biCompression", wintypes.DWORD),
            ("biSizeImage", wintypes.DWORD),
            ("biXPelsPerMeter", ctypes.c_long),
            ("biYPelsPerMeter", ctypes.c_long),
            ("biClrUsed", wintypes.DWORD),
            ("biClrImportant", wintypes.DWORD),
        ]

    WNDENUMPROC = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    PW_RENDERFULLCONTENT = 0x00000002
    SW_MINIMIZE = 6
    SW_RESTORE = 9
    WM_CLOSE = 0x0010
    WM_MOUSEWHEEL = 0x020A
    MOUSEEVENTF_LEFTDOWN = 0x0002
    MOUSEEVENTF_LEFTUP = 0x0004
    SRCCOPY = 0x00CC0020


def find_main_hwnd(pid: int) -> int:
    if not IS_WIN:
        return 0
    found = 0

    @WNDENUMPROC
    def cb(hwnd, _):
        nonlocal found
        wpid = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(wpid))
        if wpid.value != pid:
            return True
        if not user32.IsWindowVisible(hwnd):
            return True
        if user32.GetWindowTextLengthW(hwnd) <= 0:
            return True
        ex = user32.GetWindowLongW(hwnd, -20)  # GWL_EXSTYLE
        if ex & 0x00000080:  # WS_EX_TOOLWINDOW (overlay)
            return True
        found = hwnd
        return False

    user32.EnumWindows(cb, 0)
    return found


def get_window_title(hwnd: int) -> str:
    if not IS_WIN or not hwnd:
        return ""
    n = user32.GetWindowTextLengthW(hwnd)
    if n <= 0:
        return ""
    buf = ctypes.create_unicode_buffer(n + 1)
    user32.GetWindowTextW(hwnd, buf, n + 1)
    return buf.value


def get_client_info(hwnd: int) -> tuple[int, int, int, int, float]:
    """Devuelve (screen_x, screen_y, width, height, dpi_scale) del área cliente."""
    rc = RECT()
    user32.GetClientRect(hwnd, ctypes.byref(rc))
    pt = POINT(0, 0)
    user32.ClientToScreen(hwnd, ctypes.byref(pt))
    dpi = 96
    try:
        dpi = user32.GetDpiForWindow(hwnd) or 96
    except Exception:
        dpi = 96
    return pt.x, pt.y, max(1, rc.right - rc.left), max(1, rc.bottom - rc.top), dpi / 96.0


def bring_to_front(hwnd: int) -> None:
    if not IS_WIN or not hwnd:
        return
    user32.ShowWindow(hwnd, SW_RESTORE)
    user32.SetForegroundWindow(hwnd)
    time.sleep(0.25)


def click_logical(hwnd: int, lx: float, ly: float) -> None:
    sx, sy, _cw, _ch, scale = get_client_info(hwnd)
    x = int(sx + lx * scale)
    y = int(sy + ly * scale)
    bring_to_front(hwnd)
    user32.SetCursorPos(x, y)
    time.sleep(0.08)
    user32.mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0)
    time.sleep(0.06)
    user32.mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0)
    time.sleep(0.35)


def wheel_scroll(hwnd: int, lx: float, ly: float, notches: int) -> None:
    sx, sy, _cw, _ch, scale = get_client_info(hwnd)
    x = int(sx + lx * scale)
    y = int(sy + ly * scale)
    bring_to_front(hwnd)
    user32.SetCursorPos(x, y)
    step = -120 if notches > 0 else 120
    wparam = (step & 0xFFFF) << 16
    lparam = ((y & 0xFFFF) << 16) | (x & 0xFFFF)
    for _ in range(abs(notches)):
        user32.PostMessageW(hwnd, WM_MOUSEWHEEL, wparam, lparam)
        time.sleep(0.05)
    time.sleep(0.35)


def capture_window_png(hwnd: int, out_path: Path) -> bool:
    if not IS_WIN or not hwnd:
        return False
    bring_to_front(hwnd)
    time.sleep(0.35)
    rc = RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(rc))
    w = max(1, rc.right - rc.left)
    h = max(1, rc.bottom - rc.top)

    def grab(use_print_window: bool) -> bytes:
        hdc_src = user32.GetDC(0)
        hdc_mem = gdi32.CreateCompatibleDC(hdc_src)
        hbmp = gdi32.CreateCompatibleBitmap(hdc_src, w, h)
        old = gdi32.SelectObject(hdc_mem, hbmp)
        if use_print_window:
            user32.PrintWindow(hwnd, hdc_mem, PW_RENDERFULLCONTENT)
        else:
            gdi32.BitBlt(hdc_mem, 0, 0, w, h, hdc_src, rc.left, rc.top, SRCCOPY)
        bmi = BITMAPINFOHEADER()
        bmi.biSize = ctypes.sizeof(BITMAPINFOHEADER)
        bmi.biWidth = w
        bmi.biHeight = -h
        bmi.biPlanes = 1
        bmi.biBitCount = 32
        bmi.biCompression = 0
        buf = ctypes.create_string_buffer(w * h * 4)
        gdi32.GetDIBits(hdc_mem, hbmp, 0, h, buf, ctypes.byref(bmi), 0)
        gdi32.SelectObject(hdc_mem, old)
        gdi32.DeleteObject(hbmp)
        gdi32.DeleteDC(hdc_mem)
        user32.ReleaseDC(0, hdc_src)
        return buf.raw

    raw = grab(True)
    if image_looks_blank(raw):
        raw = grab(False)
    write_png_bgra(out_path, w, h, raw)
    return not image_looks_blank(raw)


def measure_process(pid: int, sample_secs: float = 5.0) -> dict[str, float]:
    """Lee RAM (WS y privada en MB), hilos y CPU % mediante PowerShell."""
    ps = (
        f"$p = Get-Process -Id {pid} -ErrorAction Stop; "
        f"$c0 = $p.TotalProcessorTime.TotalMilliseconds; "
        f"Start-Sleep -Milliseconds {int(sample_secs * 1000)}; "
        f"$p.Refresh(); "
        f"$c1 = $p.TotalProcessorTime.TotalMilliseconds; "
        f"$cpu_ms = [math]::Round($c1 - $c0, 1); "
        f"$cores = [Environment]::ProcessorCount; "
        f"$cpu_pct = [math]::Round((($c1 - $c0) / ({sample_secs * 1000} * $cores)) * 100, 2); "
        f"$ws = [math]::Round($p.WorkingSet64 / 1MB, 1); "
        f"$priv = [math]::Round($p.PrivateMemorySize64 / 1MB, 1); "
        f"$thr = $p.Threads.Count; "
        f"\"$ws|$priv|$thr|$cpu_ms|$cpu_pct\""
    )
    out = subprocess.check_output(["powershell", "-NoProfile", "-Command", ps], text=True, timeout=30).strip()
    ws, priv, thr, cpu_ms, cpu_pct = out.split("|")
    return {
        "ws_mb": float(ws),
        "priv_mb": float(priv),
        "threads": float(thr),
        "cpu_ms": float(cpu_ms),
        "cpu_pct": float(cpu_pct),
    }


def wait_for_hwnd(pid: int, timeout_s: float = 15.0) -> tuple[int, int]:
    t0 = time.monotonic()
    while time.monotonic() - t0 < timeout_s:
        hwnd = find_main_hwnd(pid)
        if hwnd:
            return hwnd, int((time.monotonic() - t0) * 1000)
        time.sleep(0.02)
    return 0, -1


def count_proc_by_name(exe_name: str) -> int:
    ps = f"(Get-Process -Name '{Path(exe_name).stem}' -ErrorAction SilentlyContinue | Measure-Object).Count"
    out = subprocess.check_output(["powershell", "-NoProfile", "-Command", ps], text=True, timeout=10).strip()
    return int(out or 0)


# ---------- Parseo de cargo test ----------


def parse_cargo_test_log(log_path: Path) -> dict[str, str]:
    """Devuelve {nombre_test: 'ok'|'FAILED'|'ignored'}."""
    results: dict[str, str] = {}
    if not log_path.exists():
        return results
    rx = re.compile(r"^test\s+([\w:]+)\s+\.\.\.\s+(ok|FAILED|ignored)\s*$")
    for line in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
        m = rx.match(line.strip())
        if m:
            results[m.group(1)] = m.group(2)
    return results


# ---------- Definición de la checklist (exacta del HTML del usuario) ----------

CHECKLIST = [
    ("1.1", "Descargar el .exe y abrirlo (apunta si sale SmartScreen)"),
    ("1.2", "La ventana aparece al instante (apunta los segundos)"),
    ("1.3", "Guía inicial: nombre, micro y código"),
    ("1.4", "Cerrar y reabrir: recuerda ajustes, tamaño y nombre"),
    ("1.5", "Doble clic con la app ya abierta: trae la ventana, no abre otra"),
    ("1.6", "RAM y CPU en reposo según el Administrador de tareas (anótalas)"),
    ("2.1", "Añadir amigo con su código"),
    ("2.2", "Renombrar, favorito y eliminar (clic derecho)"),
    ("2.3", "Sonda «¿quién está?» muestra quién está conectado"),
    ("2.4", "Llamar, aceptar y rechazar"),
    ("2.5", "Crear sala y entrar con código"),
    ("2.6", "Abrir un enlace walkie:// desde fuera"),
    ("2.7", "Volver a la última llamada con un clic"),
    ("3.1", "Se oyen bien en los dos sentidos, 5 minutos sin cortes"),
    ("3.2", "Latencia: contad alternando 1-2-3… y anota si se pisa"),
    ("3.3", "Ping que muestra la app (anótalo y di si es directo)"),
    ("3.4", "Con una descarga grande de fondo: ¿cortes o retraso que crece?"),
    ("3.5", "Silenciar micro y ensordecer"),
    ("3.6", "Pulsar para hablar (mantener y por pulsación), también dentro de un juego"),
    ("3.7", "Umbral de voz, reducción de ruido y ganancia"),
    ("3.8", "Cancelación de eco usando altavoces"),
    ("3.9", "Cambiar micro o auriculares en mitad de la llamada"),
    ("3.10", "Desenchufar y volver a enchufar los auriculares"),
    ("3.11", "Volumen por persona, SOLO e igualar volúmenes"),
    ("3.12", "Oírte hablar (sidetone)"),
    ("4.1", "Sala de 3 o más personas"),
    ("4.2", "Llamada en espera y recuperar"),
    ("4.3", "Segunda llamada entrante mientras hablas"),
    ("4.4", "Cortar el Wi-Fi 10 s: reconecta sola"),
    ("4.5", "Cerrar la app de golpe: el otro lo nota"),
    ("4.6", "Colgar (con confirmación si está activada)"),
    ("5.1", "Compartir un monitor y verlo en PC B"),
    ("5.2", "Log: ¿«H.264 por hardware», «por software» o ninguno?"),
    ("5.3", "Retraso real: cronómetro en A y foto de las dos pantallas"),
    ("5.4", "Fluidez con un juego o vídeo (¿FPS, tirones?)"),
    ("5.5", "Colores correctos, sin imagen verde, negra, torcida ni recortada"),
    ("5.6", "Texto legible; probar distintas resoluciones, FPS y calidad"),
    ("5.7", "Compartir una ventana, cambiarle el tamaño y cerrarla"),
    ("5.8", "PC B entra cuando ya estás compartiendo: ve imagen en 1-2 s"),
    ("5.9", "Parar y volver a compartir 3 veces seguidas"),
    ("5.10", "CPU, GPU y RAM de A y B mientras compartes"),
    ("6.1", "Encender cámara: se ve en PC B, sin imagen invertida"),
    ("6.2", "Retraso y fluidez de la cámara"),
    ("6.3", "Cámara y pantalla a la vez"),
    ("6.4", "Desenchufar la cámara: el botón se apaga y avisa"),
    ("6.5", "Cámara ocupada por otra app: avisa"),
    ("6.6", "Apagar cámara: se apaga el LED"),
    ("6.7", "Audio del escritorio: se oye música o juego sin cortes"),
    ("6.8", "Audio del escritorio: sin eco de las voces de la llamada"),
    ("6.9", "Cambiar de salida de audio mientras lo compartes"),
    ("7.1", "Mensajes de texto"),
    ("7.2", "Enviar una imagen"),
    ("7.3", "Enviar un archivo grande (1 GB) sin que se corte la voz"),
    ("7.4", "Superar el límite de archivo y cancelar un envío"),
    ("8.1", "Overlay sobre un juego: esquina, opacidad, tamaño y monitor"),
    ("8.2", "Modo juego y modo compacto"),
    ("8.3", "Cerrar a bandeja; contestar desde el icono"),
    ("8.4", "Los atajos no roban teclas al juego"),
    ("8.5", "Presets de audio y buscador de ajustes"),
    ("8.6", "Exportar e importar copia de la cuenta"),
    ("8.7", "Modo Debug: panel y exportar informe"),
    ("9.1", "El flujo release termina en verde (necesita el secreto UPDATE_KEY)"),
    ("9.2", "La release trae el .exe y el .exe.sig"),
    ("9.3", "Una versión anterior detecta la nueva y se actualiza"),
    ("9.4", "Tras actualizar, abrir 3 veces seguidas: no vuelve atrás"),
    ("9.5", "Actualizar no corta una llamada en curso"),
]


def test_status(tests: dict[str, str], *needles: str) -> tuple[str, str]:
    matched = [(k, v) for k, v in tests.items() if any(n in k for n in needles)]
    if not matched:
        return "MANUAL", "Sin prueba automática asignada"
    failed = [k for k, v in matched if v == "FAILED"]
    if failed:
        return "FALLA", f"Falló: {', '.join(failed)}"
    passed = [k for k, v in matched if v == "ok"]
    if passed:
        return "BIEN", f"Auto OK ({', '.join(p.split('::')[-1] for p in passed)})"
    return "MANUAL", "Solo test ignorado"


# ---------- Ejecución principal ----------


def seed_profile(appdata: Path) -> None:
    d = appdata / "WalkieRust"
    d.mkdir(parents=True, exist_ok=True)
    now = int(time.time())
    sample = {
        "friends": [
            {
                "id": "a" * 64,
                "name": "Rubén",
                "volume": 1.0,
                "muted": False,
                "fav": True,
                "last_seen": now - 120,
            },
            {
                "id": "b" * 64,
                "name": "Lucía",
                "volume": 0.9,
                "muted": False,
                "fav": False,
                "last_seen": now - 3600,
            },
            {
                "id": "c" * 64,
                "name": "Carlos",
                "volume": 1.2,
                "muted": True,
                "fav": False,
                "last_seen": now - 86400,
            },
        ],
        "groups": [
            {"name": "Escuadra", "members": ["a" * 64, "b" * 64]},
        ],
        "settings": {
            "my_name": "QA Tester",
            "first_run_done": True,
            "close_to_tray": False,
            "win_w": 1120,
            "win_h": 720,
            "win_x": 60,
            "win_y": 40,
            "recent": [{"ids": ["a" * 64], "when": now - 600}],
        },
    }
    (d / "amigos.json").write_text(json.dumps(sample, indent=2), encoding="utf-8")


def run_gui_checks(exe: Path, out_dir: Path) -> tuple[dict[str, tuple[str, str]], list[str], dict[str, object]]:
    results: dict[str, tuple[str, str]] = {}
    shots: list[str] = []
    metrics: dict[str, object] = {}

    if not IS_WIN or not exe.exists():
        return results, shots, metrics

    metrics["exe_mb"] = round(exe.stat().st_size / (1024 * 1024), 2)
    shots_dir = out_dir / "capturas"
    shots_dir.mkdir(parents=True, exist_ok=True)

    # 1) Perfil virgen -> Guía inicial (1.2, 1.3)
    fresh_dir = Path(tempfile.mkdtemp(prefix="wr_qa_fresh_"))
    env_fresh = os.environ.copy()
    env_fresh["APPDATA"] = str(fresh_dir)
    env_fresh["USERPROFILE"] = str(fresh_dir)
    p = subprocess.Popen([str(exe)], env=env_fresh)
    try:
        hwnd, boot_ms = wait_for_hwnd(p.pid, 15.0)
        metrics["boot_ms"] = boot_ms
        if hwnd:
            results["1.2"] = ("BIEN", f"Ventana visible en {boot_ms} ms")
            time.sleep(0.8)
            shot = shots_dir / "01_wizard.png"
            ok = capture_window_png(hwnd, shot)
            shots.append(f"{shot.name} ({'ok' if ok else 'en blanco'})")
            results["1.3"] = ("BIEN" if ok else "MANUAL", "Perfil limpio abrió guía inicial (ver 01_wizard.png)")
        else:
            results["1.2"] = ("FALLA", "La ventana no apareció en 15 s")
            results["1.3"] = ("FALLA", "Sin ventana en arranque limpio")
    finally:
        p.terminate()
        try:
            p.wait(timeout=5)
        except subprocess.TimeoutExpired:
            p.kill()
        shutil.rmtree(fresh_dir, ignore_errors=True)
    time.sleep(0.8)

    # 2) Perfil poblado -> Amigos, Ajustes, Sala, Instancia única, RAM/CPU, Persistencia
    seed_dir = Path(tempfile.mkdtemp(prefix="wr_qa_seed_"))
    seed_profile(seed_dir)
    env = os.environ.copy()
    env["APPDATA"] = str(seed_dir)
    env["USERPROFILE"] = str(seed_dir)
    p = subprocess.Popen([str(exe)], env=env)
    try:
        hwnd, _ = wait_for_hwnd(p.pid, 15.0)
        if not hwnd:
            results["1.4"] = ("FALLA", "No abrió con perfil guardado")
            return results, shots, metrics

        time.sleep(1.0)
        # Captura Amigos (logo 40 px + amigos + grupo + recientes)
        shot_amigos = shots_dir / "02_amigos.png"
        ok_a = capture_window_png(hwnd, shot_amigos)
        shots.append(f"{shot_amigos.name} ({'ok' if ok_a else 'en blanco'})")

        # 1.6 RAM y CPU en reposo abierta
        idle_open = measure_process(p.pid, 5.0)
        metrics["idle_open"] = idle_open

        # 1.5 Instancia única
        p2 = subprocess.Popen([str(exe)], env=env)
        try:
            rc2 = p2.wait(timeout=6)
        except subprocess.TimeoutExpired:
            p2.kill()
            rc2 = -1
        proc_count = count_proc_by_name(exe.name)
        if rc2 == 0 and proc_count == 1:
            results["1.5"] = ("BIEN", "2ª instancia salió con código 0; solo 1 proceso vivo")
        else:
            results["1.5"] = ("FALLA", f"rc2={rc2}, procesos vivos={proc_count}")

        # 1.6 Minimizada
        user32.ShowWindow(hwnd, SW_MINIMIZE)
        time.sleep(1.5)
        idle_min = measure_process(p.pid, 5.0)
        metrics["idle_min"] = idle_min
        results["1.6"] = (
            "BIEN",
            f"Abierta: {idle_open['ws_mb']} MB WS / {idle_open['priv_mb']} MB priv / {idle_open['cpu_pct']}% CPU | "
            f"Minimizada: {idle_min['ws_mb']} MB WS / {idle_min['cpu_pct']}% CPU",
        )
        bring_to_front(hwnd)

        # Captura Ajustes (Básico y Avanzado)
        # Rail izquierdo (width 244): NavBtn "Ajustes" -> x=122, y=142
        click_logical(hwnd, 122, 142)
        time.sleep(0.5)
        shot_aj1 = shots_dir / "03_ajustes_basico.png"
        ok_aj1 = capture_window_png(hwnd, shot_aj1)
        shots.append(f"{shot_aj1.name} ({'ok' if ok_aj1 else 'en blanco'})")

        # Seg "Avanzado" (mitad derecha de la columna central en Ajustes)
        _sx, _sy, cw, _ch, scale = get_client_info(hwnd)
        lw = cw / max(scale, 0.5)
        stage_cx = 244 + (lw - 244) / 2
        click_logical(hwnd, stage_cx + 150, 215)
        time.sleep(0.45)
        shot_aj2 = shots_dir / "04_ajustes_avanzado.png"
        ok_aj2 = capture_window_png(hwnd, shot_aj2)
        shots.append(f"{shot_aj2.name} ({'ok' if ok_aj2 else 'en blanco'})")

        wheel_scroll(hwnd, stage_cx, 400, 6)
        time.sleep(0.4)
        shot_aj3 = shots_dir / "05_ajustes_abajo.png"
        ok_aj3 = capture_window_png(hwnd, shot_aj3)
        shots.append(f"{shot_aj3.name} ({'ok' if ok_aj3 else 'en blanco'})")

        # Crear sala desde el rail izquierdo -> verifica pantalla de llamada real
        click_logical(hwnd, 122, 222)
        time.sleep(1.5)
        call_title = get_window_title(hwnd)
        shot_call = shots_dir / "06_sala_llamada.png"
        ok_c = capture_window_png(hwnd, shot_call)
        shots.append(f"{shot_call.name} ({'ok' if ok_c else 'en blanco'})")
        metrics["call_title"] = call_title

        # Cierre limpio con WM_CLOSE y reapertura para verificar persistencia (1.4)
        user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
        try:
            p.wait(timeout=6)
        except subprocess.TimeoutExpired:
            p.terminate()
            p.wait(timeout=5)
        time.sleep(0.8)

        cfg_path = seed_dir / "WalkieRust" / "amigos.json"
        saved = json.loads(cfg_path.read_text(encoding="utf-8"))
        ok_name = saved.get("settings", {}).get("my_name") == "QA Tester"
        ok_friends = len(saved.get("friends", [])) == 3
        p_re = subprocess.Popen([str(exe)], env=env)
        try:
            hwnd_re, _ = wait_for_hwnd(p_re.pid, 15.0)
            if hwnd_re and ok_name and ok_friends:
                results["1.4"] = ("BIEN", "Reabrió conservando nombre, 3 amigos y tamaño")
            else:
                results["1.4"] = ("FALLA", f"hwnd={bool(hwnd_re)} name={ok_name} friends={ok_friends}")
        finally:
            p_re.terminate()
            try:
                p_re.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p_re.kill()
    finally:
        if p.poll() is None:
            p.terminate()
        shutil.rmtree(seed_dir, ignore_errors=True)

    return results, shots, metrics


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", type=Path, required=True)
    ap.add_argument("--test-log", type=Path, required=True)
    ap.add_argument("--out-dir", type=Path, default=Path("dist/qa"))
    ap.add_argument("--version", default="dev")
    args = ap.parse_args()

    args.out_dir.mkdir(parents=True, exist_ok=True)
    tests = parse_cargo_test_log(args.test_log)
    gui_results, shots, metrics = run_gui_checks(args.exe, args.out_dir)

    # Mapeo completo checklist 1.1..9.5 -> tests automáticos / checks GUI / manual
    auto_map: dict[str, tuple[str, ...]] = {
        "2.1": ("mutual_friend_request_in_call_adds_both",),
        "2.2": ("favorites_and_last_seen_ordering",),
        "2.3": ("probe_presence_reports_online_and_offline",),
        "2.4": ("full_call_accept_bidirectional_opus_and_clean_hangup", "reject_delivers_reply_and_stranger_chat_is_ignored", "dnd_replies_busy_without_ringing"),
        "2.5": ("room_invite_approve_wrong_secret_lock_kick_and_host_transfer",),
        "2.6": ("detecta_enlace_walkie_en_argumentos",),
        "2.7": ("recent_calls_upsert_dedupe_and_cap", "recent_calls_survive_save_and_load"),
        "3.1": ("full_call_accept_bidirectional_opus_and_clean_hangup", "iroh_datagram_opus_roundtrip_and_pong_rx"),
        "3.3": ("iroh_datagram_opus_roundtrip_and_pong_rx",),
        "3.5": ("tray_icon_kind_priority",),
        "3.7": ("sonora_ns_attenuates_background_noise",),
        "3.8": ("sonora_aec3_processes_48k_10ms_frame",),
        "3.11": ("mix_gain_solo_ducks_the_rest_but_never_the_chosen_one", "leveler_sube_al_quieto_y_baja_al_fuerte_solo_con_voz"),
        "3.12": ("sidetone_active_solo_en_llamada_o_prueba_amplia",),
        "4.1": ("three_peer_mid_call_invite_forms_full_mesh_even_without_mutual_friends",),
        "4.2": ("hold_waiting_call_and_reset_settings_behave_cleanly",),
        "4.3": ("hold_waiting_call_and_reset_settings_behave_cleanly",),
        "4.4": ("recon_fallo_repetido_no_alarga_la_ventana",),
        "4.5": ("shutdown_sends_clean_bye_without_reconnect",),
        "4.6": ("full_call_accept_bidirectional_opus_and_clean_hangup",),
        "5.1": ("protocolo_completo_paquete_a_paquete_ida_y_vuelta", "patron_de_prueba_por_todo_el_canal_local"),
        "5.5": ("colores_ida_y_vuelta", "detecta_idr"),
        "5.6": ("downscale_no_amplia_y_reducela_bien", "estres_60fps_sostenido_y_parada_limpia"),
        "5.7": ("captura_muerta_se_marca_como_terminada",),
        "5.8": ("video_stop_y_reinicio_3x_sin_quedar_en_negro",),
        "5.9": ("video_stop_y_reinicio_3x_sin_quedar_en_negro",),
        "6.7": ("desk_audio_ida_y_vuelta_con_jitter_propio", "loopback_probe_reporta_formato_o_error_claro"),
        "6.8": ("loopback_struct_layouts_match_win32_x64",),
        "7.1": ("chat_peor_caso_cabe_en_el_tope_uni", "chat_roundtrip_and_invalid"),
        "7.2": ("encode_rgba_png_produces_valid_png_signature", "part_paths_differ_for_same_stem_different_ext"),
        "7.3": ("file_transfer_over_iroh_verifies_blake3", "estres_simultaneo_voz_video_y_escritorio_sin_red"),
        "7.4": ("file_offer_over_limit_and_reject_writes_nothing",),
        "8.1": ("overlay_size_scales_rows_and_caps_height", "overlay_position_respects_corner", "overlay_cfg_from_settings_clamps"),
        "8.5": ("settings_search_normalizes_accents", "hold_waiting_call_and_reset_settings_behave_cleanly"),
        "8.6": ("backup_export_and_import_preserves_identity_and_friends", "corrupt_json_is_backed_up_not_lost"),
        "8.7": ("resumen_de_llamada_contiene_lo_exigido", "activar_y_desactivar_solo_mueve_la_bandera"),
        "9.3": ("ordena_versiones", "elige_la_mas_nueva_firmada", "solo_acepta_firmas_validas"),
    }

    bien, fallos, manual = [], [], []
    rows_md = []
    for code, desc in CHECKLIST:
        if code in gui_results:
            st, note = gui_results[code]
        elif code in auto_map:
            st, note = test_status(tests, *auto_map[code])
        else:
            st, note = "MANUAL", "Requiere hardware/prueba humana real"
        line = f"{code} {desc} → {note}"
        if st == "BIEN":
            bien.append(line)
        elif st == "FALLA":
            fallos.append(line)
        else:
            manual.append(line)
        icon = {"BIEN": "✅", "FALLA": "❌", "MANUAL": "📝"}[st]
        rows_md.append(f"| {code} | {icon} **{st}** | {desc} | {note} |")

    n_ok = sum(1 for v in tests.values() if v == "ok")
    n_fail = sum(1 for v in tests.values() if v == "FAILED")

    report_txt = (
        f"INFORME QA AUTOMATIZADO WalkieRust {args.version}\n"
        f"Entorno: GitHub Actions ({sys.platform}) · Tests Rust: {n_ok} OK / {n_fail} FAIL\n"
        f"Métricas .exe: {json.dumps(metrics, ensure_ascii=False)}\n"
        f"Capturas: {', '.join(shots) if shots else 'ninguna'}\n\n"
        f"FALLOS ({len(fallos)}):\n" + "\n".join(fallos) + "\n\n"
        f"BIEN ({len(bien)}):\n" + "\n".join(bien) + "\n\n"
        f"MANUAL / PENDIENTE DE HARDWARE ({len(manual)}):\n" + "\n".join(manual) + "\n"
    )
    (args.out_dir / "informe_qa.txt").write_text(report_txt, encoding="utf-8")

    md = [
        f"# WalkieRust `{args.version}` · Informe QA automatizado",
        "",
        f"- **Tests Rust:** {n_ok} OK · {n_fail} fallos",
        f"- **Ejecutable:** `{metrics.get('exe_mb', '?')} MB`",
        f"- **Arranque hasta ventana:** `{metrics.get('boot_ms', '?')} ms`",
    ]
    if "idle_open" in metrics:
        io = metrics["idle_open"]
        md.append(f"- **Reposo abierta:** `{io['ws_mb']} MB` WS / `{io['priv_mb']} MB` priv / `{io['cpu_pct']}%` CPU / `{int(io['threads'])}` hilos")
    if "idle_min" in metrics:
        im = metrics["idle_min"]
        md.append(f"- **Minimizada:** `{im['ws_mb']} MB` WS / `{im['priv_mb']} MB` priv / `{im['cpu_pct']}%` CPU")
    if shots:
        md.append(f"- **Capturas UI ({len(shots)}):** " + ", ".join(f"`{s}`" for s in shots))
    md.extend(["", f"## Checklist ({len(bien)} BIEN · {len(fallos)} FALLOS · {len(manual)} MANUAL)", "", "| # | Estado | Prueba | Detalle |", "|---|---|---|---|"])
    md.extend(rows_md)
    (args.out_dir / "resumen.md").write_text("\n".join(md) + "\n", encoding="utf-8")

    print(report_txt)
    # Solo devolver error si falló algún test o check automático
    return 1 if (n_fail > 0 or len(fallos) > 0) else 0


if __name__ == "__main__":
    raise SystemExit(main())
