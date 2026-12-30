//! Amigos, grupos y ajustes guardados en %APPDATA%\WalkieRust\amigos.json.
//! Escritura atómica (.tmp -> rename) y respaldo si un archivo está corrupto
//! para no perder nunca la lista de amigos.
//! Nunca se sube ni se muestra la clave secreta.

use crate::log;
use iroh::{EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Serialize, Deserialize)]
pub struct Friend {
    pub id: String, // EndpointId en texto
    pub name: String,
    #[serde(default = "one")]
    pub volume: f32, // 0..2
    #[serde(default)]
    pub muted: bool,
    // Beta 5 QoL
    #[serde(default)]
    pub fav: bool, // favorito: se fija arriba en la lista de amigos
    #[serde(default)]
    pub last_seen: u64, // epoch-seg de la última interacción (llamada, chat, entrada a sala…)
    #[serde(skip)]
    pub selected: bool, // selección de la interfaz, no se guarda
}

fn one() -> f32 {
    1.0
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub members: Vec<String>, // ids en texto
}

/// Una llamada reciente para «volver a llamar con un clic».
/// Solo guarda a quién llamaste y cuándo: nunca contenido de conversación.
#[derive(Clone, Serialize, Deserialize)]
pub struct RecentCall {
    pub ids: Vec<String>, // EndpointId en texto (a quién se llamó, sin contar contigo)
    pub when: u64,        // epoch-seg del final de la llamada
}

const MAX_RECENTS: usize = 6;

/// Resultado de la sonda «¿quién está?» (Beta 6 QoL): SOLO en memoria,
/// nunca se guarda a disco (ni IPs ni claves, solo conectado sí/no + rtt).
#[derive(Clone)]
pub struct ProbeInfo {
    pub online: bool,
    pub rtt_ms: u16,
    pub at: u64, // epoch-seg de la última sonda
}

/// Mapa de sondas por id de amigo (texto), compartido entre lógica e interfaz.
pub type Probes = Arc<Mutex<HashMap<String, ProbeInfo>>>;

