//! Atajos pasivos en Windows: **NO consumen ni roban la tecla** al juego ni
//! al chat (usa `GetAsyncKeyState` de solo lectura). Admite letras, números,
//! F1–F24, modificadores y botones de ratón (`Ratón3`, `Ratón4`, `Ratón5`).
//! Esc cancela la captura sin bloquear el teclado.

use crate::audio::Ctl;
use crate::friends::Store;
use crate::msg::UiEvent;
use crate::sounds::Snd;
#[cfg(windows)]
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender as StdSender};
use std::sync::{Arc, Mutex};
#[cfg(windows)]
use std::time::{Duration, Instant};

// `Capture` y su campo solo se leen en el bloque de Windows.
#[cfg_attr(not(windows), allow(dead_code))]
pub enum HotCmd {
    Capture(usize), // 0 ptt, 1 silenciar, 2 ensordecer
    Clear(usize),
}

#[cfg(windows)]
const CANDIDATES: &[(&str, i32)] = &[
    // Ratón (botones laterales y rueda)
    ("Ratón4", 0x05), // VK_XBUTTON1
    ("Ratón5", 0x06), // VK_XBUTTON2
    ("Ratón3", 0x04), // VK_MBUTTON
    // Teclas de función extendidas
    ("F1", 0x70),
    ("F2", 0x71),
    ("F3", 0x72),
    ("F4", 0x73),
    ("F5", 0x74),
    ("F6", 0x75),
    ("F7", 0x76),
    ("F8", 0x77),
    ("F9", 0x78),
    ("F10", 0x79),
    ("F11", 0x7A),
    ("F12", 0x7B),
    ("F13", 0x7C),
    ("F14", 0x7D),
    ("F15", 0x7E),
    ("F16", 0x7F),
    ("F17", 0x80),
    ("F18", 0x81),
    ("F19", 0x82),
    ("F20", 0x83),
    ("F21", 0x84),
    ("F22", 0x85),
    ("F23", 0x86),
    ("F24", 0x87),
    // Modificadores y teclas habituales
    ("Ctrl izq", 0xA2),
    ("Ctrl der", 0xA3),
    ("Alt izq", 0xA4),
    ("Alt der", 0xA5),
    ("Shift izq", 0xA0),
    ("Shift der", 0xA1),
    ("BloqMayús", 0x14),
    ("Tab", 0x09),
    ("Espacio", 0x20),
    ("Insert", 0x2D),
    ("Supr", 0x2E),
    ("Inicio", 0x24),
    ("Fin", 0x23),
    ("RePág", 0x21),
    ("AvPág", 0x22),
    // Letras
    ("A", 0x41),
    ("B", 0x42),
    ("C", 0x43),
    ("D", 0x44),
    ("E", 0x45),
    ("F", 0x46),
    ("G", 0x47),
    ("H", 0x48),
    ("I", 0x49),
    ("J", 0x4A),
    ("K", 0x4B),
    ("L", 0x4C),
    ("M", 0x4D),
    ("N", 0x4E),
    ("O", 0x4F),
    ("P", 0x50),
    ("Q", 0x51),
    ("R", 0x52),
    ("S", 0x53),
    ("T", 0x54),
    ("U", 0x55),
    ("V", 0x56),
    ("W", 0x57),
    ("X", 0x58),
    ("Y", 0x59),
    ("Z", 0x5A),
    // Números
    ("0", 0x30),
    ("1", 0x31),
    ("2", 0x32),
    ("3", 0x33),
    ("4", 0x34),
    ("5", 0x35),
    ("6", 0x36),
    ("7", 0x37),
    ("8", 0x38),
    ("9", 0x39),
];

#[cfg(windows)]
const VK_ESCAPE: i32 = 0x1B;

#[cfg(windows)]
extern "system" {
    fn GetAsyncKeyState(vkey: i32) -> i16;
}

#[cfg(windows)]
#[inline]
fn is_down(vk: i32) -> bool {
    (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
}

#[cfg(windows)]
fn vk_for_name(name: &str) -> Option<i32> {
    CANDIDATES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, vk)| *vk)
}

fn set_key(store: &Mutex<Store>, which: usize, name: &str) {
    let mut s = store.lock().unwrap();
    match which {
        0 => s.settings.ptt_key = name.into(),
        1 => s.settings.mute_key = name.into(),
        _ => s.settings.deafen_key = name.into(),
    }
    let _ = s.save();
}

#[cfg(windows)]
fn load_bindings(store: &Mutex<Store>) -> [Option<i32>; 3] {
    let s = store.lock().unwrap();
    [
        vk_for_name(&s.settings.ptt_key),
        vk_for_name(&s.settings.mute_key),
        vk_for_name(&s.settings.deafen_key),
    ]
}

