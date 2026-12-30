//! Enlace rápido `walkie://` (Beta 5): abre invitaciones con un clic.
//!
//! Tres piezas, todas sin dependencias nuevas y sin coste en ejecución:
//! 1. `parse_walkie_url` — si Windows/otro lanzador nos pasa un enlace
//!    `walkie://...` como argumento, lo detecta (función pura, probable en tests).
//! 2. `register_protocol` (solo Windows) — registra el esquema en
//!    `HKCU\Software\Classes\walkie` apuntando a este `.exe`, para que un clic
//!    en un enlace abra la app. Escritura de usuario (sin permisos de admin),
//!    idempotente y falla en silencio si algo va mal.
//! 3. `single_instance` (solo Windows) — evita abrir la app dos veces por
//!    accidente (mutex con nombre); si ya existe, trae al frente la ventana
//!    viva. Si nos han llamado con un enlace `walkie://`, la segunda instancia
//!    SÍ se permite: su trabajo es entrar a la sala.

/// Busca un enlace `walkie://…` entre los argumentos de arranque.
/// Acepta mayúsculas/minúsculas en el esquema, comillas, espacios y `/` final.
pub fn parse_walkie_url(args: &[String]) -> Option<String> {
    for raw in args {
        let t = raw.trim().trim_matches('"').trim();
        if t.len() >= 9 {
            let lower = t.to_ascii_lowercase();
            if lower.starts_with("walkie://") {
                let rest = t[9..].trim_end_matches('/').trim();
                return Some(format!("walkie://{rest}"));
            }
        }
    }
    None
}

#[cfg(windows)]
mod win {
    extern "system" {
        fn RegCreateKeyExW(
            hkey: isize,
            lpsubkey: *const u16,
            reserved: u32,
            lpclass: *const u16,
            options: u32,
            samdesired: u32,
            secattrs: *const isize,
            phkresult: *mut isize,
            lpdwdisposition: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            hkey: isize,
            lpvaluename: *const u16,
            reserved: u32,
            dwtype: u32,
            lpdata: *const u8,
            cbdata: u32,
        ) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
        fn CreateMutexW(lpattribs: *const u8, binitialowner: i32, lpname: *const u16) -> isize;
        fn GetLastError() -> u32;
        fn FindWindowW(lpclassname: *const u16, lpwindowname: *const u16) -> isize;
        fn ShowWindow(hwnd: isize, ncmdshow: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
    }

    const HKEY_CURRENT_USER: isize = 0x8000_0001;
    const KEY_SET_VALUE: u32 = 0x0002;
    const KEY_CREATE_SUB_KEY: u32 = 0x0004;
    const REG_SZ: u32 = 1;
    const ERROR_ALREADY_EXISTS: u32 = 183;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0u16)).collect()
    }

    fn set_sz(hkey: isize, value_name: Option<&str>, data: &str) -> bool {
        // El búfer del nombre debe vivir hasta después de RegSetValueExW: con
        // `wide(n).as_ptr()` directo el puntero quedaba colgando.
        let name = value_name.map(wide);
        let name_ptr = name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr());
        let mut buf: Vec<u16> = data.encode_utf16().collect();
        buf.push(0);
        let bytes = buf.len() * 2;
        (unsafe {
            RegSetValueExW(
                hkey,
                name_ptr,
                0,
                REG_SZ,
                buf.as_ptr() as *const u8,
                bytes as u32,
            )
        } == 0)
    }

    fn open_or_create(parent: isize, subkey: &str) -> Option<isize> {
        let mut hk: isize = 0;
        let ok = unsafe {
            RegCreateKeyExW(
                parent,
                wide(subkey).as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE | KEY_CREATE_SUB_KEY,
                std::ptr::null(),
                &mut hk,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 && hk != 0 {
            Some(hk)
        } else {
            None
        }
    }
    /// Registramos `HKCU\Software\Classes\walkie` -> "este exe" "%1".
    /// Idempotente (se reescribe en cada arranque: si mueves el .exe, el
    /// enlace sigue funcionando). Cualquier fallo se ignora en silencio.
    pub fn register_protocol() {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let Some(exe_str) = exe.to_str() else { return };
        let cmd = format!("\"{exe_str}\" \"%1\"");
        let Some(root) = open_or_create(HKEY_CURRENT_USER, "Software\\Classes\\walkie") else {
            return;
        };
        set_sz(root, None, "URL:Protocolo WalkieRust");
        set_sz(root, Some("URL Protocol"), "");
        if let Some(shell) = open_or_create(root, "shell\\open\\command") {
            set_sz(shell, None, &cmd);
            unsafe { RegCloseKey(shell) };
        }
        unsafe { RegCloseKey(root) };
    }

    /// `true` si podemos seguir (primera instancia); `false` si ya hay otra
    /// (en ese caso traemos su ventana al frente y el llamador debe salir).
    pub fn single_instance() -> bool {
        let name = wide("Local\\WalkieRust.Instancia");
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        // El mutex vive mientras el proceso: no se cierra nunca a propósito.
        if handle != 0 && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            bring_front();
            return false;
        }
        true
    }

    fn bring_front() {
        // El título cambia cuando hay llamada activa: probar ambos.
        for name in ["WalkieRust", "WalkieRust — EN LLAMADA"] {
            let title = wide(name);
            let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
            if hwnd != 0 {
                unsafe {
                    ShowWindow(hwnd, 5); // SW_SHOW (si estaba en bandeja)
                    ShowWindow(hwnd, 9); // SW_RESTORE (si estaba minimizada)
                    SetForegroundWindow(hwnd);
                }
                return;
            }
        }
    }
}

#[cfg(windows)]
pub fn register_protocol() {
    win::register_protocol();
}

#[cfg(not(windows))]
pub fn register_protocol() {}

#[cfg(windows)]
pub fn single_instance() -> bool {
    win::single_instance()
}

#[cfg(not(windows))]
pub fn single_instance() -> bool {
    true
}

fn mailbox() -> std::path::PathBuf {
    crate::friends::data_dir().join("enlace.txt")
}

/// Una segunda apertura con enlace se lo deja a la app que ya está abierta.
pub fn hand_over(url: &str) {
    let _ = std::fs::write(mailbox(), url);
}

/// Recoge (y borra) el enlace pendiente, si es un `walkie://` válido.
pub fn take_handed_over() -> Option<String> {
    let path = mailbox();
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    parse_walkie_url(&[String::new(), text.trim().to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detecta_enlace_walkie_en_argumentos() {
        let args = vec!["WalkieRust.exe".to_string()];
        assert!(parse_walkie_url(&args).is_none());
        let args = vec![
            "WalkieRust.exe".to_string(),
            "walkie://7YQ2XKPB4F6M9R2TA".to_string(),
        ];
        assert_eq!(
            parse_walkie_url(&args).as_deref(),
            Some("walkie://7YQ2XKPB4F6M9R2TA")
        );
        // Esquema en mayúsculas, comillas y barra final: se normaliza.
        let args = vec![r#""WALKIE://ABC123DEF/""#.to_string()];
        assert_eq!(
            parse_walkie_url(&args).as_deref(),
            Some("walkie://ABC123DEF")
        );
    }
}