/// Preset de audio con nombre (Beta 6 QoL): un puñado de ajustes de audio
/// con nombre propio, guardado en `amigos.json` junto al resto.
#[derive(Clone, Serialize, Deserialize)]
pub struct NamedPreset {
    pub name: String,
    pub mic_mode: u8,
    pub threshold: f32,
    pub ns_level: u8,
    pub ns_mix: f32,
    pub aec: bool,
    pub mic_gain: f32,
    pub master_vol: f32,
    pub sounds: f32,
    pub auto_level: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MicPreset {
    pub threshold: f32,
    pub mic_gain: f32,
    pub ns_level: u8,
    pub ns_mix: f32,
    pub aec: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Stored {
    #[serde(default)]
    pub my_name: String, // miniperfil: nombre visible al llamar o entrar en sala
    #[serde(default)]
    pub mic_mode: u8, // 0 abierto, 1 por voz, 2 pulsar
    #[serde(default = "def_threshold")]
    pub threshold: f32, // 0..1 (se mapea a amplitud)
    #[serde(default)]
    pub ptt_key: String, // "" = sin tecla
    #[serde(default)]
    pub mute_key: String,
    #[serde(default)]
    pub deafen_key: String,
    #[serde(default = "def_sounds")]
    pub sounds: f32, // 0..1
    #[serde(default)]
    pub aec: bool, // cancelación de eco (altavoces); apagado por defecto = 0 CPU/RAM
    #[serde(default)]
    pub ns_level: u8, // supresión de ruido: 0=off, 1=suave, 2=media, 3=alta
    #[serde(default = "one")]
    pub ns_mix: f32, // 0..1 mezcla wet/dry de supresión de ruido
    #[serde(default = "one")]
    pub mic_gain: f32, // 0..2 ganancia de micrófono
    #[serde(default = "one")]
    pub master_vol: f32, // 0..2 volumen maestro de la llamada
    #[serde(default)]
    pub dnd: bool, // "No molestar"
    #[serde(default = "def_ptt_tail")]
    pub ptt_tail_ms: u16, // cola al soltar PTT (0..400 ms)
    #[serde(default)]
    pub input: Option<String>, // None = predeterminado
    #[serde(default)]
    pub output: Option<String>,
    // Beta 3: suspensión, recordar silencio, límite de archivos y perfiles por micro
    #[serde(default = "def_true")]
    pub prevent_sleep: bool,
    #[serde(default)]
    pub remember_mute: bool,
    #[serde(default)]
    pub last_mic_muted: bool,
    #[serde(default = "def_max_file_mb")]
    pub max_file_mb: u32,
    #[serde(default)]
    pub per_mic: std::collections::HashMap<String, MicPreset>,
    // Beta 4: interfaz nueva MAREA, bandeja y overlay
    #[serde(default = "def_true")]
    pub chat_open: bool,
    #[serde(default = "def_chat_width")]
    pub chat_width: f32,
    #[serde(default)]
    pub confirm_leave: bool,
    #[serde(default = "def_true")]
    pub join_leave_sounds: bool,
    #[serde(default)]
    pub mute_notes_in_call: bool,
    #[serde(default = "def_true")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub overlay_enabled: bool,
    #[serde(default = "def_true")]
    pub show_tooltips: bool,
    #[serde(default)]
    pub win_w: u32,
    #[serde(default)]
    pub win_h: u32,
    #[serde(default)]
    pub win_x: i32,
    #[serde(default)]
    pub win_y: i32,
    // Beta 5 QoL
    #[serde(default = "def_true")]
    pub auto_level: bool, // igualar volúmenes entre personas (suave, sin amplificar ruido)
    #[serde(default)]
    pub ptt_toggle: bool, // PTT por pulsación: una pulsación abre, otra cierra
    #[serde(default)]
    pub recent: Vec<RecentCall>, // últimas llamadas (solo a quién y cuándo)
    // Beta 6 QoL
    #[serde(default)]
    pub always_on_top: bool, // ventana siempre encima (Win32 topmost)
    #[serde(default)]
    pub gaming_mode: bool, // modo juego: encima + overlay + compacto + avisos fuera
    #[serde(default)]
    pub show_advanced: bool, // ajustes: mostrar opciones avanzadas
    #[serde(default)]
    pub first_run_done: bool, // guía de primera vez ya vista
    #[serde(default)]
    pub presets: Vec<NamedPreset>, // presets de audio con nombre
    #[serde(default)]
    pub ov_corner: u8, // overlay: 0 sup-izq, 1 sup-der, 2 inf-izq, 3 inf-der
    #[serde(default = "def_ov_alpha")]
    pub ov_alpha: u8, // 40..255
    #[serde(default = "def_ov_scale")]
    pub ov_scale: u8, // 0 pequeño, 1 normal, 2 grande
    #[serde(default)]
    pub ov_monitor: u8, // 0 primario, 1 secundario (si existe)
    #[serde(default = "def_true")]
    pub ov_show_ping: bool,
    #[serde(default = "def_true")]
    pub ov_show_names: bool,
    #[serde(default)]
    pub ov_autohide: bool, // ocultar solo cuando nadie habla
    // Beta 0.11 · Modo Debug: mostrar el resumen de calidad al colgar
    // (solo tiene efecto con el Modo Debug activo; el propio modo no se
    // persiste: cada arranque arranca APAGADO, coste 0).
    #[serde(default)]
    pub dbg_auto_summary: bool,
    // Beta 0.11 · Fase 2: Sidetone (monitorización local de micrófono)
    #[serde(default)]
    pub side: bool, // apagado por defecto (coste 0)
    #[serde(default = "def_side_vol")]
    pub side_vol: f32, // 0..2 volumen propio
    #[serde(default = "def_true")]
    pub side_call_only: bool, // solo durante llamadas
    // Beta 0.11 · Fases 3–5: pantalla, cámara y audio de escritorio
    #[serde(default = "def_share_res")]
    pub share_res: u8, // 0..4 → 480p · 720p · 1080p · 1440p · 2160p
    #[serde(default = "def_share_fps")]
    pub share_fps: u8, // 15 · 30 · 60
    #[serde(default)]
    pub share_quality: u8, // 0 baja · 1 media · 2 alta
    #[serde(default = "def_true")]
    pub share_exclude: bool, // excluir WalkieRust de la captura (§1.1)
    #[serde(default = "def_desk_vol")]
    pub desk_vol: f32, // volumen del audio de escritorio recibido 0..2
    #[serde(default)]
    pub desk_muted: bool, // silenciar solo el escritorio (no la voz)
    #[serde(default)]
    pub last_cam: String, // última cámara usada (cuando aterrice MF)
    // 0.12.7: UI language ("en" default, "es" Spanish)
    #[serde(default = "def_lang")]
    pub lang: String,
}

fn def_lang() -> String {
    "en".into()
}

fn def_chat_width() -> f32 {
    290.0
}

fn def_true() -> bool {
    true
}

fn def_max_file_mb() -> u32 {
    25
}

fn def_threshold() -> f32 {
    0.4
}

fn def_sounds() -> f32 {
    0.6
}

fn def_ptt_tail() -> u16 {
    150
}

fn def_ov_alpha() -> u8 {
    232
}

fn def_ov_scale() -> u8 {
    1
}

fn def_side_vol() -> f32 {
    1.0
}

fn def_share_res() -> u8 {
    1 // 720p equilibrada por defecto (§1.3)
}

fn def_share_fps() -> u8 {
    30
}

fn def_desk_vol() -> f32 {
    1.0
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            my_name: String::new(),
            mic_mode: 0,
            threshold: 0.4,
            ptt_key: String::new(),
            mute_key: String::new(),
            deafen_key: String::new(),
            sounds: 0.6,
            aec: false,
            ns_level: 0,
            ns_mix: 1.0,
            mic_gain: 1.0,
            master_vol: 1.0,
            dnd: false,
            ptt_tail_ms: 150,
            input: None,
            output: None,
            prevent_sleep: true,
            remember_mute: false,
            last_mic_muted: false,
            max_file_mb: 25,
            per_mic: std::collections::HashMap::new(),
            chat_open: true,
            chat_width: 290.0,
            confirm_leave: false,
            join_leave_sounds: true,
            mute_notes_in_call: false,
            close_to_tray: true,
            overlay_enabled: false,
            show_tooltips: true,
            win_w: 1040,
            win_h: 680,
            win_x: -1,
            win_y: -1,
            auto_level: true,
            ptt_toggle: false,
            recent: Vec::new(),
            always_on_top: false,
            gaming_mode: false,
            show_advanced: false,
            first_run_done: false,
            presets: Vec::new(),
            ov_corner: 0,
            ov_alpha: 232,
            ov_scale: 1,
            ov_monitor: 0,
            ov_show_ping: true,
            ov_show_names: true,
            ov_autohide: false,
            dbg_auto_summary: false,
            side: false,
            side_vol: 1.0,
            side_call_only: true,
            share_res: 1,
            share_fps: 30,
            share_quality: 1,
            share_exclude: true,
            desk_vol: 1.0,
            desk_muted: false,
            last_cam: String::new(),
            lang: def_lang(),
        }
    }
}

