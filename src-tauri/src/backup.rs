//! Copias de seguridad de los mundos: automáticas (periódicas y al detener el servidor), manuales,
//! previas a actualizar o cambiar mods, y restauración en un clic. Funciona igual en todos los juegos.
//!
//! Cada copia es un `.zip` en `<ServerHub>/backups/<servidor>/` con lo mismo que se sincroniza con los
//! amigos (mundo, configuración, datos de plugins y mods) más los plugins `.jar`, para poder volver atrás.

use crate::cloud::index::is_synced_path;
use crate::commands::AppState;
use crate::models::ServerInstance;
use crate::safety::{self, BackupPolicy};
use crate::util::serverhub_root;
use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

type Res<T> = Result<T, String>;

const TICK: Duration = Duration::from_secs(5);
/// Las copias previas (actualizar, mods, restaurar) que se conservan en total.
const KEEP_PRE: usize = 10;
/// Dos cambios de mods seguidos comparten la copia previa si pasa menos de esto.
const PRE_MODS_REUSE_SECS: i64 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Auto,
    Manual,
    PreUpdate,
    PreMods,
    PreRestore,
}

impl Kind {
    fn token(self) -> &'static str {
        match self {
            Kind::Auto => "auto",
            Kind::Manual => "manual",
            Kind::PreUpdate => "preupdate",
            Kind::PreMods => "premods",
            Kind::PreRestore => "prerestore",
        }
    }
    fn parse(t: &str) -> Option<Kind> {
        Some(match t {
            "auto" => Kind::Auto,
            "manual" => Kind::Manual,
            "preupdate" => Kind::PreUpdate,
            "premods" => Kind::PreMods,
            "prerestore" => Kind::PreRestore,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupItem {
    /// Nombre del fichero (identifica la copia).
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub kind: Kind,
    pub note: String,
    pub size: u64,
}

#[derive(Debug, Serialize, Deserialize, Default)]
struct Meta {
    #[serde(default)]
    fp: String,
    #[serde(default)]
    note: String,
}

// ---------- qué se copia ----------

/// ¿Esta ruta (relativa a la carpeta de datos, con `/`) entra en la copia del servidor `n`?
pub fn included(rel: &str, n: &str) -> bool {
    if is_synced_path(rel, n) {
        return true;
    }
    // Plugins (.jar) de Minecraft: no se sincronizan con los amigos, pero sí se guardan para poder volver atrás.
    let segs: Vec<&str> = rel.split('/').collect();
    match segs.as_slice() {
        ["Worlds", d, "plugins", rest @ ..] if *d == n && !rest.is_empty() => {
            !rest.iter().any(|s| s.is_empty() || *s == "." || *s == ".." || s.contains(':') || s.contains('\\'))
                && (rest.last().is_some_and(|f| f.ends_with(".jar")))
        }
        _ => false,
    }
}

struct FileEntry {
    rel: String,
    path: PathBuf,
    size: u64,
    mtime: i64,
}

fn walk(base: &Path, dir: &Path, n: &str, out: &mut Vec<FileEntry>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        if ft.is_dir() {
            walk(base, &p, n, out);
        } else if ft.is_file() {
            let Ok(rel) = p.strip_prefix(base) else { continue };
            let rel = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/");
            if !included(&rel, n) {
                continue;
            }
            if let Ok(md) = e.metadata() {
                out.push(FileEntry { rel, path: p, size: md.len(), mtime: crate::cloud::index::mtime_ns(&md) });
            }
        }
    }
}

fn scan(data_dir: &Path, n: &str) -> Vec<FileEntry> {
    let mut v = Vec::new();
    for root in [format!("Worlds/{n}"), "Server".into(), "Saves/Multiplayer".into(), "db".into()] {
        let d = data_dir.join(&root);
        if d.is_dir() {
            walk(data_dir, &d, n, &mut v);
        }
    }
    v.sort_by(|a, b| a.rel.cmp(&b.rel));
    v
}

fn fingerprint(files: &[FileEntry]) -> String {
    let mut h = blake3::Hasher::new();
    for f in files {
        h.update(f.rel.as_bytes());
        h.update(&f.size.to_le_bytes());
        h.update(&f.mtime.to_le_bytes());
    }
    h.finalize().to_hex().to_string()
}

// ---------- carpeta y nombres ----------

pub fn backups_dir(id: &str) -> PathBuf {
    serverhub_root().join("backups").join(id)
}

const STAMP: &str = "%Y%m%d-%H%M%S";

fn parse_name(name: &str) -> Option<(DateTime<Utc>, Kind)> {
    let stem = name.strip_suffix(".zip")?;
    let (stamp, rest) = stem.split_once('_')?;
    let ts = NaiveDateTime::parse_from_str(stamp, STAMP).ok()?;
    let token = rest.split('-').next()?;
    Some((Utc.from_utc_datetime(&ts), Kind::parse(token)?))
}

fn safe_backup_name(name: &str) -> Res<&str> {
    crate::mods::safe_name(name)?;
    if parse_name(name).is_none() {
        return Err(format!("Nombre de copia no válido: {name}"));
    }
    Ok(name)
}

fn read_meta(path: &Path) -> Meta {
    let Ok(f) = fs::File::open(path) else { return Meta::default() };
    let Ok(z) = zip::ZipArchive::new(f) else { return Meta::default() };
    serde_json::from_slice(z.comment()).unwrap_or_default()
}

pub fn list_in(dir: &Path) -> Vec<BackupItem> {
    let mut v: Vec<BackupItem> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    let (created_at, kind) = parse_name(&name)?;
                    let md = e.metadata().ok()?;
                    Some(BackupItem { note: read_meta(&e.path()).note, name, created_at, kind, size: md.len() })
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.name.cmp(&a.name));
    v
}

// ---------- crear ----------

/// Crea una copia. `dedupe`: no hace nada si nada cambió desde la última copia.
pub fn create_in(dir: &Path, data_dir: &Path, n: &str, kind: Kind, note: &str, dedupe: bool) -> Res<Option<BackupItem>> {
    let files = scan(data_dir, n);
    if files.is_empty() {
        return if kind == Kind::Manual { Err("Todavía no hay mundo que copiar. Inicia el servidor al menos una vez.".into()) } else { Ok(None) };
    }
    let fp = fingerprint(&files);
    let existing = list_in(dir);
    if dedupe {
        if let Some(last) = existing.first() {
            if read_meta(&dir.join(&last.name)).fp == fp {
                return Ok(None);
            }
        }
    }
    fs::create_dir_all(dir).map_err(|e| format!("No se pudo crear la carpeta de copias: {e}"))?;
    let stamp = Utc::now().format(STAMP).to_string();
    let mut name = format!("{stamp}_{}.zip", kind.token());
    let mut i = 2;
    while dir.join(&name).exists() {
        name = format!("{stamp}_{}-{i}.zip", kind.token());
        i += 1;
    }
    let tmp = dir.join(format!("{name}.tmp"));
    let res = write_zip(&tmp, &files, &Meta { fp, note: note.to_string() });
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("No se pudo crear la copia: {e}"));
    }
    let path = dir.join(&name);
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })?;
    let (created_at, kind) = parse_name(&name).ok_or("nombre de copia inesperado")?;
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    Ok(Some(BackupItem { name, created_at, kind, note: note.to_string(), size }))
}

