//! TEMP-TEST: registro temporal detallado para depurar llamadas y audio.
//! Se guarda DIRECTAMENTE en `Descargas\WalkieRust_test_debug.log` (SIN claves ni IPs).
//! IMPORTANTE: eliminar este módulo cuando terminemos la estabilización.

use crate::audio::Ctl;
use crate::friends::downloads_dir;
use crate::log;
use crate::net;
use crate::state::{get_f32, Peers, Recon};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const MAX_DIAG_BYTES: u64 = 4 * 1024 * 1024; // 4 MB tope de seguridad

static DIAG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn lock() -> &'static Mutex<()> {
    DIAG_LOCK.get_or_init(|| Mutex::new(()))
}

static DIAG_ENABLED: AtomicBool = AtomicBool::new(false);
static DIAG_ENV_CHECKED: AtomicBool = AtomicBool::new(false);

fn init_from_env_once() {
    if !DIAG_ENV_CHECKED.swap(true, Ordering::AcqRel) {
        let on = std::env::var("WALKIERUST_DEBUG")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if on {
            DIAG_ENABLED.store(true, Ordering::Relaxed);
        }
    }
}

#[inline]
pub fn enabled() -> bool {
    init_from_env_once();
    DIAG_ENABLED.load(Ordering::Relaxed)
}

#[allow(dead_code)]
pub fn set_enabled(on: bool) {
    DIAG_ENV_CHECKED.store(true, Ordering::Release);
    DIAG_ENABLED.store(on, Ordering::Relaxed);
}

pub fn diag_path() -> PathBuf {
    downloads_dir().join("WalkieRust_test_debug.log")
}

pub fn init_session() {
    if !enabled() {
        return;
    }
    let line = format!(
        "\n===== NUEVA SESION WalkieRust {} ({}/{}) =====\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    write_raw(&line);
    let (ws, priv_mb) = log::process_mem_mb();
    event(&format!(
        "inicio | path={} | mem_ws={ws:.1}MB mem_priv={priv_mb:.1}MB",
        diag_path().display()
    ));
}

pub fn event(msg: &str) {
    if !enabled() {
        return;
    }
    let line = format!("[{}][EV] {}\n", log::stamp_now(), msg.replace('\n', " | "));
    write_raw(&line);
}

fn write_raw(s: &str) {
    let _g = lock().lock().unwrap_or_else(|e| e.into_inner());
    let path = diag_path();
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_DIAG_BYTES {
            let bak = path.with_file_name("WalkieRust_test_debug.log.old");
            let _ = fs::remove_file(&bak);
            let _ = fs::rename(&path, &bak);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(s.as_bytes());
    }
}

/// Muestra un volcado cada 1 s SOLO si `WALKIERUST_DEBUG=1` está activo.
pub fn spawn_sampler(peers: Peers, recon: Recon, ctl: std::sync::Arc<Ctl>) {
    if !enabled() {
        return;
    }
    std::thread::Builder::new()
        .name("temp-diag".into())
        .spawn(move || loop {
            let in_call = ctl.in_call.load(Ordering::Relaxed);
            let test = ctl.test.load(Ordering::Relaxed);
            if !in_call && !test {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
            let (ws, priv_mb) = log::process_mem_mb();
            let rms = ctl.mic_level();
            let peak = get_f32(&ctl.mic_peak);
            let tx = ctl.tx_frames.load(Ordering::Relaxed);
            let tx_ok = ctl.tx_net_ok.load(Ordering::Relaxed);
            let tx_err = ctl.tx_net_err.load(Ordering::Relaxed);
            let rx_bad = ctl.rx_audio_bad.load(Ordering::Relaxed);
            let in_drops = ctl.ring_in_drops.swap(0, Ordering::Relaxed);
            let out_under = ctl.ring_out_underruns.swap(0, Ordering::Relaxed);
            let enc_us = ctl.opus_enc_us.load(Ordering::Relaxed);
            let aec_us = ctl.aec_us.load(Ordering::Relaxed);
            let aec_on = ctl.aec.load(Ordering::Relaxed);
            let mode = ctl.mode.load(Ordering::Relaxed);
            let muted = ctl.mic_muted.load(Ordering::Relaxed);
            let deaf = ctl.deafened.load(Ordering::Relaxed);
            let ptt = ctl.ptt.load(Ordering::Relaxed);
            let in_rate = ctl.in_rate.load(Ordering::Relaxed);
            let out_rate = ctl.out_rate.load(Ordering::Relaxed);
            let recon_n = recon.lock().unwrap().len();

            let peer_lines: Vec<String> = {
                let g = peers.lock().unwrap();
                g.iter()
                    .map(|(id, p)| {
                        let short: String = id.to_string().chars().take(8).collect();
                        let route = net::peer_route(&p.conn);
                        let max_dg = p.conn.max_datagram_size().unwrap_or(0);
                        format!(
                            "peer={short} ruta={route} max_dg={max_dg} ping={:.1}ms buf={}ms({}fr) cuts={} plc={} fec={} late={} rx={} remote_rx={} lvl={:.3} vol={:.2} mut={}",
                            p.ping,
                            p.jitter.target * 10,
                            p.jitter.buffered_frames_pub(),
                            p.jitter.cuts,
                            p.jitter.plc_frames,
                            p.jitter.fec_frames,
                            p.jitter.late_drops,
                            p.rx_frames,
                            p.remote_rx_frames,
                            p.level,
                            p.volume,
                            p.muted
                        )
                    })
                    .collect()
            };

            let header = format!(
                "call={in_call} test={test} modo={mode} mut={muted} sordo={deaf} ptt={ptt} aec={aec_on}({aec_us}us) enc={enc_us}us rate={in_rate}/{out_rate} tx={tx}(ok={tx_ok},err={tx_err}) rx_bad={rx_bad} rms={rms:.3} peak={peak:.3} in_drop={in_drops} out_und={out_under} recon={recon_n} mem={ws:.1}/{priv_mb:.1}MB"
            );
            let mut out = format!("[{}][STAT] {header}\n", log::stamp_now());
            for pl in peer_lines {
                out.push_str(&format!("[{}][PEER] {pl}\n", log::stamp_now()));
            }
            write_raw(&out);
            std::thread::sleep(Duration::from_secs(1));
        })
        .unwrap();
}
