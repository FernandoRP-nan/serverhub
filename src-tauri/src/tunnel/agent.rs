//! Agente de playit (sidecar `playit`, el demonio `playitd` de playit-agent 2.x) en segundo plano.
//! Se lanza con `--secret-path` y su salida de log (stderr) se interpreta para saber si el túnel está listo.

use std::path::{Path, PathBuf};

#[cfg(windows)]
const BIN_NAME: &str = "playit.exe";
#[cfg(not(windows))]
const BIN_NAME: &str = "playit";

#[cfg(windows)]
const DEV_BIN: &str = "playit-x86_64-pc-windows-msvc.exe";
#[cfg(not(windows))]
const DEV_BIN: &str = "playit-x86_64-unknown-linux-gnu";

/// Igual que Syncthing: junto al ejecutable (instalado) o, en pruebas, en `src-tauri/binaries`.
pub fn binary() -> Result<PathBuf, String> {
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
    Err("No se encontró el componente del túnel (playit). Reinstala ServerHub.".into())
}

/// Lo que dice una línea del log del agente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// Conectado con playit y con túneles activos.
    Ready,
    /// Conectado pero el túnel aún no está asignado.
    Pending,
    /// Problema que el usuario debe conocer.
    Problem(String),
}

fn field(line: &str, key: &str) -> Option<u32> {
    let i = line.find(&format!(" {key}="))?;
    line[i + key.len() + 2..].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// Interpreta una línea de log de `playitd` (formato `tracing`: `... INFO playitd::daemon: mensaje campo=valor`).
pub fn classify(line: &str) -> Option<Line> {
    if line.contains("playit connected; tunnels loaded") || line.contains("playit tunnel state updated") {
        let total = field(line, "tunnel_count").unwrap_or(0);
        let disabled = field(line, "disabled_tunnel_count").unwrap_or(0);
        if total == 0 {
            return Some(Line::Pending);
        }
        if disabled >= total {
            return Some(Line::Problem("playit desactivó el túnel (límite o plan de tu cuenta de playit)".into()));
        }
        return Some(Line::Ready);
    }
    if line.contains("configured agent secret is no longer valid") {
        return Some(Line::Problem("la clave de playit ya no es válida: vuelve a vincular la cuenta".into()));
    }
    if line.contains("agent disabled because the account is over the agent limit") {
        return Some(Line::Problem("tu cuenta de playit superó el límite de agentes; borra alguno en playit.gg".into()));
    }
    if line.contains("failed to start playit agent") {
        let detail = line.split_once("message=").map(|(_, r)| r.split(" retry_in_secs").next().unwrap_or(r).trim().trim_matches('"').to_string()).unwrap_or_default();
        return Some(Line::Problem(if detail.is_empty() { "no se pudo iniciar el agente de playit (se reintentará)".into() } else { format!("no se pudo iniciar el agente de playit: {detail}") }));
    }
    if line.contains("playit agent stopped unexpectedly") {
        return Some(Line::Problem("el agente de playit se detuvo y se reintentará".into()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_pending_and_disabled() {
        let ok = "2026-12-14T10:00:00Z  INFO playitd::daemon: playit connected; tunnels loaded agent_id=abc tunnel_count=1 pending_tunnel_count=0 disabled_tunnel_count=0 account_status=\"verified\"";
        assert_eq!(classify(ok), Some(Line::Ready));
        assert_eq!(classify(&ok.replace("connected; tunnels loaded", "tunnel state updated")), Some(Line::Ready));
        assert_eq!(classify(&ok.replace("tunnel_count=1 pending", "tunnel_count=0 pending")), Some(Line::Pending));
        let off = ok.replace("disabled_tunnel_count=0", "disabled_tunnel_count=1");
        assert!(matches!(classify(&off), Some(Line::Problem(m)) if m.contains("desactiv")));
    }

    #[test]
    fn problems() {
        assert!(matches!(classify("WARN configured agent secret is no longer valid error=X"), Some(Line::Problem(m)) if m.contains("vuelve a vincular")));
        assert!(matches!(classify("ERROR failed to start playit agent error=Foo message=Sin red retry_in_secs=5"), Some(Line::Problem(m)) if m.ends_with("Sin red")));
        assert!(matches!(classify("ERROR playit agent stopped unexpectedly reason=x retry_in_secs=2"), Some(Line::Problem(_))));
        assert_eq!(classify("INFO Starting playitd socket_path=\"/x\""), None);
    }
}
