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

/// Nombre del recurso empaquetado en Linux: el agente comprimido en gzip. No puede ir como ELF (ni como
/// `externalBin` ni como recurso): el empaquetado de AppImage (linuxdeploy: strip/patchelf) modifica todo ELF y
/// rompe el `static-pie` de playit (segfault). ServerHub lo descomprime en su carpeta de datos al usarlo.
#[cfg(not(windows))]
const RESOURCE_NAME: &str = "playit-linux-x86_64.gz";

/// Dónde deja Tauri los recursos instalados (`<exe>/../lib/<producto>/`, o junto al ejecutable).
#[cfg(not(windows))]
fn bundled_resource() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("../lib/ServerHub").join(RESOURCE_NAME), dir.join(RESOURCE_NAME)].into_iter().find(|p| p.is_file())
}

/// Descomprime `gz` en `dest` (0755) si falta o su contenido difiere. Devuelve `dest`.
pub fn extract_if_needed(gz: &Path, dest: &Path) -> Result<PathBuf, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(gz).map_err(|e| format!("No se pudo leer el agente de playit: {e}"))?)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("El agente de playit empaquetado está dañado: {e}"))?;
    if std::fs::read(dest).map(|cur| cur == bytes).unwrap_or(false) {
        return Ok(dest.to_path_buf());
    }
    let dir = dest.parent().ok_or("ruta inválida")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("No se pudo preparar la carpeta del agente de playit: {e}"))?;
    let tmp = dest.with_extension("new");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("No se pudo copiar el agente de playit: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, dest).map_err(|e| format!("No se pudo instalar el agente de playit: {e}"))?;
    Ok(dest.to_path_buf())
}

/// Ejecutable del agente: en Linux, la copia extraída del recurso (`<datos de ServerHub>/bin/playit`);
/// en Windows, junto al ejecutable (sidecar); en pruebas, en `src-tauri/binaries`.
pub fn binary() -> Result<PathBuf, String> {
    #[cfg(not(windows))]
    if let Some(res) = bundled_resource() {
        return extract_if_needed(&res, &crate::util::serverhub_root().join("bin").join(BIN_NAME));
    }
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

/// Resultado de la comprobación de arranque (`None` = aún no se hizo; `Some(Ok)` = funciona).
static CHECK: std::sync::Mutex<Option<Result<(), String>>> = std::sync::Mutex::new(None);

/// Texto de error si el agente no puede ejecutarse en este equipo.
pub fn check_error() -> Option<String> {
    CHECK.lock().unwrap().as_ref().and_then(|r| r.as_ref().err().cloned())
}

/// Ejecuta `playit --help` (máx. 3 s) para detectar un binario roto (p. ej. segfault). Bloqueante.
pub fn self_check() {
    let res = (|| {
        let bin = binary()?;
        let mut cmd = std::process::Command::new(&bin);
        cmd.arg("--help").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // NO_WINDOW
        }
        let mut child = cmd.spawn().map_err(|e| format!("El agente de playit no funciona en este equipo: no se pudo ejecutar ({e})"))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(st)) if st.success() => return Ok(()),
                Ok(Some(st)) => return Err(format!("El agente de playit no funciona en este equipo (terminó con {st})")),
                Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(50)),
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("El agente de playit no funciona en este equipo (no responde)".into());
                }
                Err(e) => return Err(format!("El agente de playit no funciona en este equipo ({e})")),
            }
        }
    })();
    if let Err(e) = &res {
        eprintln!("[ServerHub] playit self-check: {e}");
    }
    *CHECK.lock().unwrap() = Some(res);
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
    fn extract_copies_and_refreshes() {
        let d = std::env::temp_dir().join(format!("sh-playit-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (src, dest) = (d.join("src.gz"), d.join("bin/playit"));
        let gz = |b: &[u8]| {
            use std::io::Write;
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(b).unwrap();
            e.finish().unwrap()
        };
        std::fs::write(&src, gz(b"v1")).unwrap();
        extract_if_needed(&src, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"v1");
        std::fs::write(&src, gz(b"v2")).unwrap();
        extract_if_needed(&src, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"v2");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777, 0o755);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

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