fn write_zip(tmp: &Path, files: &[FileEntry], meta: &Meta) -> Result<(), String> {
    let f = fs::File::create(tmp).map_err(|e| e.to_string())?;
    let mut z = zip::ZipWriter::new(std::io::BufWriter::new(f));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
    let mut buf = vec![0u8; 256 * 1024];
    for fe in files {
        // Con el servidor encendido un fichero puede desaparecer o estar en uso: se omite sin abortar la copia.
        let Ok(mut src) = fs::File::open(&fe.path) else { continue };
        z.start_file(fe.rel.as_str(), opts).map_err(|e| e.to_string())?;
        loop {
            let n = match src.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(_) => break,
            };
            z.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
    }
    z.set_comment(serde_json::to_string(meta).map_err(|e| e.to_string())?);
    let mut w = z.finish().map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}

// ---------- limpieza ----------

/// Nombres a borrar: de las automáticas se conservan `keep`; de las previas, `KEEP_PRE`; las manuales nunca.
pub fn prune_list(newest_first: &[BackupItem], keep: usize) -> Vec<String> {
    let mut auto = 0;
    let mut pre = 0;
    let mut out = Vec::new();
    for b in newest_first {
        match b.kind {
            Kind::Auto => {
                auto += 1;
                if auto > keep {
                    out.push(b.name.clone());
                }
            }
            Kind::Manual => {}
            _ => {
                pre += 1;
                if pre > KEEP_PRE {
                    out.push(b.name.clone());
                }
            }
        }
    }
    out
}

