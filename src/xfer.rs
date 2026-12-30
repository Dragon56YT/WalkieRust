//! Transferencia P2P de imágenes y archivos en el chat (Beta 3).
//! - Totalmente aislada de la voz: stream QUIC uni aparte (`FILE = 5`) con prioridad baja (`-10`).
//! - Streaming de **32 KB**: nunca carga el archivo completo en memoria RAM.
//! - Verificación de integridad **BLAKE3**, nombre sanitizado anti path-traversal,
//!   guardado seguro en `Descargas\WalkieRust\` sin sobrescribir y cancelación inmediata.

use crate::friends::downloads_dir;
use crate::log;
use crate::msg::UiEvent;
use crate::protocol::FILE;
use iroh::endpoint::{Connection, RecvStream};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender as StdSender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const CHUNK_BYTES: usize = 64 * 1024;
const MAX_HDR_BYTES: usize = 2048;

static NEXT_XFER_ID: AtomicU64 = AtomicU64::new(1);

pub fn next_id() -> u64 {
    NEXT_XFER_ID.fetch_add(1, Ordering::Relaxed)
}

pub type CancelMap = Arc<Mutex<HashMap<u64, Arc<AtomicBool>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncomingDecision {
    AcceptDefault,
    SaveAs,
    Reject,
}

pub type PendingMap = Arc<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<IncomingDecision>>>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileHeader {
    pub id: u64,
    pub name: String,
    pub size: u64,
    pub kind: String, // "image" | "file"
    pub blake3: String,
}

pub fn received_dir() -> PathBuf {
    downloads_dir().join("WalkieRust")
}

pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Sanitiza nombres recibidos de red: bloquea path traversal y nombres reservados de Windows.
pub fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("archivo").trim();
    let mut clean: String = base
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect();
    while clean.ends_with('.') || clean.ends_with(' ') {
        clean.pop();
    }
    if clean.is_empty() || clean == "." || clean == ".." {
        clean = "archivo".into();
    }
    let stem_upper = clean.split('.').next().unwrap_or("").to_ascii_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem_upper.as_str()) {
        clean = format!("_{clean}");
    }
    if clean.chars().count() > 100 {
        // Extensión recortada POR CARACTERES: recortarla por bytes (`&e[..10]`)
        // podía partir un carácter UTF-8 y provocar un pánico con un nombre
        // remoto specially crafted (bug-hunt beta7, C-1).
        let ext: String = Path::new(&clean)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.chars().take(10).collect::<String>())
            .map(|e| {
                if e.is_empty() {
                    String::new()
                } else {
                    format!(".{e}")
                }
            })
            .unwrap_or_default();
        let keep = 100usize.saturating_sub(ext.chars().count());
        let stem: String = clean.chars().take(keep).collect();
        clean = format!("{stem}{ext}");
    }
    clean
}

pub fn unique_dest_path(dir: &Path, sanitized_name: &str) -> PathBuf {
    let p = dir.join(sanitized_name);
    if !p.exists() {
        return p;
    }
    let path_obj = Path::new(sanitized_name);
    let stem = path_obj
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("archivo");
    let ext = path_obj
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    for i in 1..10_000u32 {
        let cand = dir.join(format!("{stem} ({i}){ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    dir.join(format!("{stem}_{}{ext}", log::now_secs()))
}

pub fn is_image_name(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
    )
}

/// Codifica una imagen RGBA del portapapeles a PNG en memoria (0 dependencias nuevas).
pub fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header()?;
        writer.write_image_data(rgba)?;
    }
    Ok(out)
}

fn hash_file_blake3(path: &Path) -> anyhow::Result<(u64, String)> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; CHUNK_BYTES];
    let mut total = 0u64;
    loop {
        let n = std::io::Read::read(&mut f, &mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total, hasher.finalize().to_hex().to_string()))
}

fn register_cancel(cancels: &CancelMap, id: u64) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    cancels.lock().unwrap().insert(id, flag.clone());
    flag
}

