//! Bloqueo de anfitrión (`.serverhub/host.json`), estado de generación y `.stignore`.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Sin latido durante este tiempo, el bloqueo se considera abandonado.
pub const STALE_AFTER: Duration = Duration::seconds(180);
pub const HEARTBEAT_EVERY_SECS: u64 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostLock {
    pub host_device_id: String,
    pub host_name: String,
    pub started_at: DateTime<Utc>,
    pub heartbeat_at: DateTime<Utc>,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncState {
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub last_host_name: Option<String>,
    #[serde(default)]
    pub last_stopped_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockDecision {
    /// Nadie lo tiene.
    Free,
    /// Lo teníamos nosotros (p. ej. ServerHub se cerró de golpe).
    Ours,
    /// Otro dispositivo lo tiene y su latido es reciente.
    HeldByOther { name: String, since: DateTime<Utc> },
    /// Otro dispositivo lo tenía pero lleva demasiado sin latir.
    Stale { name: String, last_seen: DateTime<Utc> },
}

/// Decisión pura (con el reloj inyectado) sobre quién manda.
/// `host_connected`: Syncthing ve ahora mismo conectado al dispositivo anfitrión; en ese caso el
/// bloqueo cuenta como vivo aunque el latido sea viejo (relojes desajustados).
pub fn decide_lock(lock: Option<&HostLock>, my_id: &str, now: DateTime<Utc>, host_connected: bool) -> LockDecision {
    let Some(l) = lock else { return LockDecision::Free };
    if l.host_device_id == my_id {
        return LockDecision::Ours;
    }
    if !host_connected && now.signed_duration_since(l.heartbeat_at) > STALE_AFTER {
        LockDecision::Stale { name: l.host_name.clone(), last_seen: l.heartbeat_at }
    } else {
        LockDecision::HeldByOther { name: l.host_name.clone(), since: l.started_at }
    }
}

pub fn meta_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(".serverhub")
}

fn read_json<T: for<'de> Deserialize<'de>>(p: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

fn write_json<T: Serialize>(p: &Path, v: &T) -> Result<(), String> {
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
    fs::write(p, bytes).map_err(|e| format!("{}: {e}", p.display()))
}

pub fn read_lock(data_dir: &Path) -> Option<HostLock> {
    read_json(&meta_dir(data_dir).join("host.json"))
}

pub fn write_lock(data_dir: &Path, l: &HostLock) -> Result<(), String> {
    write_json(&meta_dir(data_dir).join("host.json"), l)
}

pub fn remove_lock(data_dir: &Path) {
    let _ = fs::remove_file(meta_dir(data_dir).join("host.json"));
}

pub fn read_state(data_dir: &Path) -> SyncState {
    read_json(&meta_dir(data_dir).join("state.json")).unwrap_or_default()
}

pub fn write_state(data_dir: &Path, s: &SyncState) -> Result<(), String> {
    write_json(&meta_dir(data_dir).join("state.json"), s)
}

/// Sube la generación tras una parada y apunta quién fue el último anfitrión.
pub fn bump_generation(data_dir: &Path, host_name: &str, now: DateTime<Utc>) -> Result<SyncState, String> {
    let mut s = read_state(data_dir);
    s.generation += 1;
    s.last_host_name = Some(host_name.to_string());
    s.last_stopped_at = Some(now);
    write_state(data_dir, &s)?;
    Ok(s)
}

/// Contenido de `.stignore`: solo se sincroniza lo imprescindible (el primer patrón que coincide gana).
pub fn stignore(server_name: &str) -> String {
    let n = server_name;
    let mut lines = vec![
        "// Generado por ServerHub: solo se sincroniza el mundo y su configuración.".to_string(),
        "!/.serverhub".into(),
        // Un patrón que coincide con una carpeta incluye también su contenido; por eso no se
        // incluyen /Server, /Saves ni /db enteras: solo lo que pertenece a este servidor.
        format!("!/Server/{n}*"),
        format!("!/Saves/Multiplayer/{n}"),
        format!("!/Saves/Multiplayer/{n}_player"),
        format!("!/db/{n}.db"),
    ];
    // Minecraft, Bedrock y Terraria (todo cuelga de Worlds/<servidor>).
    lines.extend(crate::providers::common::stignore_lines(n));
    lines.push("*".into());
    lines.push(String::new());
    lines.join("\n")
}

/// Ficheros `*.sync-conflict-*` (relativos a la carpeta), ignorando versiones antiguas.
pub fn find_conflicts(data_dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>, depth: usize) {
        if depth > 8 || out.len() >= 50 {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name == ".stversions" {
                continue;
            }
            let path = e.path();
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                walk(base, &path, out, depth + 1);
            } else if name.contains(".sync-conflict-") {
                out.push(
                    path.strip_prefix(base)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut out = Vec::new();
    walk(data_dir, data_dir, &mut out, 0);
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + secs, 0).unwrap()
    }
    fn lock(dev: &str, hb: i64) -> HostLock {
        HostLock {
            host_device_id: dev.into(),
            host_name: "Ana".into(),
            started_at: t(0),
            heartbeat_at: t(hb),
            generation: 3,
        }
    }

    #[test]
    fn lock_decisions() {
        assert_eq!(decide_lock(None, "ME", t(0), false), LockDecision::Free);
        assert_eq!(decide_lock(Some(&lock("ME", -9999)), "ME", t(0), false), LockDecision::Ours);
        assert_eq!(
            decide_lock(Some(&lock("OTRO", 100)), "ME", t(150), false),
            LockDecision::HeldByOther { name: "Ana".into(), since: t(0) }
        );
        // límite exacto: 180 s todavía es fresco
        assert!(matches!(decide_lock(Some(&lock("OTRO", 0)), "ME", t(180), false), LockDecision::HeldByOther { .. }));
        assert!(matches!(decide_lock(Some(&lock("OTRO", 0)), "ME", t(181), false), LockDecision::Stale { .. }));
        // un latido "del futuro" (reloj adelantado) cuenta como fresco
        assert!(matches!(decide_lock(Some(&lock("OTRO", 5000)), "ME", t(0), false), LockDecision::HeldByOther { .. }));
        // anfitrión conectado en Syncthing: vivo aunque el latido sea viejo
        assert!(matches!(decide_lock(Some(&lock("OTRO", 0)), "ME", t(9999), true), LockDecision::HeldByOther { .. }));
        // desconectado y sin latido reciente: abandonado
        assert!(matches!(decide_lock(Some(&lock("OTRO", 0)), "ME", t(9999), false), LockDecision::Stale { .. }));
    }

    #[test]
    fn generation_bump_and_lock_files() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read_state(d.path()).generation, 0);
        let s = bump_generation(d.path(), "Ana", t(10)).unwrap();
        assert_eq!(s.generation, 1);
        let s = bump_generation(d.path(), "Beto", t(20)).unwrap();
        assert_eq!((s.generation, s.last_host_name.as_deref()), (2, Some("Beto")));
        assert_eq!(read_state(d.path()).generation, 2);
        assert!(read_lock(d.path()).is_none());
        write_lock(d.path(), &lock("ME", 1)).unwrap();
        assert_eq!(read_lock(d.path()).unwrap().generation, 3);
        remove_lock(d.path());
        assert!(read_lock(d.path()).is_none());
    }

    #[test]
    fn stignore_content() {
        let s = stignore("mundo");
        let lines: Vec<&str> = s.lines().collect();
        assert!(lines.contains(&"!/Server/mundo*"));
        assert!(lines.contains(&"!/Saves/Multiplayer/mundo"));
        assert!(lines.contains(&"!/Saves/Multiplayer/mundo_player"));
        assert!(!lines.contains(&"!/Server"), "no se debe incluir la carpeta Server entera");
        assert!(lines.contains(&"!/db/mundo.db"));
        assert!(lines.contains(&"!/.serverhub"));
        // el comodín que ignora todo va el último
        assert_eq!(*lines.iter().rfind(|l| !l.is_empty()).unwrap(), "*");
        assert!(lines.iter().position(|l| *l == "*").unwrap() > lines.iter().position(|l| *l == "!/db/mundo.db").unwrap());
    }

    #[test]
    fn conflicts_found() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("Server")).unwrap();
        fs::create_dir_all(d.path().join(".stversions")).unwrap();
        fs::write(d.path().join("Server/a.sync-conflict-20260101-000000-ABC.ini"), "x").unwrap();
        fs::write(d.path().join(".stversions/b.sync-conflict-1"), "x").unwrap();
        fs::write(d.path().join("Server/a.ini"), "x").unwrap();
        assert_eq!(find_conflicts(d.path()), vec!["Server/a.sync-conflict-20260101-000000-ABC.ini"]);
    }
}
