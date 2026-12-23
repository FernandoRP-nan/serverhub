//! Ajustes de protección del mundo por servidor: copias automáticas y reinicio tras una caída.
//! Se guardan aparte de `config.json` (`safety.json`), solo de esta PC.

use crate::util::serverhub_root;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

pub const MIN_INTERVAL_MIN: u32 = 10;
pub const MAX_INTERVAL_MIN: u32 = 1440;
pub const MAX_KEEP: u32 = 100;
pub const MAX_ATTEMPTS: u32 = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupPolicy {
    /// Copias automáticas (periódicas y al detenerse).
    pub enabled: bool,
    /// Cada cuántos minutos mientras el servidor está encendido.
    pub interval_minutes: u32,
    /// Cuántas copias automáticas se conservan.
    pub keep: u32,
    /// Copia al detenerse o caerse el servidor.
    pub on_stop: bool,
    /// Copia antes de actualizar el servidor o cambiar de versión.
    pub before_update: bool,
    /// Copia antes de añadir, quitar o activar/desactivar mods.
    pub before_mods: bool,
}

impl Default for BackupPolicy {
    fn default() -> Self {
        BackupPolicy { enabled: true, interval_minutes: 60, keep: 10, on_stop: true, before_update: true, before_mods: true }
    }
}

impl BackupPolicy {
    pub fn sanitized(mut self) -> Self {
        self.interval_minutes = self.interval_minutes.clamp(MIN_INTERVAL_MIN, MAX_INTERVAL_MIN);
        self.keep = self.keep.clamp(1, MAX_KEEP);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RestartPolicy {
    /// Volver a iniciar el servidor si se cae.
    pub enabled: bool,
    /// Intentos seguidos antes de rendirse (se reinician si el servidor aguanta 10 min encendido).
    pub max_attempts: u32,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        RestartPolicy { enabled: true, max_attempts: 3 }
    }
}

impl RestartPolicy {
    pub fn sanitized(mut self) -> Self {
        self.max_attempts = self.max_attempts.clamp(1, MAX_ATTEMPTS);
        self
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Policies {
    pub backup: BackupPolicy,
    pub restart: RestartPolicy,
}

fn path() -> PathBuf {
    serverhub_root().join("safety.json")
}

fn cell() -> &'static Mutex<HashMap<String, Policies>> {
    static C: OnceLock<Mutex<HashMap<String, Policies>>> = OnceLock::new();
    C.get_or_init(|| {
        let m = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Mutex::new(m)
    })
}

pub fn get(id: &str) -> Policies {
    cell().lock().unwrap().get(id).cloned().unwrap_or_default()
}

pub fn update(id: &str, f: impl FnOnce(&mut Policies)) -> Result<(), String> {
    let mut g = cell().lock().unwrap();
    let mut p = g.get(id).cloned().unwrap_or_default();
    f(&mut p);
    g.insert(id.to_string(), p);
    let text = serde_json::to_string_pretty(&*g).map_err(|e| e.to_string())?;
    let p = path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

pub fn forget(id: &str) {
    let mut g = cell().lock().unwrap();
    if g.remove(id).is_some() {
        if let Ok(text) = serde_json::to_string_pretty(&*g) {
            let _ = std::fs::write(path(), text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_clamps() {
        let p = BackupPolicy { interval_minutes: 1, keep: 0, ..Default::default() }.sanitized();
        assert_eq!((p.interval_minutes, p.keep), (MIN_INTERVAL_MIN, 1));
        let p = BackupPolicy { interval_minutes: 99999, keep: 999, ..Default::default() }.sanitized();
        assert_eq!((p.interval_minutes, p.keep), (MAX_INTERVAL_MIN, MAX_KEEP));
        assert_eq!(RestartPolicy { enabled: true, max_attempts: 0 }.sanitized().max_attempts, 1);
        assert_eq!(RestartPolicy { enabled: true, max_attempts: 50 }.sanitized().max_attempts, MAX_ATTEMPTS);
        let q: Policies = serde_json::from_str("{}").unwrap();
        assert!(q.backup.enabled && q.restart.enabled);
    }
}
