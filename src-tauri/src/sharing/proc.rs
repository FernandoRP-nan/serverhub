//! Arranque del Syncthing embebido (sidecar). Sin dependencias de Tauri.

use super::api::SyncClient;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};

#[cfg(windows)]
const BIN_NAME: &str = "syncthing.exe";
#[cfg(not(windows))]
const BIN_NAME: &str = "syncthing";

#[cfg(windows)]
const DEV_BIN: &str = "syncthing-x86_64-pc-windows-msvc.exe";
#[cfg(not(windows))]
const DEV_BIN: &str = "syncthing-x86_64-unknown-linux-gnu";

/// Tauri deja los sidecars junto al ejecutable (también en `tauri dev`, sin sufijo de plataforma);
/// como último recurso se usa la copia descargada en `src-tauri/binaries` (pruebas).
pub fn syncthing_binary() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let p = dir.join(BIN_NAME);
        if p.is_file() {
            return Ok(p);
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries").join(DEV_BIN);
    if dev.is_file() {
        return Ok(dev);
    }
    Err("No se encontró el componente de sincronización (Syncthing). Reinstala ServerHub.".into())
}

pub fn free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    l.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

pub fn spawn(binary: &Path, home: &Path, port: u16, key: &str) -> Result<Child, String> {
    std::fs::create_dir_all(home).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(binary);
    cmd.arg("serve")
        .arg("--home")
        .arg(home)
        .args(["--no-browser", "--no-restart", "--no-upgrade"])
        .arg(format!("--gui-address=http://127.0.0.1:{port}"))
        .arg(format!("--gui-apikey={key}"))
        .arg(format!("--log-file={}", home.join("syncthing.log").display()))
        .args(["--log-max-size=1048576", "--log-max-old-files=1"])
        .env("STNODEFAULTFOLDER", "1")
        .env("STNORESTART", "1")
        .env("STNOUPGRADE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::steam::configure(&mut cmd);
    cmd.spawn().map_err(|e| format!("No se pudo iniciar Syncthing: {e}"))
}

/// Espera a que la API responda (o a que el proceso muera).
pub async fn wait_ready(client: &SyncClient, child: &mut Child, timeout: Duration) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if client.ping().await {
            return Ok(());
        }
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!("Syncthing se cerró al arrancar ({st}); ¿hay otra copia usando la misma carpeta?"));
        }
        if tokio::time::Instant::now() > deadline {
            return Err("Syncthing no respondió a tiempo".into());
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}