/// Envía un archivo desde disco a todos los participantes de la llamada (streaming 32 KB).
pub fn spawn_send_file(
    path: PathBuf,
    conns: Vec<Connection>,
    max_bytes: u64,
    ui: StdSender<UiEvent>,
    cancels: CancelMap,
) {
    let xid = next_id();
    let cancel = register_cancel(&cancels, xid);
    tokio::spawn(async move {
        let res = async {
            let meta = std::fs::metadata(&path)?;
            if !meta.is_file() {
                anyhow::bail!("no es un archivo normal");
            }
            let size = meta.len();
            if size == 0 {
                anyhow::bail!("el archivo está vacío");
            }
            if size > max_bytes {
                anyhow::bail!(
                    "el archivo supera el límite ({} > {})",
                    format_size(size),
                    format_size(max_bytes)
                );
            }
            let name = sanitize_filename(
                path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("archivo"),
            );
            let kind = if is_image_name(&name) {
                "image"
            } else {
                "file"
            }
            .to_string();
            let path_hash = path.clone();
            let (_, hex) = tokio::task::spawn_blocking(move || hash_file_blake3(&path_hash))
                .await
                .map_err(|e| anyhow::anyhow!("hash task: {e}"))??;
            let hdr = FileHeader {
                id: xid,
                name: name.clone(),
                size,
                kind: kind.clone(),
                blake3: hex,
            };
            let hdr_bytes = serde_json::to_vec(&hdr)?;
            if hdr_bytes.len() > MAX_HDR_BYTES {
                anyhow::bail!("cabecera demasiado grande");
            }
            let _ = ui.send(UiEvent::Transfer {
                id: xid,
                name: name.clone(),
                kind: kind.clone(),
                sent: 0,
                total: size,
                done: false,
                failed: false,
                incoming: false,
            });
            // Enviar en streaming a cada participante con prioridad QUIC baja (-10)
            // para NO añadir latencia ni jitter a los datagramas de voz.
            let mut streams = Vec::with_capacity(conns.len());
            for c in &conns {
                if let Ok(mut s) = c.open_uni().await {
                    let _ = s.set_priority(-10);
                    let mut pre = Vec::with_capacity(3 + hdr_bytes.len());
                    pre.push(FILE);
                    pre.extend_from_slice(&(hdr_bytes.len() as u16).to_le_bytes());
                    pre.extend_from_slice(&hdr_bytes);
                    if s.write_all(&pre).await.is_ok() {
                        streams.push(s);
                    }
                }
            }
            if streams.is_empty() {
                anyhow::bail!("no se pudo abrir canal de envío");
            }
            // Lector en streaming de 32 KB en hilo bloqueante con canal acotado (máx. 64 KB en RAM).
            let (chunk_tx, mut chunk_rx) =
                tokio::sync::mpsc::channel::<std::io::Result<Vec<u8>>>(2);
            let read_path = path.clone();
            let cancel_r = cancel.clone();
            tokio::task::spawn_blocking(move || {
                let mut f = match std::fs::File::open(&read_path) {
                    Ok(f) => f,
                    Err(e) => {
                        let _ = chunk_tx.blocking_send(Err(e));
                        return;
                    }
                };
                loop {
                    if cancel_r.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut buf = vec![0u8; CHUNK_BYTES];
                    match std::io::Read::read(&mut f, &mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            buf.truncate(n);
                            if chunk_tx.blocking_send(Ok(buf)).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = chunk_tx.blocking_send(Err(e));
                            break;
                        }
                    }
                }
            });
            let mut sent = 0u64;
            let mut last_report = 0u64;
            let report_step = (size / 200).max(128 * 1024);
            let mut chunk_n = 0u32;
            while let Some(res_chunk) = chunk_rx.recv().await {
                if cancel.load(Ordering::Relaxed) {
                    anyhow::bail!("envío cancelado");
                }
                let chunk = res_chunk?;
                // Un stream roto se aparta: si se ignoraba, el remitente cantaba
                // éxito con un destinatario a medias (bug-hunt beta7, M-3).
                let mut i = 0;
                while i < streams.len() {
                    if streams[i].write_all(&chunk).await.is_err() {
                        streams.swap_remove(i);
                    } else {
                        i += 1;
                    }
                }
                if streams.is_empty() {
                    anyhow::bail!("conexión de envío perdida");
                }
                sent += chunk.len() as u64;
                if sent - last_report >= report_step || sent == size {
                    last_report = sent;
                    let _ = ui.send(UiEvent::Transfer {
                        id: xid,
                        name: name.clone(),
                        kind: kind.clone(),
                        sent,
                        total: size,
                        done: false,
                        failed: false,
                        incoming: false,
                    });
                }
                // Ceder el bucle de Tokio para proteger la voz (prioridad QUIC -10)
                // sin frenar un archivo de 1 GB a 2 MB/s.
                chunk_n = chunk_n.wrapping_add(1);
                if chunk_n.is_multiple_of(4) {
                    tokio::task::yield_now().await;
                }
            }
            for mut s in streams {
                let _ = s.finish();
            }
            let _ = ui.send(UiEvent::Transfer {
                id: xid,
                name: name.clone(),
                kind: kind.clone(),
                sent: size,
                total: size,
                done: true,
                failed: false,
                incoming: false,
            });
            let _ = ui.send(UiEvent::ChatFile {
                from: "yo".into(),
                name,
                size_txt: format_size(size),
                kind,
                path: path.display().to_string(),
                mine: true,
            });
            Ok::<(), anyhow::Error>(())
        }
        .await;
        cancels.lock().unwrap().remove(&xid);
        if let Err(e) = res {
            let _ = ui.send(UiEvent::Transfer {
                id: xid,
                name: path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("archivo")
                    .into(),
                kind: "file".into(),
                sent: 0,
                total: 0,
                done: true,
                failed: true,
                incoming: false,
            });
            let _ = ui.send(UiEvent::Note(format!("Archivo no enviado: {e}"), false));
        }
    });
}