impl RecentCall {
    /// Registra (o refresca) una llamada reciente en el almacén.
    /// Deduplica por mismo conjunto de gente y limita la lista a 6 entradas.
    fn upsert(recents: &mut Vec<RecentCall>, ids: Vec<String>, when: u64) {
        if ids.is_empty() {
            return;
        }
        let mut sorted = ids.clone();
        sorted.sort();
        recents.retain(|r| {
            let mut rids = r.ids.clone();
            rids.sort();
            rids != sorted
        });
        recents.insert(0, RecentCall { ids, when });
        recents.truncate(MAX_RECENTS);
    }
}

#[derive(Serialize, Deserialize, Default)]
pub struct Store {
    #[serde(default)]
    pub friends: Vec<Friend>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub settings: Stored,
}

pub fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("WalkieRust")
}

/// Carpeta Descargas del usuario (para informes y logs fáciles de encontrar).
/// Si no existe, usa `data_dir()`.
pub fn downloads_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let dl = PathBuf::from(profile).join("Downloads");
        if dl.is_dir() {
            return dl;
        }
    }
    data_dir()
}

impl Store {
    /// Carga `amigos.json`. Si está dañado, NO lo sobrescribe: lo aparta como
    /// `amigos.json.corrupto-<fecha>` y devuelve un aviso legible.
    pub fn load_checked() -> (Store, Option<String>) {
        Self::load_from_dir(&data_dir())
    }

