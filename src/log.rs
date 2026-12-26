//! Registro automático en archivo (%APPDATA%\WalkieRust\walkierust.log) y
//! captura de panics. Nunca registrar claves privadas ni direcciones IP.

use crate::friends::data_dir;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 512 * 1024; // 512 KB antes de rotar

static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn lock() -> &'static Mutex<()> {
    LOG_LOCK.get_or_init(|| Mutex::new(()))
}

pub fn log_path() -> PathBuf {
    data_dir().join("walkierust.log")
}

/// Instala el registro inicial y un `panic hook` para guardar cierres inesperados.
pub fn init() {
    let _ = fs::create_dir_all(data_dir());
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("sin-nombre");
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "desconocida".into());
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "panic sin mensaje".into()
        };
        write_line("PANIC", &format!("hilo={name} en {loc}: {msg}"));
        default_hook(info);
    }));
    write_line(
        "INFO",
        &format!("WalkieRust {} iniciado", env!("CARGO_PKG_VERSION")),
    );
}

pub fn info(msg: &str) {
    write_line("INFO", msg);
}

pub fn warn(msg: &str) {
    write_line("WARN", msg);
}

pub fn error(msg: &str) {
    write_line("ERR", msg);
}

fn write_line(level: &str, msg: &str) {
    let _g = lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = data_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("walkierust.log");
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_LOG_BYTES {
            let bak = dir.join("walkierust.log.old");
            let _ = fs::remove_file(&bak);
            let _ = fs::rename(&path, &bak);
        }
    }
    let line = format!("[{}][{level}] {}\n", stamp_now(), msg.replace('\n', " | "));
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// Lee las últimas `max_lines` líneas del archivo de registro para incluirlas en el informe.
pub fn tail(max_lines: usize) -> String {
    let _g = lock().lock().unwrap_or_else(|e| e.into_inner());
    let Ok(text) = fs::read_to_string(log_path()) else {
        return "(sin registro todavía)\n".into();
    };
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    let mut out = String::new();
    for l in &lines[start..] {
        out.push_str(l);
        out.push('\n');
    }
    out
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Fecha y hora UTC compacta `YYYYMMDD_HHMMSS` para nombres de archivo.
pub fn ymd_hms(unix: u64) -> String {
    let secs = unix % 86400;
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{}_{h:02}{m:02}{s:02}", ymd(unix))
}

/// Hora local (h, m) para lo que ve el USUARIO (hora del chat). En Windows
/// se lee el reloj local del sistema con `GetLocalTime`; fuera de Windows cae
/// a UTC (suficiente para tests/CI, donde no hay usuario delante).
/// Antes la hora del chat usaba `now_secs() % 86400`, que es medianoche UTC:
/// en España salía 1–2 horas atrasada (bug-hunt beta7, A-4).
pub fn local_hhmm() -> (u32, u32) {
    let (h, m, _) = local_hms();
    (h, m)
}

/// Hora local con segundos `(h, m, s)` — Modo Debug (eventos del panel).
/// Mismo mecanismo que `local_hhmm`: `GetLocalTime` en Windows, UTC fuera.
pub fn local_hhmmss() -> (u32, u32, u32) {
    let (h, m, s) = local_hms();
    (h, m, s)
}

fn local_hms() -> (u32, u32, u32) {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemTime {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        extern "system" {
            fn GetLocalTime(st: *mut SystemTime);
        }
        let mut st = SystemTime {
            year: 0,
            month: 0,
            day_of_week: 0,
            day: 0,
            hour: 0,
            minute: 0,
            second: 0,
            milliseconds: 0,
        };
        unsafe { GetLocalTime(&mut st) };
        (st.hour as u32, st.minute as u32, st.second as u32)
    }
    #[cfg(not(windows))]
    {
        let s = now_secs() % 86400;
        ((s / 3600) as u32, ((s % 3600) / 60) as u32, (s % 60) as u32)
    }
}

/// Fecha y hora legible UTC `YYYY-MM-DD HH:MM:SS`.
pub fn stamp_now() -> String {
    let unix = now_secs();
    let secs = unix % 86400;
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    let d = ymd(unix);
    format!(
        "{}-{}-{} {h:02}:{m:02}:{s:02}",
        &d[0..4],
        &d[4..6],
        &d[6..8]
    )
}

/// Fecha `YYYYMMDD` a partir de segundos unix, sin dependencias.
pub fn ymd(unix: u64) -> String {
    let days = (unix / 86400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}{m:02}{d:02}")
}

/// Uso actual de memoria del proceso en MB: `(working_set_mb, private_mb)`.
#[cfg(windows)]
pub fn process_mem_mb() -> (f64, f64) {
    #[repr(C)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(
            proc_handle: isize,
            pmc: *mut ProcessMemoryCountersEx,
            cb: u32,
        ) -> i32;
    }
    let mut pmc = std::mem::MaybeUninit::<ProcessMemoryCountersEx>::zeroed();
    unsafe {
        let ptr = pmc.as_mut_ptr();
        (*ptr).cb = std::mem::size_of::<ProcessMemoryCountersEx>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), ptr, (*ptr).cb) != 0 {
            let p = pmc.assume_init();
            return (
                p.working_set_size as f64 / (1024.0 * 1024.0),
                p.private_usage as f64 / (1024.0 * 1024.0),
            );
        }
    }
    (0.0, 0.0)
}