/// Envía una imagen/bytes ya en memoria (ej. captura pegada con Ctrl+V → PNG).
pub fn spawn_send_bytes(
    name: String,
    kind: String,
    data: Vec<u8>,
    conns: Vec<Connection>,
    max_bytes: u64,
    ui: StdSender<UiEvent>,
    cancels: CancelMap,
) {
    let xid = next_id();
    let cancel = register_cancel(&cancels, xid);
    tokio::spawn(async move {
        let size = data.len() as u64;
        if size == 0 || size > max_bytes {
            let _ = ui.send(UiEvent::Note(
                format!("Imagen demasiado grande (máx. {}).", format_size(max_bytes)),
                false,
            ));
            cancels.lock().unwrap().remove(&xid);
            return;
        }
        let safe_name = sanitize_filename(&name);
        let hex = blake3::hash(&data).to_hex().to_string();
        let hdr = FileHeader {
            id: xid,
            name: safe_name.clone(),
            size,
            kind: kind.clone(),
            blake3: hex,
        };
        let Ok(hdr_bytes) = serde_json::to_vec(&hdr) else {
            cancels.lock().unwrap().remove(&xid);
            return;
        };
        let mut streams = Vec::with_capacity(conns.len());
        for c in &conns {
            if let Ok(mut s) = c.open_uni().await {
                let _ = s.set_priority(-10);
                let mut pre = Vec::with_capacity(3 + hdr_bytes.len());
                pre.push(FILE);
                pre.extend_from_slice(&(hdr_bytes.len() as u16).to_le_bytes());
                pre.extend_from_slice(&hdr_bytes);
                if s.write_all(&pre).await.is_ok() {
                    streams.push(s);
                }
            }
        }
        if streams.is_empty() {
            let _ = ui.send(UiEvent::Note("No se pudo enviar la imagen.".into(), false));
            cancels.lock().unwrap().remove(&xid);
            return;
        }
        let mut sent = 0u64;
        for chunk in data.chunks(CHUNK_BYTES) {
            if cancel.load(Ordering::Relaxed) {
                cancels.lock().unwrap().remove(&xid);
                return;
            }
            // Igual que en archivos: apartar streams rotos y fallar si no
            // queda ninguno (bug-hunt beta7, M-3).
            let mut i = 0;
            while i < streams.len() {
                if streams[i].write_all(chunk).await.is_err() {
                    streams.swap_remove(i);
                } else {
                    i += 1;
                }
            }
            if streams.is_empty() {
                cancels.lock().unwrap().remove(&xid);
                let _ = ui.send(UiEvent::Note(
                    "No se pudo enviar la imagen (conexión perdida).".into(),
                    false,
                ));
                return;
            }
            sent += chunk.len() as u64;
            let _ = ui.send(UiEvent::Transfer {
                id: xid,
                name: safe_name.clone(),
                kind: kind.clone(),
                sent,
                total: size,
                done: false,
                failed: false,
                incoming: false,
            });
            tokio::task::yield_now().await;
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        for mut s in streams {
            let _ = s.finish();
        }
        let _ = ui.send(UiEvent::Transfer {
            id: xid,
            name: safe_name.clone(),
            kind: kind.clone(),
            sent: size,
            total: size,
            done: true,
            failed: false,
            incoming: false,
        });
        let _ = ui.send(UiEvent::ChatFile {
            from: "yo".into(),
            name: safe_name,
            size_txt: format_size(size),
            kind,
            path: String::new(),
            mine: true,
        });
        cancels.lock().unwrap().remove(&xid);
    });
}

/// Recibe un archivo/imagen en streaming (32 KB): primero muestra oferta en el
/// chat para que el usuario elija Guardar, Guardar como… o Rechazar.
/// Gracias al control de flujo QUIC, el emisor espera sin llenar la RAM.
#[allow(clippy::too_many_arguments)]
pub fn spawn_recv_file(
    from_name: String,
    mut stream: RecvStream,
    max_bytes: u64,
    dest_dir: PathBuf,
    ui: StdSender<UiEvent>,
    cancels: CancelMap,
    pending: PendingMap,
) {
    tokio::spawn(async move {
        let mut len_buf = [0u8; 2];
        if stream.read_exact(&mut len_buf).await.is_err() {
            return;
        }
        let hdr_len = u16::from_le_bytes(len_buf) as usize;
        if hdr_len == 0 || hdr_len > MAX_HDR_BYTES {
            return;
        }
        let mut hdr_buf = vec![0u8; hdr_len];
        if stream.read_exact(&mut hdr_buf).await.is_err() {
            return;
        }
        let Ok(hdr) = serde_json::from_slice::<FileHeader>(&hdr_buf) else {
            return;
        };
        if hdr.size == 0 {
            return;
        }
        let safe_name = sanitize_filename(&hdr.name);
        let over_limit = hdr.size > max_bytes;
        let xid = next_id();
        let (dec_tx, dec_rx) = tokio::sync::oneshot::channel();
        pending.lock().unwrap().insert(xid, dec_tx);
        let _ = ui.send(UiEvent::IncomingFileOffer {
            id: xid,
            from: from_name.clone(),
            name: safe_name.clone(),
            size_txt: format_size(hdr.size),
            kind: hdr.kind.clone(),
            over_limit,
        });
        let _ = ui.send(UiEvent::Note(
            format!(
                "{from_name} quiere enviarte {safe_name} ({}). Elige en el chat.",
                format_size(hdr.size)
            ),
            true,
        ));

        let decision = match tokio::time::timeout(Duration::from_secs(300), dec_rx).await {
            Ok(Ok(d)) => d,
            _ => IncomingDecision::Reject,
        };
        pending.lock().unwrap().remove(&xid);
        let _ = ui.send(UiEvent::RemoveFileOffer(xid));

        let final_path = match decision {
            IncomingDecision::Reject => {
                let _ = stream.stop(0u32.into());
                let _ = ui.send(UiEvent::Note(format!("Rechazado {safe_name}."), false));
                return;
            }
            IncomingDecision::AcceptDefault => {
                if std::fs::create_dir_all(&dest_dir).is_err() {
                    let _ = stream.stop(0u32.into());
                    let _ = ui.send(UiEvent::Note(
                        "No pude crear la carpeta de descargas.".into(),
                        false,
                    ));
                    return;
                }
                unique_dest_path(&dest_dir, &safe_name)
            }
            IncomingDecision::SaveAs => {
                let name_for_dlg = safe_name.clone();
                let chosen =
                    tokio::task::spawn_blocking(move || pick_save_path_dialog(&name_for_dlg))
                        .await
                        .ok()
                        .flatten();
                match chosen {
                    Some(p) => p,
                    None => {
                        let _ = stream.stop(0u32.into());
                        let _ = ui.send(UiEvent::Note(
                            format!("Descarga de {safe_name} cancelada."),
                            false,
                        ));
                        return;
                    }
                }
            }
        };

        let part_path = PathBuf::from(format!("{}.wrpart", final_path.display()));
        let cancel = register_cancel(&cancels, xid);

        let res = async {
            let mut file = std::fs::File::create(&part_path)?;
            let mut hasher = blake3::Hasher::new();
            let mut buf = vec![0u8; CHUNK_BYTES];
            let mut received = 0u64;
            let mut last_report = 0u64;
            let report_step = (hdr.size / 200).max(128 * 1024);
            loop {
                if cancel.load(Ordering::Relaxed) {
                    anyhow::bail!("descarga cancelada");
                }
                match stream.read(&mut buf).await? {
                    Some(n) if n > 0 => {
                        received += n as u64;
                        if received > hdr.size {
                            anyhow::bail!("tamaño recibido excede el declarado");
                        }
                        hasher.update(&buf[..n]);
                        file.write_all(&buf[..n])?;
                        if received - last_report >= report_step || received == hdr.size {
                            last_report = received;
                            let _ = ui.send(UiEvent::Transfer {
                                id: xid,
                                name: safe_name.clone(),
                                kind: hdr.kind.clone(),
                                sent: received,
                                total: hdr.size,
                                done: false,
                                failed: false,
                                incoming: true,
                            });
                        }
                    }
                    _ => break,
                }
            }
            file.flush()?;
            drop(file);
            if received != hdr.size {
                anyhow::bail!("transferencia incompleta");
            }
            let got_hex = hasher.finalize().to_hex().to_string();
            if got_hex != hdr.blake3 {
                anyhow::bail!("verificación de integridad BLAKE3 fallida");
            }
            std::fs::rename(&part_path, &final_path)?;
            let _ = ui.send(UiEvent::Transfer {
                id: xid,
                name: safe_name.clone(),
                kind: hdr.kind.clone(),
                sent: hdr.size,
                total: hdr.size,
                done: true,
                failed: false,
                incoming: true,
            });
            let _ = ui.send(UiEvent::ChatFile {
                from: from_name.clone(),
                name: safe_name.clone(),
                size_txt: format_size(hdr.size),
                kind: hdr.kind.clone(),
                path: final_path.display().to_string(),
                mine: false,
            });
            let _ = ui.send(UiEvent::Note(
                format!("Guardado {safe_name} correctamente."),
                false,
            ));
            Ok::<(), anyhow::Error>(())
        }
        .await;
        cancels.lock().unwrap().remove(&xid);
        if let Err(e) = res {
            let _ = std::fs::remove_file(&part_path);
            let _ = ui.send(UiEvent::Transfer {
                id: xid,
                name: safe_name,
                kind: hdr.kind,
                sent: 0,
                total: hdr.size,
                done: true,
                failed: true,
                incoming: true,
            });
            let _ = ui.send(UiEvent::Note(
                format!("Error recibiendo archivo: {e}"),
                false,
            ));
        }
    });
}

/// Diálogo nativo de Windows (`comdlg32.dll`) sin añadir ninguna dependencia externa.
#[cfg(windows)]
pub fn pick_file_dialog() -> Option<PathBuf> {
    #[repr(C)]
    struct OpenFileNameW {
        l_struct_size: u32,
        hwnd_owner: isize,
        h_instance: isize,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: isize,
        lp_template_name: *const u16,
        pv_reserved: isize,
        dw_reserved: u32,
        flags_ex: u32,
    }
    #[link(name = "comdlg32")]
    extern "system" {
        fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
    }
    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;

    let mut file_buf = vec![0u16; 1024];
    let filter: Vec<u16> =
        "Todos los archivos\0*.*\0Imágenes\0*.png;*.jpg;*.jpeg;*.gif;*.webp;*.bmp\0\0"
            .encode_utf16()
            .collect();
    let title: Vec<u16> = "Enviar archivo o imagen · WalkieRust\0"
        .encode_utf16()
        .collect();
    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: 0,
        h_instance: 0,
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: file_buf.len() as u32,
        lpstr_file_title: std::ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: title.as_ptr(),
        flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: std::ptr::null(),
        l_cust_data: 0,
        lpfn_hook: 0,
        lp_template_name: std::ptr::null(),
        pv_reserved: 0,
        dw_reserved: 0,
        flags_ex: 0,
    };
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok != 0 {
        let len = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        let s = String::from_utf16_lossy(&file_buf[..len]);
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    None
}

#[cfg(not(windows))]
pub fn pick_file_dialog() -> Option<PathBuf> {
    None
}

pub fn open_folder(path: &Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
}

/// Abre un archivo con la aplicación predeterminada de Windows (sin consola).
pub fn open_file(path: &Path) {
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: isize,
                op: *const u16,
                file: *const u16,
                params: *const u16,
                dir: *const u16,
                show: i32,
            ) -> isize;
        }
        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let file: Vec<u16> = path.to_string_lossy().encode_utf16().chain([0]).collect();
        unsafe {
            ShellExecuteW(
                0,
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // SW_SHOWNORMAL
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

/// Diálogo nativo «Guardar como…» (`comdlg32.dll`, 0 dependencias extra).
#[cfg(windows)]
pub fn pick_save_path_dialog(default_name: &str) -> Option<PathBuf> {
    #[repr(C)]
    struct OpenFileNameW {
        l_struct_size: u32,
        hwnd_owner: isize,
        h_instance: isize,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: isize,
        lp_template_name: *const u16,
        pv_reserved: isize,
        dw_reserved: u32,
        flags_ex: u32,
    }
    #[link(name = "comdlg32")]
    extern "system" {
        fn GetSaveFileNameW(lpofn: *mut OpenFileNameW) -> i32;
    }
    const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;

    let mut file_buf = vec![0u16; 1024];
    for (i, c) in default_name.encode_utf16().take(1020).enumerate() {
        file_buf[i] = c;
    }
    let filter: Vec<u16> = "Todos los archivos\0*.*\0\0".encode_utf16().collect();
    let title: Vec<u16> = "Guardar archivo · WalkieRust\0".encode_utf16().collect();
    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: 0,
        h_instance: 0,
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: file_buf.len() as u32,
        lpstr_file_title: std::ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: title.as_ptr(),
        flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: std::ptr::null(),
        l_cust_data: 0,
        lpfn_hook: 0,
        lp_template_name: std::ptr::null(),
        pv_reserved: 0,
        dw_reserved: 0,
        flags_ex: 0,
    };
    let ok = unsafe { GetSaveFileNameW(&mut ofn) };
    if ok != 0 {
        let len = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        let s = String::from_utf16_lossy(&file_buf[..len]);
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    None
}

#[cfg(not(windows))]
pub fn pick_save_path_dialog(_default_name: &str) -> Option<PathBuf> {
    None
}

/// Decodifica una imagen PNG o JPEG a RGB8 (reducida a `max_dim` para no
/// disparar la RAM al previsualizar fotos grandes). 0 dependencias extra.
pub fn load_preview_rgb(path: &Path, max_dim: u32) -> Option<(u32, u32, Vec<u8>)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let frame = match ext.as_str() {
        "jpg" | "jpeg" => {
            let bytes = std::fs::read(path).ok()?;
            crate::video::decode_jpeg(&bytes).ok()?
        }
        "png" => {
            let file = std::fs::File::open(path).ok()?;
            let mut dec = png::Decoder::new(std::io::BufReader::new(file));
            dec.set_transformations(png::Transformations::normalize_to_color8());
            let mut reader = dec.read_info().ok()?;
            let mut buf = vec![0u8; reader.output_buffer_size()?];
            let info = reader.next_frame(&mut buf).ok()?;
            let (w, h) = (info.width, info.height);
            let raw = &buf[..info.buffer_size()];
            let rgb = match info.color_type {
                png::ColorType::Rgb => raw.to_vec(),
                png::ColorType::Rgba => {
                    let mut out = vec![0u8; (w * h * 3) as usize];
                    for (px, dst) in raw.chunks_exact(4).zip(out.chunks_exact_mut(3)) {
                        dst[0] = px[0];
                        dst[1] = px[1];
                        dst[2] = px[2];
                    }
                    out
                }
                png::ColorType::Grayscale => {
                    let mut out = vec![0u8; (w * h * 3) as usize];
                    for (&g, dst) in raw.iter().zip(out.chunks_exact_mut(3)) {
                        dst[0] = g;
                        dst[1] = g;
                        dst[2] = g;
                    }
                    out
                }
                png::ColorType::GrayscaleAlpha => {
                    let mut out = vec![0u8; (w * h * 3) as usize];
                    for (ga, dst) in raw.chunks_exact(2).zip(out.chunks_exact_mut(3)) {
                        dst[0] = ga[0];
                        dst[1] = ga[0];
                        dst[2] = ga[0];
                    }
                    out
                }
                _ => return None,
            };
            crate::capture::CapFrame { w, h, rgb, t_us: 0 }
        }
        _ => return None,
    };
    let scaled = crate::capture::downscale(&frame, max_dim, max_dim);
    Some((scaled.w, scaled.h, scaled.rgb))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_blocks_path_traversal_and_reserved() {
        assert_eq!(sanitize_filename("../../evil.exe"), "evil.exe");
        assert_eq!(sanitize_filename(r"C:\foo\bar\CON.txt"), "_CON.txt");
        assert_eq!(sanitize_filename("a<b>c:d?.png"), "abcd.png");
        assert_eq!(sanitize_filename("   "), "archivo");
        assert!(is_image_name("captura.PNG"));
        assert!(!is_image_name("mod.jar"));
    }

    #[test]
    fn encode_rgba_png_produces_valid_png_signature() {
        let rgba = vec![
            255u8, 122, 26, 255, 0, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 255,
        ];
        let png_bytes = encode_rgba_to_png(2, 2, &rgba).expect("png encode");
        assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn sanitize_multibyte_long_name_no_panic_and_caps_chars() {
        // Regresión C-1 (bug-hunt beta7): una extensión de >10 bytes UTF-8 y un
        // nombre de >100 caracteres. El código viejo recortaba por BYTES y un
        // `&e[..10]` a mitad de carácter podía poner en pánico al receptor.
        let long_stem: String = "a".repeat(120);
        let s = sanitize_filename(&format!(
            "{long_stem}.tar.\u{00fc}n\u{00ef}c\u{00f6}d\u{00e9}"
        ));
        assert!(s.chars().count() <= 101, "se recorta a ~100 caracteres");
        // conserva la extensión final (multibyte) íntegra y sin partir
        assert!(s.ends_with(".\u{00fc}n\u{00ef}c\u{00f6}d\u{00e9}"));
        // otro caso extremo: extensión toda de caracteres multibyte (>10 bytes)
        // → se recorta a 10 CARACTERES (antes: pánico por corte de byte)
        let s2 = sanitize_filename(&format!("{long_stem}.{}x\u{00e9}", "\u{00e9}".repeat(20)));
        assert!(s2.chars().count() <= 101);
        assert!(s2.ends_with(
            ".\u{00e9}\u{00e9}\u{00e9}\u{00e9}\u{00e9}\u{00e9}\u{00e9}\u{00e9}\u{00e9}\u{00e9}"
        ));
        // y sin extensión no cambia nada
        let s3 = sanitize_filename(&long_stem);
        assert_eq!(s3.chars().count(), 100);
    }

    #[test]
    fn part_paths_differ_for_same_stem_different_ext() {
        // Regresión A-3 (bug-hunt beta7): dos recibidos simultáneos con el
        // mismo nombre base y distinta extensión no deben compartir el .wrpart.
        let dir = std::env::temp_dir().join(format!("walkierust_xfer_part_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p1 = unique_dest_path(&dir, "foto.png");
        let p2 = unique_dest_path(&dir, "foto.jpg");
        // el esquema nuevo añade sufijo: jamás colisiona entre extensiones
        let n1 = PathBuf::from(format!("{}.wrpart", p1.display()));
        let n2 = PathBuf::from(format!("{}.wrpart", p2.display()));
        assert_ne!(n1, n2);
        // el viejo esquema SÍ colisionaba (evidencia de la regresión)
        assert_eq!(p1.with_extension("wrpart"), p2.with_extension("wrpart"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unique_dest_avoids_overwrite() {
        let dir = std::env::temp_dir().join(format!("walkierust_xfer_uniq_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p1 = unique_dest_path(&dir, "foto.png");
        std::fs::write(&p1, b"1").unwrap();
        let p2 = unique_dest_path(&dir, "foto.png");
        assert_ne!(p1, p2);
        assert!(p2.file_name().unwrap().to_string_lossy().contains("(1)"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
