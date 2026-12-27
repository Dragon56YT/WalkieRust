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
fn pick(json: &str, current: &str, bad: Option<&str>) -> Option<Release> {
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
        if ver <= cur
            || bad == Some(tag.trim_start_matches('v'))
            || best.as_ref().is_some_and(|(b, _)| ver <= *b)
        {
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
    let bad = std::env::current_exe()
        .ok()
        .and_then(|e| std::fs::read_to_string(e.with_extension("bad")).ok());
    pick(
        &json,
        env!("CARGO_PKG_VERSION"),
        bad.as_deref().map(str::trim),
    )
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
    let _ = std::thread::Builder::new()
        .name("actualizador".into())
        .spawn(|| {
            let started = std::time::Instant::now();
            let mut found = search();
            // Si aguanta 20 s abierta, la versión nueva se da por buena.
            std::thread::sleep(
                std::time::Duration::from_secs(20).saturating_sub(started.elapsed()),
            );
            confirm();
            while !found {
                std::thread::sleep(std::time::Duration::from_secs(30 * 60));
                found = search();
            }
        });
}

fn search() -> bool {
    let Some(rel) = check() else { return false };
    let Some(file) = download(&rel) else {
        return false;
    };
    *READY.lock().unwrap() = Some((rel.version, file));
    true
}

fn confirm() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("trial"));
        let _ = std::fs::remove_file(exe.with_extension("old"));
    }
}

/// Si la versión recién instalada no llegó a confirmarse en dos arranques,
/// vuelve la anterior. Se llama lo primero de todo en `main`.
pub fn rollback_if_broken() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let trial = exe.with_extension("trial");
    let Ok(text) = std::fs::read_to_string(&trial) else {
        return;
    };
    let (version, tries) = text.split_once(' ').unwrap_or((&text, "0"));
    let tries: u32 = tries.trim().parse().unwrap_or(0);
    let old = exe.with_extension("old");
    if tries < 2 || !old.exists() {
        let _ = std::fs::write(&trial, format!("{version} {}", tries + 1));
        return;
    }
    let broken = exe.with_extension("broken");
    let _ = std::fs::remove_file(&broken);
    if std::fs::rename(&exe, &broken).is_err() {
        return;
    }
    if std::fs::rename(&old, &exe).is_err() {
        let _ = std::fs::rename(&broken, &exe);
        return;
    }
    let _ = std::fs::write(exe.with_extension("bad"), version);
    let _ = std::fs::remove_file(&trial);
    // `--actualizado`: espera a que este proceso suelte la instancia única.
    if std::process::Command::new(&exe)
        .arg("--actualizado")
        .spawn()
        .is_ok()
    {
        std::process::exit(0);
    }
}

/// Cerrar con normalidad también cuenta como arranque bueno.
pub fn confirm_on_exit() {
    confirm();
}

pub fn ready_version() -> Option<String> {
    READY.lock().unwrap().as_ref().map(|(v, _)| v.clone())
}

/// Cambia el `.exe` en disco. Windows permite renombrar un programa en marcha;
/// si algo falla se restaura el anterior. Después hay que cerrar la app.
pub fn install() -> std::io::Result<()> {
    let Some((version, new)) = READY.lock().unwrap().clone() else {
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
    let _ = std::fs::write(exe.with_extension("trial"), format!("{version} 0"));
    *RELAUNCH.lock().unwrap() = Some(exe);
    Ok(())
}

/// Último paso antes de salir: abrir la versión nueva.
pub fn relaunch_if_installed() -> bool {
    if let Some(exe) = RELAUNCH.lock().unwrap().take() {
        if let Err(e) = std::process::Command::new(exe).arg("--actualizado").spawn() {
            crate::log::error(&format!("actualización: no se pudo reabrir ({e})"));
        }
        return true;
    }
    false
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
        let r = pick(&json, "0.12.0-beta1", None).unwrap();
        assert_eq!((r.version.as_str(), r.sha256.as_str()), ("0.13.0", "bb"));
        assert!(pick(&json, "0.13.0", None).is_none());
        // Una versión que ya falló no se vuelve a instalar.
        let r = pick(&json, "0.8.0", Some("0.13.0")).unwrap();
        assert_eq!(r.version, "0.9.0");
    }
}