fn prune(dir: &Path, keep: usize) {
    for n in prune_list(&list_in(dir), keep) {
        let _ = fs::remove_file(dir.join(n));
    }
}

// ---------- restaurar ----------

pub fn restore_in(dir: &Path, name: &str, data_dir: &Path, n: &str) -> Res<()> {
    let name = safe_backup_name(name)?;
    let f = fs::File::open(dir.join(name)).map_err(|e| format!("No se pudo abrir la copia: {e}"))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("La copia está dañada: {e}"))?;
    // Se comprueba todo antes de tocar nada.
    let mut entries: Vec<(usize, PathBuf)> = Vec::new();
    for i in 0..z.len() {
        let e = z.by_index(i).map_err(|e| format!("La copia está dañada: {e}"))?;
        if e.is_dir() {
            continue;
        }
        let rel = e.name().to_string();
        if !included(&rel, n) || e.enclosed_name().is_none() {
            continue;
        }
        entries.push((i, data_dir.join(&rel)));
    }
    if entries.is_empty() {
        return Err("La copia no contiene archivos de este servidor.".into());
    }
    // El mundo actual se reemplaza por completo (lo que no está en la copia no debe quedar mezclado).
    for fe in scan(data_dir, n) {
        let _ = fs::remove_file(&fe.path);
    }
    for (i, dest) in entries {
        if let Some(p) = dest.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        let mut out = fs::File::create(&dest).map_err(|e| format!("No se pudo escribir {}: {e}", dest.display()))?;
        std::io::copy(&mut e, &mut out).map_err(|e| format!("No se pudo restaurar {}: {e}", dest.display()))?;
    }
    Ok(())
}

// ---------- estado compartido ----------

fn busy_set() -> &'static Mutex<HashSet<String>> {
    static B: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    B.get_or_init(Default::default)
}

pub fn is_busy(id: &str) -> bool {
    busy_set().lock().unwrap().contains(id)
}

struct BusyGuard(String);
impl BusyGuard {
    fn take(id: &str) -> Option<BusyGuard> {
        busy_set().lock().unwrap().insert(id.to_string()).then(|| BusyGuard(id.to_string()))
    }
}
impl Drop for BusyGuard {
    fn drop(&mut self) {
        busy_set().lock().unwrap().remove(&self.0);
    }
}

fn last_error() -> &'static Mutex<HashMap<String, String>> {
    static E: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    E.get_or_init(Default::default)
}

fn instance_of(app: &AppHandle, id: &str) -> Res<ServerInstance> {
    app.state::<AppState>().store.read(|c| c.instance(id).cloned())
}

