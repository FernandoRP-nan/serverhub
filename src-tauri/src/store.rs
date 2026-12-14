use crate::models::Config;
use crate::util::serverhub_root;
use std::fs;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Store {
    path: PathBuf,
    cfg: Mutex<Config>,
}

impl Store {
    pub fn default_path() -> PathBuf {
        serverhub_root().join("config.json")
    }

    /// Devuelve (store, existía_el_fichero).
    pub fn load(path: &Path) -> Result<(Self, bool), String> {
        let (cfg, existed) = match fs::read_to_string(path) {
            Ok(s) if !s.trim().is_empty() => (
                serde_json::from_str(&s).map_err(|e| format!("config.json inválido: {e}"))?,
                true,
            ),
            _ => (Config::default(), false),
        };
        Ok((
            Store {
                path: path.to_path_buf(),
                cfg: Mutex::new(cfg),
            },
            existed,
        ))
    }

    pub fn read<R>(&self, f: impl FnOnce(&Config) -> R) -> R {
        f(&self.cfg.lock().unwrap())
    }

    /// Modifica la configuración y la guarda si `f` devuelve Ok.
    pub fn write<R>(&self, f: impl FnOnce(&mut Config) -> Result<R, String>) -> Result<R, String> {
        let mut guard = self.cfg.lock().unwrap();
        let mut working = guard.clone();
        let r = f(&mut working)?;
        save(&self.path, &working)?;
        *guard = working;
        Ok(r)
    }
}

fn save(path: &Path, cfg: &Config) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        opts.mode(0o600);
        let mut f = opts.open(&tmp).map_err(|e| e.to_string())?;
        f.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
        f.sync_all().ok();
    }
    #[cfg(unix)]
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).ok();
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_reload_with_0600() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub/config.json");
        let (s, existed) = Store::load(&p).unwrap();
        assert!(!existed);
        s.write(|c| {
            c.import_attempted = true;
            Ok(())
        })
        .unwrap();
        #[cfg(unix)]
        let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        #[cfg(unix)]
        assert_eq!(mode, 0o600);
        let (s2, existed2) = Store::load(&p).unwrap();
        assert!(existed2);
        assert!(s2.read(|c| c.import_attempted));
    }
}
