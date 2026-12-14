use crate::models::Installation;
use crate::util::{home_dir, serverhub_root};
use crate::vdf::{self, Vdf};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

#[cfg(windows)]
const STEAMCMD_BIN: &str = "steamcmd.exe";
#[cfg(not(windows))]
const STEAMCMD_BIN: &str = "steamcmd.sh";

#[cfg(windows)]
const STEAMCMD_URL: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd.zip";
#[cfg(not(windows))]
const STEAMCMD_URL: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd_linux.tar.gz";

pub fn bootstrap_dir() -> PathBuf {
    serverhub_root().join("steamcmd")
}

pub fn find_steamcmd() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = vec![bootstrap_dir().join(STEAMCMD_BIN)];
    #[cfg(not(windows))]
    {
        cands.push(home_dir().join(".local/share/steamcmd/steamcmd.sh"));
        cands.push(home_dir().join("steamcmd/steamcmd.sh"));
    }
    #[cfg(windows)]
    {
        cands.push(PathBuf::from(r"C:\steamcmd\steamcmd.exe"));
        cands.push(home_dir().join("steamcmd").join("steamcmd.exe"));
    }
    if let Some(p) = cands.into_iter().find(|p| p.is_file()) {
        return Some(p);
    }
    which("steamcmd")
}