/// Copia completa (bloqueante, en un hilo aparte). Devuelve None si no había nada nuevo que guardar.
async fn make(app: &AppHandle, id: &str, kind: Kind, note: &str, dedupe: bool) -> Res<Option<BackupItem>> {
    let inst = instance_of(app, id)?;
    let Some(_guard) = BusyGuard::take(id) else {
        return if kind == Kind::Auto { Ok(None) } else { Err("Ya hay una copia o restauración en curso de este servidor.".into()) };
    };
    let policy = safety::get(id).backup;
    let (dir, data, n, note) = (backups_dir(id), inst.data_dir.clone(), inst.server_name.clone(), note.to_string());
    let r = tokio::task::spawn_blocking(move || {
        let r = create_in(&dir, &data, &n, kind, &note, dedupe);
        if r.is_ok() {
            prune(&dir, policy.keep as usize);
        }
        r
    })
    .await
    .map_err(|e| e.to_string())?;
    match &r {
        Ok(_) => {
            last_error().lock().unwrap().remove(id);
        }
        Err(e) => {
            last_error().lock().unwrap().insert(id.to_string(), e.clone());
        }
    }
    r
}

/// Copia previa a un cambio (actualizar, mods). Un fallo no impide el cambio: se avisa en la consola.
pub async fn before(app: &AppHandle, id: &str, kind: Kind, note: &str) {
    let p = safety::get(id).backup;
    let wanted = match kind {
        Kind::PreUpdate => p.before_update,
        Kind::PreMods => p.before_mods,
        _ => false,
    };
    if !wanted {
        return;
    }
    if kind == Kind::PreMods {
        // Varios cambios seguidos de mods comparten la copia hecha antes del primero.
        let recent = list_in(&backups_dir(id)).iter().any(|b| b.kind == Kind::PreMods && (Utc::now() - b.created_at).num_seconds() < PRE_MODS_REUSE_SECS);
        if recent {
            return;
        }
    }
    let st = app.state::<AppState>();
    match make(app, id, kind, note, false).await {
        Ok(Some(_)) => st.procs.log(id, &format!("[ServerHub] Copia de seguridad hecha ({note}).")),
        Ok(None) => {}
        Err(e) => st.procs.log(id, &format!("[ServerHub] No se pudo hacer la copia previa: {e}")),
    }
}

/// Pide al juego que guarde el mundo antes de copiarlo con el servidor encendido.
async fn save_before_copy(app: &AppHandle, id: &str, provider: &str) {
    let cmd = match provider {
        "minecraft" => "save-all flush",
        "terraria" | "zomboid" => "save",
        _ => return,
    };
    let procs = app.state::<AppState>().procs.clone();
    if procs.send_command(id, cmd).await.is_ok() {
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
}

// ---------- vigilante: copias periódicas y al detener ----------

struct Track {
    active: bool,
    last: Instant,
}

pub fn spawn_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(20)).await;
        let mut tracks: HashMap<String, Track> = HashMap::new();
        loop {
            tick(&app, &mut tracks).await;
            tokio::time::sleep(TICK).await;
        }
    });
}

async fn tick(app: &AppHandle, tracks: &mut HashMap<String, Track>) {
    let st = app.state::<AppState>();
    let ids: Vec<(String, String)> = st.store.read(|c| c.instances.iter().map(|i| (i.id.clone(), i.provider.clone())).collect());
    tracks.retain(|k, _| ids.iter().any(|(i, _)| i == k));
    for (id, provider) in ids {
        let status = st.procs.status(&id);
        let active = status.is_active();
        let t = tracks.entry(id.clone()).or_insert(Track { active, last: Instant::now() });
        let was_active = t.active;
        t.active = active;
        let pol = safety::get(&id).backup;
        if !pol.enabled {
            t.last = Instant::now();
            continue;
        }
        if active && !was_active {
            t.last = Instant::now();
        }
        if was_active && !active {
            if pol.on_stop {
                let _ = make(app, &id, Kind::Auto, "Al detener el servidor", true).await;
            }
            continue;
        }
        let running = status == crate::process::ServerStatus::Running;
        if running && t.last.elapsed() >= Duration::from_secs(pol.interval_minutes as u64 * 60) {
            t.last = Instant::now();
            save_before_copy(app, &id, &provider).await;
            let _ = make(app, &id, Kind::Auto, "Copia periódica", true).await;
        }
    }
}