    fn load_from_dir(dir: &Path) -> (Store, Option<String>) {
        let json_path = dir.join("amigos.json");
        if json_path.exists() {
            match std::fs::read_to_string(&json_path) {
                Ok(text) => match serde_json::from_str::<Store>(&text) {
                    Ok(s) => return (s, None),
                    Err(e) => {
                        let backup_name =
                            format!("amigos.json.corrupto-{}", log::ymd_hms(log::now_secs()));
                        let backup = dir.join(&backup_name);
                        let _ = std::fs::rename(&json_path, &backup);
                        let msg = format!(
                            "amigos.json estaba dañado ({e}). Guardé copia en {backup_name} y empecé con lista limpia."
                        );
                        log::error(&msg);
                        return (Store::default(), Some(msg));
                    }
                },
                Err(e) => {
                    let msg = format!("no pude leer amigos.json: {e}");
                    log::error(&msg);
                    return (Store::default(), Some(msg));
                }
            }
        }
        // Migración desde el formato antiguo de la consola (v0.2)
        let mut s = Store::default();
        if let Ok(text) = std::fs::read_to_string(dir.join("amigos.txt")) {
            for line in text.lines() {
                if let Some((name, id)) = line.split_once(' ') {
                    if id.parse::<EndpointId>().is_ok() {
                        s.friends.push(Friend {
                            id: id.to_string(),
                            name: name.to_string(),
                            volume: 1.0,
                            muted: false,
                            fav: false,
                            last_seen: 0,
                            selected: false,
                        });
                    }
                }
            }
        }
        (s, None)
    }

    pub fn save(&self) -> anyhow::Result<()> {
        #[cfg(test)]
        return Ok(()); // en tests nunca se escribe el almacén real
        #[cfg(not(test))]
        self.save_to_dir(&data_dir())
    }

    fn save_to_dir(&self, dir: &Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(dir)?;
        let final_path = dir.join("amigos.json");
        let tmp_path = dir.join("amigos.json.tmp");
        let data = serde_json::to_vec_pretty(self)?;
        {
            let mut f = std::fs::File::create(&tmp_path)?;
            f.write_all(&data)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp_path, &final_path)?;
        Ok(())
    }

    /// Guarda quién participó en una llamada que acaba de terminar
    /// (para «volver a la última llamada con un clic»).
    pub fn push_recent(&mut self, ids: Vec<String>) {
        let when = log::now_secs();
        RecentCall::upsert(&mut self.settings.recent, ids, when);
    }

    /// Marca cuándo fue la última vez que supimos de un amigo (presencia local).
    /// Mantiene la lista ordenada: favoritos arriba, luego los más recientes.
    pub fn touch_friend(&mut self, id: &EndpointId) {
        let s = id.to_string();
        if let Some(f) = self.friends.iter_mut().find(|f| f.id == s) {
            f.last_seen = log::now_secs();
        }
        self.sort_friends();
    }

