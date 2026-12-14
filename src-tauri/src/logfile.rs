//! Registro persistente por instancia: <datos de ServerHub>/logs/<id>.log (rota a 5 MB, conserva un .1).
use crate::util::serverhub_root;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const MAX_BYTES: u64 = 5 * 1024 * 1024;

pub fn logs_dir() -> PathBuf {
    serverhub_root().join("logs")
}

/// Ruta del log de una instancia (el id se sanea para no salir del directorio).
pub fn log_path(id: &str) -> PathBuf {
    let safe: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    logs_dir().join(format!("{safe}.log"))
}

pub struct LogWriter {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    max: u64,
}

impl LogWriter {
    pub fn new(path: PathBuf) -> Self {
        Self::with_max(path, MAX_BYTES)
    }

    pub fn with_max(path: PathBuf, max: u64) -> Self {
        LogWriter { path, file: None, size: 0, max }
    }

    fn open(&mut self) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let f = OpenOptions::new().create(true).append(true).open(&self.path)?;
        self.size = f.metadata().map(|m| m.len()).unwrap_or(0);
        self.file = Some(f);
        Ok(())
    }

    fn rotate(&mut self) -> std::io::Result<()> {
        self.file = None;
        let mut old = self.path.clone().into_os_string();
        old.push(".1");
        let _ = std::fs::remove_file(Path::new(&old));
        std::fs::rename(&self.path, Path::new(&old))?;
        self.open()
    }

    pub fn write_line(&mut self, line: &str) {
        let _ = self.try_write(line);
    }

    fn try_write(&mut self, line: &str) -> std::io::Result<()> {
        if self.file.is_none() {
            self.open()?;
        }
        if self.size >= self.max {
            self.rotate()?;
        }
        let data = format!("{line}\n");
        if let Some(f) = self.file.as_mut() {
            f.write_all(data.as_bytes())?;
            self.size += data.len() as u64;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_and_rotates() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("logs").join("a.log");
        let mut w = LogWriter::with_max(p.clone(), 20);
        w.write_line("0123456789");
        w.write_line("abcdefghij");
        w.write_line("third");
        let cur = std::fs::read_to_string(&p).unwrap();
        assert_eq!(cur, "third\n");
        let old = std::fs::read_to_string(d.path().join("logs").join("a.log.1")).unwrap();
        assert_eq!(old, "0123456789\nabcdefghij\n");
    }

    #[test]
    fn id_is_sanitized() {
        assert!(log_path("../x/y").ends_with("logs/___x_y.log"));
    }
}