// ---------- comandos ----------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupsView {
    pub policy: BackupPolicy,
    pub items: Vec<BackupItem>,
    pub total_size: u64,
    pub folder: String,
    pub busy: bool,
    pub last_error: Option<String>,
    /// El servidor se comparte con amigos (la restauración se sube con el resto al encenderlo).
    pub shared: bool,
}

#[tauri::command]
pub fn get_backups(s: tauri::State<'_, AppState>, id: String) -> Res<BackupsView> {
    let shared = s.store.read(|c| c.instance(&id).map(|i| i.shared.is_some()))?;
    let dir = backups_dir(&id);
    let items = list_in(&dir);
    Ok(BackupsView {
        policy: safety::get(&id).backup,
        total_size: items.iter().map(|b| b.size).sum(),
        items,
        folder: dir.to_string_lossy().to_string(),
        busy: is_busy(&id),
        last_error: last_error().lock().unwrap().get(&id).cloned(),
        shared,
    })
}

#[tauri::command]
pub fn set_backup_policy(s: tauri::State<'_, AppState>, id: String, policy: BackupPolicy) -> Res<()> {
    s.store.read(|c| c.instance(&id).map(|_| ()))?;
    safety::update(&id, |p| p.backup = policy.sanitized())
}

#[tauri::command]
pub async fn create_backup(app: AppHandle, id: String, note: Option<String>) -> Res<()> {
    let st = app.state::<AppState>();
    let provider = st.store.read(|c| c.instance(&id).map(|i| i.provider.clone()))?;
    if st.procs.status(&id).is_active() {
        save_before_copy(&app, &id, &provider).await;
    }
    let note = note.map(|n| n.trim().chars().take(120).collect::<String>()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Copia manual".into());
    make(&app, &id, Kind::Manual, &note, false).await.map(|_| ())
}

#[tauri::command]
pub async fn restore_backup(app: AppHandle, id: String, name: String) -> Res<String> {
    let st = app.state::<AppState>();
    if st.procs.status(&id).is_active() {
        return Err("Detén el servidor antes de restaurar una copia.".into());
    }
    let name = safe_backup_name(&name)?.to_string();
    let inst = instance_of(&app, &id)?;
    let dir = backups_dir(&id);
    if !dir.join(&name).is_file() {
        return Err("La copia ya no existe.".into());
    }
    // Antes de reemplazar nada se guarda el estado actual, por si hay que volver atrás.
    make(&app, &id, Kind::PreRestore, "Antes de restaurar una copia", false).await?;
    let Some(_guard) = BusyGuard::take(&id) else { return Err("Ya hay una copia o restauración en curso de este servidor.".into()) };
    let (data, n) = (inst.data_dir.clone(), inst.server_name.clone());
    let r = tokio::task::spawn_blocking(move || restore_in(&dir, &name, &data, &n)).await.map_err(|e| e.to_string())?;
    r?;
    st.procs.log(&id, "[ServerHub] Copia de seguridad restaurada.");
    let shared = inst.shared.is_some();
    Ok(if shared {
        "Copia restaurada. Es un servidor compartido: para que los demás reciban esta versión, sube el mundo desde la pestaña Amigos.".into()
    } else {
        "Copia restaurada".into()
    })
}

#[tauri::command]
pub fn delete_backup(id: String, name: String) -> Res<()> {
    let name = safe_backup_name(&name)?;
    fs::remove_file(backups_dir(&id).join(name)).map_err(|e| format!("No se pudo borrar la copia: {e}"))
}

/// Borra las copias y ajustes de un servidor eliminado.
pub fn forget_instance(id: &str) {
    let _ = fs::remove_dir_all(backups_dir(id));
    safety::forget(id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(base: &Path, rel: &str, body: &str) {
        let p = base.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    #[test]
    fn what_is_included() {
        assert!(included("Worlds/s/world/level.dat", "s"));
        assert!(included("Worlds/s/server.properties", "s"));
        assert!(included("Worlds/s/plugins/Mi.jar", "s"));
        assert!(included("Worlds/s/plugins/Mi.jar.disabled", "s"));
        assert!(!included("Worlds/s/logs/latest.log", "s"));
        assert!(!included("Worlds/otro/world/level.dat", "s"));
        assert!(!included("Worlds/s/plugins/../x.jar", "s"));
        assert!(!included("Worlds/s/paper.jar", "s"));
        assert!(included("Saves/Multiplayer/s/map/1.bin", "s"));
        assert!(included("Server/s.ini", "s"));
        assert!(!included("Saves/Multiplayer/otro/x.bin", "s"));
    }

    #[test]
    fn names_roundtrip() {
        let (t, k) = parse_name("20261223-012714_premods-2.zip").unwrap();
        assert_eq!(k, Kind::PreMods);
        assert_eq!(t.format(STAMP).to_string(), "20261223-012714");
        assert!(parse_name("foo.zip").is_none());
        assert!(safe_backup_name("../20261223-012714_auto.zip").is_err());
    }

    #[test]
    fn create_dedupe_restore() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("data");
        let dir = d.path().join("bk");
        w(&data, "Worlds/s/world/level.dat", "uno");
        w(&data, "Worlds/s/plugins/A.jar", "jar");
        w(&data, "Worlds/s/logs/latest.log", "log");
        w(&data, "Worlds/s/paper.jar", "motor");
        let a = create_in(&dir, &data, "s", Kind::Auto, "x", true).unwrap().unwrap();
        // Sin cambios no se repite.
        assert!(create_in(&dir, &data, "s", Kind::Auto, "x", true).unwrap().is_none());
        w(&data, "Worlds/s/world/level.dat", "dos");
        fs::remove_file(data.join("Worlds/s/plugins/A.jar")).unwrap();
        w(&data, "Worlds/s/world/extra.dat", "sobra");
        restore_in(&dir, &a.name, &data, "s").unwrap();
        assert_eq!(fs::read_to_string(data.join("Worlds/s/world/level.dat")).unwrap(), "uno");
        assert_eq!(fs::read_to_string(data.join("Worlds/s/plugins/A.jar")).unwrap(), "jar");
        assert!(!data.join("Worlds/s/world/extra.dat").exists(), "lo que no estaba en la copia se quita");
        assert!(data.join("Worlds/s/logs/latest.log").exists() && data.join("Worlds/s/paper.jar").exists(), "lo ajeno no se toca");
    }

    #[test]
    fn manual_without_world_fails_and_auto_is_silent() {
        let d = tempfile::tempdir().unwrap();
        assert!(create_in(&d.path().join("bk"), d.path(), "s", Kind::Manual, "", false).is_err());
        assert!(create_in(&d.path().join("bk"), d.path(), "s", Kind::Auto, "", true).unwrap().is_none());
    }

    #[test]
    fn pruning_keeps_manual_and_limits_others() {
        let mk = |n: &str, k| BackupItem { name: n.into(), created_at: Utc::now(), kind: k, note: String::new(), size: 0 };
        let mut items = vec![];
        for i in 0..5 {
            items.push(mk(&format!("a{i}"), Kind::Auto));
        }
        items.push(mk("m", Kind::Manual));
        for i in 0..12 {
            items.push(mk(&format!("p{i}"), Kind::PreMods));
        }
        let del = prune_list(&items, 3);
        assert_eq!(del.iter().filter(|n| n.starts_with('a')).count(), 2);
        assert_eq!(del.iter().filter(|n| n.starts_with('p')).count(), 2);
        assert!(!del.contains(&"m".to_string()));
    }
}