    /// Ordenación inteligente de amigos (Beta 5 QoL): primero favoritos,
    /// luego los más recientes y por último alfabético. La selección viaja
    /// con cada amigo, así que el índice de la fila sigue siendo válido.
    pub fn sort_friends(&mut self) {
        self.friends.sort_by(|a, b| {
            b.fav
                .cmp(&a.fav)
                .then(b.last_seen.cmp(&a.last_seen))
                .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }

    /// Edita un grupo guardado (Beta 6 QoL): nuevo nombre y nueva lista de
    /// miembros (se ignoran ids que no sean amigos). Devuelve `false` si el
    /// grupo no existe o el nuevo nombre choca con otro grupo.
    pub fn edit_group(&mut self, old: &str, new_name: &str, members: Vec<String>) -> bool {
        let Some(pos) = self.groups.iter().position(|g| g.name == old) else {
            return false;
        };
        let clean: String = new_name.trim().chars().take(32).collect();
        if clean.is_empty() {
            return false;
        }
        if clean != old && self.groups.iter().any(|g| g.name == clean) {
            return false;
        }
        // Solo ids que siguen siendo amigos
        let valid: Vec<String> = members
            .into_iter()
            .filter(|m| self.friends.iter().any(|f| &f.id == m))
            .collect();
        if valid.is_empty() {
            return false;
        }
        self.groups[pos].name = clean;
        self.groups[pos].members = valid;
        true
    }

    pub fn name_for(&self, id: &EndpointId) -> String {
        let s = id.to_string();
        self.friends
            .iter()
            .find(|f| f.id == s)
            .map(|f| f.name.clone())
            .unwrap_or_else(|| s.chars().take(8).collect())
    }

    pub fn friend(&self, id: &EndpointId) -> Option<&Friend> {
        let s = id.to_string();
        self.friends.iter().find(|f| f.id == s)
    }
}

/// Secciones de Ajustes con sus palabras clave para el buscador (Beta 6 QoL).
/// El índice es el orden de la pantalla de Ajustes.
pub const SETTINGS_SECTIONS: [&str; 7] = [
    "perfil dispositivos nombre visible micro salida tono actualizar idioma espanol ingles profile devices name mic output tone refresh language english spanish",
    "microfono filtros voz umbral ptt cola ruido aec eco ganancia volumen igualar prueba satura microphone filters voice threshold tail noise suppression echo gain volume leveler test sidetone",
    "atajos tecla pulsar hablar silenciar ensordecer alternativo hotkeys key push talk mute deafen toggle",
    "presets juego charla noche guardar borrar game chat night save delete",
    "overlay juego esquina opacidad tamano monitor auto-ocultar nombres ping corner opacity size autohide names gaming",
    "comportamiento bandeja suspender confirmar sonidos avisos ayuda archivo molestar behavior tray sleep confirm sounds notifications tooltips file limit dnd",
    "diagnostico copia informe exportar importar restablecer debug diagnostics backup report export import reset wizard",
];

fn normalize_search(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => Some('a'),
            'é' | 'è' | 'ë' | 'ê' => Some('e'),
            'í' | 'ì' | 'ï' | 'î' => Some('i'),
            'ó' | 'ò' | 'ö' | 'ô' => Some('o'),
            'ú' | 'ù' | 'ü' | 'û' => Some('u'),
            'ñ' => Some('n'),
            c if c.is_alphanumeric() || c == ' ' => Some(c),
            _ => None,
        })
        .collect()
}

/// ¿Qué secciones de Ajustes encajan con la búsqueda? (minúsculas y sin acentos).
/// Una sección encaja si alguna palabra clave contiene la consulta o viceversa.
pub fn settings_sections(query: &str) -> [bool; 7] {
    let q = normalize_search(query);
    if q.is_empty() {
        return [true; 7];
    }
    let mut out = [false; 7];
    for (i, keys) in SETTINGS_SECTIONS.iter().enumerate() {
        let norm = normalize_search(keys);
        if norm
            .split_whitespace()
            .any(|k| k.contains(&q) || q.contains(k))
        {
            out[i] = true;
        }
    }
    out
}

/// Identidad fija: la SecretKey de iroh se guarda una vez y no sale de ahí.
pub fn load_key() -> anyhow::Result<SecretKey> {
    let path = data_dir().join("identidad.key");
    if path.exists() {
        let bytes: [u8; 32] = std::fs::read(&path)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("identidad.key dañado"))?;
        return Ok(SecretKey::from_bytes(&bytes));
    }
    let key = SecretKey::generate();
    std::fs::create_dir_all(data_dir())?;
    save_key_to_dir(&data_dir(), &key)?;
    Ok(key)
}

fn save_key_to_dir(dir: &Path, key: &SecretKey) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("identidad.key");
    let tmp = dir.join("identidad.key.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&key.to_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Copia de seguridad portable: amigos, grupos, ajustes e identidad (SECRETA).
#[derive(Serialize, Deserialize)]
struct BackupFile {
    version: u8,
    secret_key_hex: String,
    store: Store,
}

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn from_hex_32(hex: &str) -> anyhow::Result<[u8; 32]> {
    let h = hex.trim();
    if h.len() != 64 {
        anyhow::bail!("clave en backup inválida");
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16)
            .map_err(|_| anyhow::anyhow!("hexadecimal inválido en backup"))?;
    }
    Ok(out)
}