pub fn start(
    store: Arc<Mutex<Store>>,
    ctl: Arc<Ctl>,
    snd: Arc<Snd>,
    ui: StdSender<UiEvent>,
    cmd: Receiver<HotCmd>,
) {
    std::thread::Builder::new()
        .name("atajos".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            #[cfg(not(windows))]
            {
                let _ = (ctl, snd, ui);
                for c in cmd {
                    if let HotCmd::Clear(which) = c {
                        set_key(&store, which, "");
                    }
                }
            }
            #[cfg(windows)]
            {
                let mut binds = load_bindings(&store);
                let mut prev = [false; 3];
                let mut capturing: Option<usize> = None;
                let mut cap_wait_release = false;
                let mut ptt_lost_since: Option<Instant> = None;

                loop {
                    let any_bound = binds.iter().any(|b| b.is_some());
                    // Si no hay atajos ni captura, dormimos sin gastar ni un ciclo de CPU.
                    let msg = if capturing.is_none() && !any_bound {
                        cmd.recv().ok()
                    } else {
                        let poll = if capturing.is_some() {
                            Duration::from_millis(12)
                        } else if ctl.in_call.load(Ordering::Relaxed) {
                            Duration::from_millis(15)
                        } else {
                            Duration::from_millis(40)
                        };
                        cmd.recv_timeout(poll).ok()
                    };

                    if let Some(c) = msg {
                        match c {
                            HotCmd::Capture(which) => {
                                capturing = Some(which);
                                cap_wait_release = true;
                                let _ = ui.send(UiEvent::Note(
                                    "Pulsa una tecla o botón lateral (Esc cancela)…".into(),
                                    false,
                                ));
                            }
                            HotCmd::Clear(which) => {
                                set_key(&store, which, "");
                                binds = load_bindings(&store);
                                prev[which.min(2)] = false;
                                if which == 0 {
                                    ctl.ptt.store(false, Ordering::Relaxed);
                                }
                                let _ = ui.send(UiEvent::Hotkey(which, "—".into()));
                            }
                        }
                    }

                    if let Some(target) = capturing {
                        if cap_wait_release {
                            // Esperar a que suelte el clic del propio botón antes de capturar.
                            let any_down = CANDIDATES.iter().any(|(_, vk)| is_down(*vk))
                                || is_down(0x01)
                                || is_down(VK_ESCAPE);
                            if !any_down {
                                cap_wait_release = false;
                            }
                            continue;
                        }
                        if is_down(VK_ESCAPE) {
                            capturing = None;
                            let _ = ui.send(UiEvent::Note("Captura cancelada.".into(), false));
                            continue;
                        }
                        if let Some((label, _vk)) = CANDIDATES.iter().find(|(_, vk)| is_down(*vk)) {
                            set_key(&store, target, label);
                            binds = load_bindings(&store);
                            prev[target.min(2)] = true;
                            let _ = ui.send(UiEvent::Hotkey(target, (*label).into()));
                            capturing = None;
                        }
                        continue;
                    }

                    for i in 0..3 {
                        let Some(vk) = binds[i] else {
                            prev[i] = false;
                            continue;
                        };
                        let down = is_down(vk);
                        if down != prev[i] {
                            prev[i] = down;
                            match i {
                                0 => {
                                    // PTT por pulsación (Beta 5 QoL): una pulsación
                                    // abre, otra cierra; soltar la tecla no cierra.
                                    if store.lock().map(|s| s.settings.ptt_toggle).unwrap_or(false)
                                    {
                                        if down {
                                            let next = !ctl.ptt.load(Ordering::Relaxed);
                                            ctl.ptt.store(next, Ordering::Relaxed);
                                        }
                                    } else {
                                        ctl.ptt.store(down, Ordering::Relaxed);
                                    }
                                    ctl.ptt_by_key.store(down, Ordering::Relaxed);
                                    ptt_lost_since = None;
                                }
                                1 if down => {
                                    let was = ctl.mic_muted.fetch_xor(true, Ordering::Relaxed);
                                    let now_muted = !was;
                                    snd.mute_cue(now_muted);
                                    if let Ok(mut s) = store.lock() {
                                        s.settings.last_mic_muted = now_muted;
                                        if s.settings.remember_mute {
                                            let _ = s.save();
                                        }
                                    }
                                }
                                2 if down => {
                                    let was = ctl.deafened.fetch_xor(true, Ordering::Relaxed);
                                    snd.deafen_cue(!was);
                                }
                                _ => {}
                            }
                        }
                    }

                    // PTT Safety Release (Beta 5 QoL): si el micro quedó abierto
                    // por el atajo físico (modo mantener) y la tecla ya NO está
                    // pulsada, se libera solo para no quedarte transmitiendo
                    // (pasa si un juego se come el evento de soltar).
                    if let Some(vk) = binds[0] {
                        let stuck = ctl.ptt.load(Ordering::Relaxed)
                            && ctl.ptt_by_key.load(Ordering::Relaxed)
                            && !is_down(vk);
                        if stuck {
                            let since = *ptt_lost_since.get_or_insert(Instant::now());
                            if since.elapsed() >= Duration::from_millis(600) {
                                ctl.ptt.store(false, Ordering::Relaxed);
                                ptt_lost_since = None;
                                let _ = ui.send(UiEvent::Note(
                                    "PTT liberado por seguridad (se perdió la tecla).".into(),
                                    false,
                                ));
                            }
                        } else {
                            ptt_lost_since = None;
                        }
                    }
                }
            }
        })
        .unwrap();
}