/// Equivalente en Linux para desarrollo/CI: RSS del propio proceso desde
/// `/proc/self/status` (working set) y ~privada = RSS anónima. En Windows esto
/// no se usa: allí manda `K32GetProcessMemoryInfo` de arriba.
#[cfg(not(windows))]
pub fn process_mem_mb() -> (f64, f64) {
    let mut ws = 0.0;
    let mut anon = 0.0;
    if let Ok(txt) = fs::read_to_string("/proc/self/status") {
        for line in txt.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                ws = kb_field(rest);
            } else if let Some(rest) = line.strip_prefix("RssAnon:") {
                anon = kb_field(rest);
            }
        }
    }
    (ws, anon)
}

#[cfg(not(windows))]
fn kb_field(rest: &str) -> f64 {
    rest.trim()
        .trim_end_matches("kB")
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0)
        / 1024.0
}

/// Segundos de CPU (usuario+núcleo) acumulados por ESTE proceso, para el
/// Modo Debug (uso de CPU = delta entre muestras). 0 si no se puede leer.
#[cfg(windows)]
pub fn process_cpu_secs() -> f64 {
    #[repr(C)]
    struct FileTime {
        lo: u32,
        hi: u32,
    }
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessTimes(
            proc: isize,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    unsafe {
        let mut k = FileTime { lo: 0, hi: 0 };
        let mut u = FileTime { lo: 0, hi: 0 };
        if GetProcessTimes(
            GetCurrentProcess(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut k,
            &mut u,
        ) != 0
        {
            let to_secs = |t: &FileTime| ((t.hi as u64) << 32 | t.lo as u64) as f64 / 10_000_000.0;
            return to_secs(&k) + to_secs(&u);
        }
    }
    0.0
}

/// En Linux: utime+stime de `/proc/self/stat` (en ticks de 100 Hz).
#[cfg(not(windows))]
pub fn process_cpu_secs() -> f64 {
    let ticks = proc_stat_ticks();
    ticks.map(|(u, s)| (u + s) as f64 / 100.0).unwrap_or(0.0)
}

#[cfg(not(windows))]
fn proc_stat_ticks() -> Option<(u64, u64)> {
    let stat = fs::read_to_string("/proc/self/stat").ok()?;
    // campos: pid (comm) state ... el comm puede contener espacios/paréntesis:
    // se corta tras el ÚLTIMO ')'.
    let tail = stat.rsplit(')').next()?;
    let f: Vec<&str> = tail.split_whitespace().collect();
    // tras "comm)": f[0]=state … utime = f[11], stime = f[12]
    let u = f.get(11)?.parse::<u64>().ok()?;
    let s = f.get(12)?.parse::<u64>().ok()?;
    Some((u, s))
}

/// Número de hilos vivos del propio proceso (Modo Debug).
#[cfg(windows)]
pub fn process_threads() -> u32 {
    #[repr(C)]
    struct ThreadEntry32 {
        dw_size: u32,
        cnt_usage: u32,
        th32_thread_id: u32,
        th32_owner_pid: u32,
        tp_base_pri: i32,
        tp_delta_pri: i32,
        tp_flags: u32,
    }
    extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Thread32First(snap: isize, te: *mut ThreadEntry32) -> i32;
        fn Thread32Next(snap: isize, te: *mut ThreadEntry32) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }
    const TH32CS_SNAPTHREAD: u32 = 4;
    let mut n = 0u32;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap != -1 {
            let mut te = ThreadEntry32 {
                dw_size: std::mem::size_of::<ThreadEntry32>() as u32,
                cnt_usage: 0,
                th32_thread_id: 0,
                th32_owner_pid: 0,
                tp_base_pri: 0,
                tp_delta_pri: 0,
                tp_flags: 0,
            };
            let mine = GetCurrentProcessId();
            if Thread32First(snap, &mut te) != 0 {
                loop {
                    if te.th32_owner_pid == mine {
                        n += 1;
                    }
                    if Thread32Next(snap, &mut te) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
    }
    n
}

#[cfg(not(windows))]
pub fn process_threads() -> u32 {
    if let Ok(txt) = fs::read_to_string("/proc/self/status") {
        for line in txt.lines() {
            if let Some(rest) = line.strip_prefix("Threads:") {
                return rest.trim().parse().unwrap_or(0);
            }
        }
    }
    0
}