impl Store {
    /// Exporta amigos, grupos, ajustes y `identidad.key` a un archivo en Descargas.
    pub fn export_backup_to(&self, path: &Path, key: &SecretKey) -> anyhow::Result<()> {
        let backup = BackupFile {
            version: 1,
            secret_key_hex: to_hex(&key.to_bytes()),
            store: Store {
                friends: self.friends.clone(),
                groups: self.groups.clone(),
                settings: self.settings.clone(),
            },
        };
        let data = serde_json::to_vec_pretty(&backup)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("tmp");
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&data)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Importa una copia de seguridad: hace respaldo `.bak` de lo actual antes de sobrescribir.
    pub fn import_backup_from(
        path: &Path,
        target_dir: &Path,
    ) -> anyhow::Result<(Store, SecretKey)> {
        let text = std::fs::read_to_string(path)?;
        let parsed: BackupFile = serde_json::from_str(&text)
            .map_err(|e| anyhow::anyhow!("backup dañado o formato desconocido: {e}"))?;
        if parsed.version != 1 {
            anyhow::bail!("versión de backup no soportada: {}", parsed.version);
        }
        let key_bytes = from_hex_32(&parsed.secret_key_hex)?;
        let key = SecretKey::from_bytes(&key_bytes);

        std::fs::create_dir_all(target_dir)?;
        let stamp = log::ymd_hms(log::now_secs());
        let old_json = target_dir.join("amigos.json");
        if old_json.exists() {
            let _ = std::fs::copy(
                &old_json,
                target_dir.join(format!("amigos.json.bak-{stamp}")),
            );
        }
        let old_key = target_dir.join("identidad.key");
        if old_key.exists() {
            let _ = std::fs::copy(
                &old_key,
                target_dir.join(format!("identidad.key.bak-{stamp}")),
            );
        }
        parsed.store.save_to_dir(target_dir)?;
        save_key_to_dir(target_dir, &key)?;
        Ok((parsed.store, key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("walkierust_test_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn recent_calls_upsert_dedupe_and_cap() {
        let id_a = SecretKey::generate().public().to_string();
        let id_b = SecretKey::generate().public().to_string();
        let mut s = Store::default();
        s.push_recent(vec![id_a.clone()]);
        s.push_recent(vec![id_b.clone()]);
        assert_eq!(s.settings.recent.len(), 2);
        assert_eq!(
            s.settings.recent[0].ids,
            vec![id_b.clone()],
            "la más reciente arriba"
        );
        // repetir a la misma gente refresca, no duplica
        s.push_recent(vec![id_b.clone()]);
        assert_eq!(s.settings.recent.len(), 2, "misma gente no se duplica");
        // la llamada conjunta es OTRA llamada distinta (set ≠) → se apunta
        s.push_recent(vec![id_a.clone(), id_b.clone()]);
        assert_eq!(s.settings.recent.len(), 3);
        // ...y el mismo conjunto en otro orden no vuelve a duplicarse
        s.push_recent(vec![id_b.clone(), id_a.clone()]);
        assert_eq!(
            s.settings.recent.len(),
            3,
            "set idéntico en otro orden no se duplica"
        );
        // vacío no se apunta (p. ej. llamada que nadie contestó)
        s.push_recent(Vec::new());
        assert_eq!(s.settings.recent.len(), 3);
        // máximo 6 entradas
        for _ in 0..8 {
            let id = SecretKey::generate().public().to_string();
            s.push_recent(vec![id]);
        }
        assert!(s.settings.recent.len() <= 6);
    }

    #[test]
    fn favorites_and_last_seen_ordering() {
        let mut s = Store::default();
        let id_a = SecretKey::generate().public().to_string();
        let id_b = SecretKey::generate().public().to_string();
        let id_c = SecretKey::generate().public().to_string();
        s.friends.push(Friend {
            id: id_a.clone(),
            name: "Zeta".into(),
            volume: 1.0,
            muted: false,
            fav: false,
            last_seen: 100,
            selected: false,
        });
        s.friends.push(Friend {
            id: id_b.clone(),
            name: "Ana".into(),
            volume: 1.0,
            muted: false,
            fav: false,
            last_seen: 50,
            selected: false,
        });
        s.friends.push(Friend {
            id: id_c.clone(),
            name: "Berta".into(),
            volume: 1.0,
            muted: false,
            fav: false,
            last_seen: 0,
            selected: false,
        });
        s.sort_friends();
        // favoritos no, sin "visto": orden por lo más reciente y luego alfabético
        assert_eq!(s.friends[0].name, "Zeta");
        assert_eq!(s.friends[1].name, "Ana");
        assert_eq!(s.friends[2].name, "Berta");
        // un favorito se dispara arriba aunque sea el más viejo
        s.friends[1].fav = true;
        s.sort_friends();
        assert_eq!(s.friends[0].name, "Ana");
        // touch_friend reordena al toparlo
        let c: EndpointId = id_c.parse().unwrap();
        s.friends[0].last_seen = 0; // el favorito se queda arriba igualmente
        s.touch_friend(&c);
        assert!(s.friends[0].name == "Ana", "favorito siempre arriba");
        assert!(
            s.friends.iter().position(|f| f.name == "Berta").unwrap()
                < s.friends.iter().position(|f| f.name == "Zeta").unwrap(),
            "Berta recién vista sube sobre Zeta"
        );
    }

    #[test]
    fn recent_calls_survive_save_and_load() {
        let dir = temp_dir("recientes");
        let id_a = SecretKey::generate().public().to_string();
        let mut s = Store::default();
        s.push_recent(vec![id_a.clone()]);
        s.settings.auto_level = false;
        s.settings.ptt_toggle = true;
        s.save_to_dir(&dir).unwrap();
        let (loaded, _) = Store::load_from_dir(&dir);
        assert_eq!(loaded.settings.recent.len(), 1);
        assert_eq!(loaded.settings.recent[0].ids, vec![id_a]);
        assert!(!loaded.settings.auto_level);
        assert!(loaded.settings.ptt_toggle);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edit_group_renames_and_replaces_members() {
        let id_a = SecretKey::generate().public().to_string();
        let id_b = SecretKey::generate().public().to_string();
        let id_c = SecretKey::generate().public().to_string();
        let mut s = Store::default();
        for (id, name) in [
            (id_a.clone(), "Ana"),
            (id_b.clone(), "Berta"),
            (id_c.clone(), "Clara"),
        ] {
            s.friends.push(Friend {
                id,
                name: name.to_string(),
                volume: 1.0,
                muted: false,
                fav: false,
                last_seen: 0,
                selected: false,
            });
        }
        s.groups.push(crate::friends::Group {
            name: "Equipo".into(),
            members: vec![id_a.clone(), id_b.clone()],
        });

        // renombrar + cambiar miembros (id_c nuevo, y un id inventado se ignora)
        assert!(s.edit_group(
            "Equipo",
            "Pandilla",
            vec![id_a.clone(), id_c.clone(), "ESTE-NO-EXISTE".into()]
        ));
        let g = s.groups.iter().find(|g| g.name == "Pandilla").unwrap();
        assert_eq!(g.members.len(), 2, "el id desconocido se ignora");
        assert!(g.members.contains(&id_c));

        // nombre que choca con otro grupo → rechazado
        s.groups.push(crate::friends::Group {
            name: "Otro".into(),
            members: vec![id_a.clone()],
        });
        assert!(!s.edit_group("Pandilla", "Otro", vec![id_a.clone()]));
        // grupo inexistente o sin miembros válidos → rechazado
        assert!(!s.edit_group("Nada", "X", vec![id_a.clone()]));
        assert!(!s.edit_group("Pandilla", "Solo", Vec::new()));
    }

    #[test]
    fn presets_save_load_and_delete() {
        let dir = temp_dir("presets");
        let mut s = Store::default();
        s.settings.presets.push(NamedPreset {
            name: "Nocturno".into(),
            mic_mode: 1,
            threshold: 0.3,
            ns_level: 2,
            ns_mix: 0.8,
            aec: true,
            mic_gain: 1.2,
            master_vol: 0.6,
            sounds: 0.3,
            auto_level: true,
        });
        s.settings.first_run_done = true;
        s.settings.ov_corner = 3;
        s.settings.ov_alpha = 180;
        s.settings.ov_scale = 2;
        s.settings.ov_autohide = true;
        s.save_to_dir(&dir).unwrap();
        let (loaded, _) = Store::load_from_dir(&dir);
        assert_eq!(loaded.settings.presets.len(), 1);
        assert_eq!(loaded.settings.presets[0].name, "Nocturno");
        assert_eq!(loaded.settings.presets[0].master_vol, 0.6);
        assert!(loaded.settings.first_run_done);
        assert_eq!(loaded.settings.ov_corner, 3);
        assert_eq!(loaded.settings.ov_alpha, 180);
        assert_eq!(loaded.settings.ov_scale, 2);
        assert!(loaded.settings.ov_autohide);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_sections_search_matches() {
        // sin consulta: todo visible
        assert!(settings_sections("").iter().all(|v| *v));
        assert!(settings_sections("   ").iter().all(|v| *v));
        // "eco" → sección de micrófono/filtros
        let r = settings_sections("eco");
        assert!(r[1], "eco está en MICRÓFONO Y FILTROS");
        assert!(!r[0] && !r[5]);
        // "overlay" → su propia sección (y la de comportamiento no)
        let r = settings_sections("overlay");
        assert!(r[4]);
        // "tecla" → atajos; "presets" → presets; "diagnostico" (sin tilde) → diagnóstico
        assert!(settings_sections("tecla")[2]);
        assert!(settings_sections("presets")[3]);
        assert!(settings_sections("diagnostico")[6]);
        // "no molestar" (con espacios y mayúsculas) → comportamiento
        assert!(settings_sections("No molestar")[5]);
        // palabreja que no existe → nada visible
        assert!(settings_sections("zzzz").iter().all(|v| !*v));
    }

    #[test]
    fn atomic_save_and_load_roundtrip() {
        let dir = temp_dir("roundtrip");
        let id = SecretKey::generate().public().to_string();
        let mut s = Store::default();
        s.friends.push(Friend {
            id: id.clone(),
            name: "Pepe".into(),
            volume: 1.25,
            muted: false,
            fav: false,
            last_seen: 0,
            selected: true,
        });
        s.save_to_dir(&dir).unwrap();
        assert!(!dir.join("amigos.json.tmp").exists());

        let (loaded, warn) = Store::load_from_dir(&dir);
        assert!(warn.is_none());
        assert_eq!(loaded.friends.len(), 1);
        assert_eq!(loaded.friends[0].name, "Pepe");
        assert_eq!(loaded.friends[0].id, id);
        assert!(!loaded.friends[0].selected); // skip
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_json_is_backed_up_not_lost() {
        let dir = temp_dir("corrupt");
        std::fs::write(dir.join("amigos.json"), "{esto no es json").unwrap();

        let (loaded, warn) = Store::load_from_dir(&dir);
        assert!(warn.is_some());
        assert!(loaded.friends.is_empty());
        assert!(!dir.join("amigos.json").exists());

        let has_backup = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("amigos.json.corrupto-")
            });
        assert!(has_backup);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_export_and_import_preserves_identity_and_friends() {
        let dir = temp_dir("backup_src");
        let dst = temp_dir("backup_dst");
        let key = SecretKey::generate();
        let friend_id = SecretKey::generate().public().to_string();

        let mut s = Store::default();
        s.settings.my_name = "Dragon56YT".into();
        s.friends.push(Friend {
            id: friend_id.clone(),
            name: "Colega".into(),
            volume: 1.5,
            muted: false,
            fav: false,
            last_seen: 0,
            selected: false,
        });
        let backup_path = dir.join("WalkieRust_backup_test.json");
        s.export_backup_to(&backup_path, &key).unwrap();

        let (restored, restored_key) = Store::import_backup_from(&backup_path, &dst).unwrap();
        assert_eq!(restored_key.public(), key.public());
        assert_eq!(restored.settings.my_name, "Dragon56YT");
        assert_eq!(restored.friends.len(), 1);
        assert_eq!(restored.friends[0].id, friend_id);

        // Un archivo corrupto debe rechazarse sin panics
        let bad = dir.join("bad.json");
        std::fs::write(&bad, "no json").unwrap();
        assert!(Store::import_backup_from(&bad, &dst).is_err());

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dst);
    }

    #[test]
    fn settings_search_normalizes_accents() {
        assert!(settings_sections("micrófono")[1]);
        assert!(settings_sections("MICRÓFONO")[1]);
        assert!(settings_sections("diagnóstico")[6]);
        assert!(settings_sections("tamaño")[4]);
    }
}