fn which(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        for n in [name.to_string(), format!("{name}.exe")] {
            let p = dir.join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn configure(cmd: &mut Command) {
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(0x0000_0200 | 0x0800_0000); // NEW_PROCESS_GROUP | NO_WINDOW
    cmd.kill_on_drop(false);
}

/// Descarga steamcmd en el directorio de ServerHub si no se encuentra.
pub async fn ensure_steamcmd() -> Result<PathBuf, String> {
    if let Some(p) = find_steamcmd() {
        return Ok(p);
    }
    let dir = bootstrap_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let archive = dir.join("steamcmd_download.tmp");
    let mut curl = Command::new("curl");
    curl.args(["-fsSL", "-o"]).arg(&archive).arg(STEAMCMD_URL);
    #[cfg(windows)]
    curl.creation_flags(0x0800_0000);
    let st = curl
        .status()
        .await
        .map_err(|e| format!("No se pudo ejecutar curl: {e}"))?;
    if !st.success() {
        return Err("Falló la descarga de steamcmd".into());
    }
    let mut tar = Command::new("tar");
    tar.arg("-xf").arg(&archive).arg("-C").arg(&dir);
    #[cfg(windows)]
    tar.creation_flags(0x0800_0000);
    let st = tar
        .status()
        .await
        .map_err(|e| format!("No se pudo ejecutar tar: {e}"))?;
    let _ = std::fs::remove_file(&archive);
    if !st.success() {
        return Err("Falló la extracción de steamcmd".into());
    }
    let bin = dir.join(STEAMCMD_BIN);
    if bin.is_file() {
        Ok(bin)
    } else {
        Err("steamcmd no se encontró tras la descarga".into())
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Manifest {
    pub buildid: Option<String>,
    /// Rama (BetaKey); "public" si no hay.
    pub branch: Option<String>,
    /// StateFlags del manifiesto (4 = instalado por completo).
    pub state_flags: Option<u32>,
}

/// StateFlags de una instalación completa (k_EAppStateFullyInstalled).
pub const STATE_FULLY_INSTALLED: u32 = 4;

impl Manifest {
    /// `Some(true/false)` si el manifiesto trae StateFlags; `None` si no se sabe.
    pub fn is_complete(&self) -> Option<bool> {
        self.state_flags.map(|f| f == STATE_FULLY_INSTALLED)
    }
}

pub fn parse_manifest(text: &str) -> Manifest {
    let root = vdf::parse(text);
    let Some(app) = root.get("AppState") else {
        return Manifest::default();
    };
    let buildid = app.get("buildid").and_then(Vdf::str).map(str::to_string);
    let state_flags = app
        .get("StateFlags")
        .and_then(Vdf::str)
        .and_then(|v| v.trim().parse::<u32>().ok());
    let mut beta: Option<String> = None;
    for sect in ["UserConfig", "MountedConfig"] {
        if let Some(b) = app.get(sect).and_then(|s| s.get("BetaKey")).and_then(Vdf::str) {
            if !b.is_empty() {
                beta = Some(b.to_string());
                break;
            }
        }
    }
    Manifest {
        buildid,
        branch: Some(beta.unwrap_or_else(|| "public".into())),
        state_flags,
    }
}

pub fn read_manifest(install_path: &Path, app_id: u32) -> Option<Manifest> {
    let p = install_path
        .join("steamapps")
        .join(format!("appmanifest_{app_id}.acf"));
    std::fs::read_to_string(p).ok().map(|t| parse_manifest(&t))
}

/// Extrae un porcentaje de líneas tipo "Update state (0x61) downloading, progress: 45.12 (...)".
pub fn parse_progress(line: &str) -> Option<f32> {
    let i = line.find("progress:")? + "progress:".len();
    let rest = line[i..].trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Ejecuta steamcmd y reenvía cada línea (separada por \n o \r).
async fn run_steamcmd(
    steamcmd: &Path,
    args: Vec<String>,
    mut on_line: impl FnMut(String),
    on_pid: impl Fn(i32),
) -> Result<bool, String> {
    let mut cmd = Command::new(steamcmd);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("No se pudo ejecutar steamcmd: {e}"))?;
    if let Some(pid) = child.id() {
        on_pid(pid as i32);
    }
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    for mut r in [
        Box::new(out) as Box<dyn tokio::io::AsyncRead + Unpin + Send>,
        Box::new(err),
    ] {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            while let Ok(n) = r.read(&mut buf).await {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let mut pending: Vec<u8> = Vec::new();
    while let Some(chunk) = rx.recv().await {
        for b in chunk {
            if b == b'\n' || b == b'\r' {
                if !pending.is_empty() {
                    on_line(String::from_utf8_lossy(&pending).trim().to_string());
                    pending.clear();
                }
            } else {
                pending.push(b);
            }
        }
    }
    if !pending.is_empty() {
        on_line(String::from_utf8_lossy(&pending).to_string());
    }
    let st = child.wait().await.map_err(|e| e.to_string())?;
    Ok(st.success())
}

/// ¿La línea indica que steamcmd terminó bien la app? ("Success! App '380870' fully installed." o "already up to date")
pub fn is_success_line(line: &str, app_id: u32) -> bool {
    let l = line.trim();
    let pre = format!("Success! App '{app_id}'");
    l.starts_with(&pre) && (l.contains("fully installed") || l.contains("already up to date"))
}

/// ¿Parece una línea de error de steamcmd?
pub fn is_error_line(line: &str) -> bool {
    let l = line.trim_start();
    l.starts_with("Error!") || l.starts_with("ERROR!") || l.starts_with("ERROR (")
        || l.contains("Failed to") || l.contains("failed to install")
}

/// Decide si un intento de actualización fue correcto. Si el manifiesto trae StateFlags
/// manda (debe ser 4); si no, vale la línea "Success!".
pub fn update_succeeded(exit_ok: bool, manifest: Option<&Manifest>, success_line: bool) -> bool {
    if !exit_ok {
        return false;
    }
    match manifest.and_then(Manifest::is_complete) {
        Some(c) => c,
        None => success_line,
    }
}

pub const UPDATE_ATTEMPTS: u32 = 3;

pub async fn update_app(
    steamcmd: &Path,
    inst: &Installation,
    validate: bool,
    mut on_line: impl FnMut(String, Option<f32>),
    on_pid: impl Fn(i32),
) -> Result<(), String> {
    std::fs::create_dir_all(&inst.path).map_err(|e| e.to_string())?;
    let mut last_error: Option<String> = None;
    for attempt in 1..=UPDATE_ATTEMPTS {
        // Tras un intento fallido o parcial se valida para completar los ficheros.
        let validate_now = validate || attempt > 1;
        let mut args: Vec<String> = vec![
            "+force_install_dir".into(),
            inst.path.display().to_string(),
            "+login".into(),
            "anonymous".into(),
            "+app_update".into(),
            inst.app_id.to_string(),
        ];
        if inst.branch != "public" && !inst.branch.is_empty() {
            args.push("-beta".into());
            args.push(inst.branch.clone());
        }
        if validate_now {
            args.push("validate".into());
        }
        args.push("+quit".into());
        let mut success_line = false;
        let mut err_line: Option<String> = None;
        let app_id = inst.app_id;
        let res = run_steamcmd(
            steamcmd,
            args,
            |l| {
                if is_success_line(&l, app_id) {
                    success_line = true;
                }
                if is_error_line(&l) {
                    err_line = Some(l.trim().to_string());
                }
                let p = parse_progress(&l);
                on_line(l, p)
            },
            &on_pid,
        )
        .await;
        let exit_ok = match res {
            Ok(b) => b,
            Err(e) => return Err(e),
        };
        let manifest = read_manifest(&inst.path, inst.app_id);
        if update_succeeded(exit_ok, manifest.as_ref(), success_line) {
            return Ok(());
        }
        let reason = err_line.unwrap_or_else(|| {
            match manifest.as_ref().and_then(|m| m.state_flags) {
                Some(f) if f != STATE_FULLY_INSTALLED => {
                    format!("steamcmd terminó con la instalación incompleta (StateFlags {f})")
                }
                _ if !exit_ok => "steamcmd terminó con error".to_string(),
                _ => "steamcmd terminó sin confirmar la instalación".to_string(),
            }
        });
        last_error = Some(reason.clone());
        if attempt < UPDATE_ATTEMPTS {
            on_line(
                format!("[ServerHub] Intento {attempt}/{UPDATE_ATTEMPTS} fallido ({reason}). Reintentando con validación..."),
                None,
            );
        }
    }
    Err(last_error.unwrap_or_else(|| "steamcmd terminó con error".into()))
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum UpdateStatus {
    UpToDate { buildid: String },
    UpdateAvailable { current: Option<String>, latest: String },
    Unknown { reason: String },
}

/// Busca el buildid de `branch` en la salida de app_info_print.
pub fn parse_branch_buildid(output: &str, branch: &str) -> Option<String> {
    let i = output.find("\"branches\"")?;
    let root = vdf::parse(&output[i..]);
    root.get("branches")?
        .get(branch)?
        .get("buildid")?
        .str()
        .map(str::to_string)
}

pub fn compare(current: Option<&str>, latest: Option<String>) -> UpdateStatus {
    match latest {
        None => UpdateStatus::Unknown {
            reason: "No se pudo leer el buildid remoto".into(),
        },
        Some(l) => {
            if current == Some(l.as_str()) {
                UpdateStatus::UpToDate { buildid: l }
            } else {
                UpdateStatus::UpdateAvailable {
                    current: current.map(str::to_string),
                    latest: l,
                }
            }
        }
    }
}

pub async fn check_update_available(steamcmd: &Path, inst: &Installation) -> UpdateStatus {
    let args: Vec<String> = [
        "+login",
        "anonymous",
        "+app_info_update",
        "1",
        "+app_info_print",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([inst.app_id.to_string(), "+quit".to_string()])
    .collect();
    let mut text = String::new();
    let fut = run_steamcmd(steamcmd, args, |l| {
        text.push_str(&l);
        text.push('\n');
    }, |_| {});
    match tokio::time::timeout(std::time::Duration::from_secs(180), fut).await {
        Err(_) => UpdateStatus::Unknown { reason: "Tiempo agotado consultando Steam".into() },
        Ok(Err(e)) => UpdateStatus::Unknown { reason: e },
        Ok(Ok(_)) => {
            let current = read_manifest(&inst.path, inst.app_id)
                .and_then(|m| m.buildid)
                .or_else(|| inst.buildid.clone());
            compare(current.as_deref(), parse_branch_buildid(&text, &inst.branch))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACF: &str = r#"
"AppState"
{
	"appid"		"380870"
	"buildid"		"15012345"
	"UserConfig"
	{
		"language"		"english"
		"BetaKey"		"unstable"
	}
	"MountedConfig"
	{
		"BetaKey"		"unstable"
	}
}
"#;
    const ACF_PUBLIC: &str = "\"AppState\"\n{\n\"appid\" \"380870\"\n\"buildid\" \"777\"\n\"UserConfig\"\n{\n\"BetaKey\" \"\"\n}\n}\n";

    #[test]
    fn manifest_beta_and_public() {
        let m = parse_manifest(ACF);
        assert_eq!(m.buildid.as_deref(), Some("15012345"));
        assert_eq!(m.branch.as_deref(), Some("unstable"));
        let m = parse_manifest(ACF_PUBLIC);
        assert_eq!(m.buildid.as_deref(), Some("777"));
        assert_eq!(m.branch.as_deref(), Some("public"));
        assert_eq!(parse_manifest("garbage"), Manifest::default());
    }

    #[test]
    fn manifest_state_flags() {
        let acf = |f: &str| format!("\"AppState\"\n{{\n\"appid\" \"380870\"\n\"StateFlags\"\t\t\"{f}\"\n\"buildid\" \"1\"\n}}\n");
        let m = parse_manifest(&acf("4"));
        assert_eq!(m.state_flags, Some(4));
        assert_eq!(m.is_complete(), Some(true));
        let m = parse_manifest(&acf("1158"));
        assert_eq!(m.state_flags, Some(1158));
        assert_eq!(m.is_complete(), Some(false));
        assert_eq!(parse_manifest(ACF).is_complete(), None);
    }

    #[test]
    fn success_line_parsing() {
        assert!(is_success_line("Success! App '380870' fully installed.", 380870));
        assert!(is_success_line("Success! App '380870' already up to date.", 380870));
        assert!(!is_success_line("Success! App '999' fully installed.", 380870));
        assert!(!is_success_line("Error! App '380870' state is 0x202 after update job.", 380870));
        assert!(is_error_line("Error! App '380870' state is 0x202 after update job."));
        assert!(!is_error_line("Update state (0x61) downloading, progress: 1.0"));
    }

    #[test]
    fn update_success_decision() {
        let done = Manifest { state_flags: Some(4), ..Default::default() };
        let partial = Manifest { state_flags: Some(1158), ..Default::default() };
        assert!(update_succeeded(true, Some(&done), false));
        assert!(!update_succeeded(true, Some(&partial), true));
        assert!(!update_succeeded(false, Some(&done), true));
        assert!(update_succeeded(true, None, true));
        assert!(!update_succeeded(true, None, false));
    }

    #[test]
    fn progress() {
        assert_eq!(
            parse_progress(" Update state (0x61) downloading, progress: 45.12 (123 / 456)"),
            Some(45.12)
        );
        assert_eq!(parse_progress("nothing"), None);
    }

    #[test]
    fn app_info_branches() {
        let out = "Redirecting stderr to 'x'\n\"380870\"\n{\n\"depots\"\n{\n\"branches\"\n{\n\"public\"\n{\n\"buildid\"\t\"100\"\n\"timeupdated\" \"1\"\n}\n\"unstable\"\n{\n\"buildid\" \"200\"\n}\n}\n}\n}\n";
        assert_eq!(parse_branch_buildid(out, "unstable").as_deref(), Some("200"));
        assert_eq!(parse_branch_buildid(out, "public").as_deref(), Some("100"));
        assert_eq!(parse_branch_buildid(out, "zzz"), None);
        assert_eq!(
            compare(Some("100"), Some("200".into())),
            UpdateStatus::UpdateAvailable { current: Some("100".into()), latest: "200".into() }
        );
        assert!(matches!(compare(Some("1"), None), UpdateStatus::Unknown { .. }));
    }
}
