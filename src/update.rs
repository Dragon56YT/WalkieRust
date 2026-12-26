//! Auto-actualización desde GitHub Releases. Sin dependencias nuevas: usa el
//! `curl.exe` y el `certutil` que trae Windows 10/11.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

const API: &str = "https://api.github.com/repos/Dragon56YT/WalkieRust/releases?per_page=10";

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

/// `(mayor, menor, parche, es_estable, nombre_pre, número_pre)`.
type Ver = (u32, u32, u32, bool, String, u32);

fn parse_version(v: &str) -> Option<Ver> {
    let v = v.trim().trim_start_matches('v');
    let (base, pre) = v.split_once('-').unwrap_or((v, ""));
    let mut n = base.split('.').map(|x| x.parse::<u32>().ok());
    let (a, b, c) = (n.next()??, n.next()??, n.next()??);
    let cut = pre
        .find(|ch: char| ch.is_ascii_digit())
        .unwrap_or(pre.len());
    let num = pre[cut..].parse().unwrap_or(0);
    Some((a, b, c, pre.is_empty(), pre[..cut].to_string(), num))
}

/// La release más nueva que `current` con un `.exe` y su huella SHA-256.
fn pick(json: &str, current: &str) -> Option<Release> {
    let list: serde_json::Value = serde_json::from_str(json).ok()?;
    let mut best: Option<(Ver, Release)> = None;
    let cur = parse_version(current)?;
    for r in list.as_array()? {
        if r["draft"].as_bool() == Some(true) {
            continue;
        }
        let tag = r["tag_name"].as_str().unwrap_or("");
        let Some(ver) = parse_version(tag) else {
            continue;
        };
        if ver <= cur || best.as_ref().is_some_and(|(b, _)| ver <= *b) {
            continue;
        }
        let found = r["assets"].as_array().and_then(|a| {
            a.iter().find_map(|x| {
                let name = x["name"].as_str()?;
                if !name.starts_with("WalkieRust") || !name.ends_with(".exe") {
                    return None;
                }
                let url = x["browser_download_url"].as_str()?;
                let sha = x["digest"].as_str()?.strip_prefix("sha256:")?;
                Some(Release {
                    version: tag.trim_start_matches('v').to_string(),
                    url: url.to_string(),
                    sha256: sha.to_ascii_lowercase(),
                })
            })
        });
        if let Some(rel) = found {
            best = Some((ver, rel));
        }
    }
    best.map(|(_, r)| r)
}

/// Ejecuta una herramienta de System32 sin abrir consola.
fn system_tool(exe: &str, args: &[&str]) -> Option<String> {
    let root = std::env::var("SystemRoot").ok()?;
    let mut cmd = std::process::Command::new(Path::new(&root).join("System32").join(exe));
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn check() -> Option<Release> {
    let json = system_tool(
        "curl.exe",
        &[
            "-fsSL",
            "--connect-timeout",
            "3",
            "--max-time",
            "8",
            "-A",
            "WalkieRust",
            API,
        ],
    )?;
    pick(&json, env!("CARGO_PKG_VERSION"))
}

/// Descarga junto al `.exe` y verifica la huella. Devuelve el archivo listo.
fn download(rel: &Release) -> Option<PathBuf> {
    let new = std::env::current_exe().ok()?.with_extension("new");
    let path = new.to_str()?;
    system_tool(
        "curl.exe",
        &[
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "5",
            "--max-time",
            "180",
            "-o",
            path,
            &rel.url,
        ],
    )?;
    let out = system_tool("certutil.exe", &["-hashfile", path, "SHA256"])?;
    let ok = out
        .lines()
        .any(|l| l.replace(' ', "").trim().eq_ignore_ascii_case(&rel.sha256));
    if !ok {
        crate::log::error("actualización: la huella SHA-256 no coincide");
        let _ = std::fs::remove_file(&new);
        return None;
    }
    Some(new)
}

/// Actualización ya descargada y verificada: `(versión, archivo)`.
static READY: Mutex<Option<(String, PathBuf)>> = Mutex::new(None);
static RELAUNCH: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Busca al arrancar y luego cada 30 minutos, siempre en segundo plano.
pub fn start() {
    if !cfg!(windows) {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("old"));
    }
    let _ = std::thread::Builder::new()
        .name("actualizador".into())
        .spawn(|| loop {
            if let Some(rel) = check() {
                if let Some(file) = download(&rel) {
                    *READY.lock().unwrap() = Some((rel.version, file));
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(30 * 60));
        });
}

pub fn ready_version() -> Option<String> {
    READY.lock().unwrap().as_ref().map(|(v, _)| v.clone())
}

/// Cambia el `.exe` en disco. Windows permite renombrar un programa en marcha;
/// si algo falla se restaura el anterior. Después hay que cerrar la app.
pub fn install() -> std::io::Result<()> {
    let Some((_, new)) = READY.lock().unwrap().clone() else {
        return Ok(());
    };
    let exe = std::env::current_exe()?;
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old)?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(e);
    }
    *RELAUNCH.lock().unwrap() = Some(exe);
    Ok(())
}

/// Último paso antes de salir: abrir la versión nueva.
pub fn relaunch_if_installed() {
    if let Some(exe) = RELAUNCH.lock().unwrap().take() {
        if let Err(e) = std::process::Command::new(exe).arg("--actualizado").spawn() {
            crate::log::error(&format!("actualización: no se pudo reabrir ({e})"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordena_versiones() {
        let v = |s| parse_version(s).unwrap();
        assert!(v("0.12.0-beta2") > v("0.12.0-beta1"));
        assert!(v("0.12.0-beta10") > v("0.12.0-beta2"));
        assert!(v("0.12.0") > v("0.12.0-beta10"));
        assert!(v("v0.13.0-beta1") > v("0.12.0"));
    }

    #[test]
    fn elige_la_mas_nueva_con_huella() {
        let rel = |tag: &str, digest: &str| {
            format!(
                r#"{{"tag_name":"{tag}","draft":false,"assets":[{{"name":"WalkieRust-{tag}.exe","browser_download_url":"https://x/{tag}","digest":{digest}}}]}}"#
            )
        };
        let json = format!(
            "[{},{},{}]",
            rel("v0.9.0", "\"sha256:aa\""),
            rel("v0.13.0", "\"sha256:BB\""),
            rel("v0.14.0", "null")
        );
        let r = pick(&json, "0.12.0-beta1").unwrap();
        assert_eq!((r.version.as_str(), r.sha256.as_str()), ("0.13.0", "bb"));
        assert!(pick(&json, "0.13.0").is_none());
    }
}
