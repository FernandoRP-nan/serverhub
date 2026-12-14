//! Detección de servidores huérfanos: procesos que siguen vivos tras cerrar ServerHub.
//! Se persiste <datos de ServerHub>/running.json con lo necesario para reconocerlos.
use crate::util::serverhub_root;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

static FILE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningEntry {
    pub id: String,
    pub pid: i32,
    /// Grupo de procesos (en Unix coincide con el pid: se arranca con `process_group(0)`).
    pub pgid: i32,
    pub started_at: String,
    /// Tiempo de arranque del proceso según el SO (protege contra reutilización de PID).
    pub proc_start: Option<u64>,
    /// Nombre del servidor: debe aparecer en la línea de comandos del proceso.
    pub server_name: String,
    /// Fichero de log del juego que se sigue para mostrar la consola.
    pub tail_file: Option<PathBuf>,
}

/// Datos observados de un proceso vivo.
#[derive(Debug, Clone)]
pub struct ProcInfo {
    pub cmdline: String,
    pub start: Option<u64>,
}

pub fn running_path() -> PathBuf {
    serverhub_root().join("running.json")
}

pub fn load() -> Vec<RunningEntry> {
    std::fs::read_to_string(running_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save(entries: &[RunningEntry]) {
    let path = running_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(entries) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

pub fn record(entry: RunningEntry) {
    let _g = FILE_LOCK.lock().unwrap();
    let mut all = load();
    all.retain(|e| e.id != entry.id);
    all.push(entry);
    save(&all);
}

pub fn forget(id: &str) {
    let _g = FILE_LOCK.lock().unwrap();
    let mut all = load();
    let before = all.len();
    all.retain(|e| e.id != id);
    if all.len() != before {
        save(&all);
    }
}

/// Reemplaza el contenido (tras limpiar entradas obsoletas).
pub fn replace_all(entries: &[RunningEntry]) {
    let _g = FILE_LOCK.lock().unwrap();
    save(entries);
}

/// Campo 22 (starttime) de /proc/<pid>/stat. El nombre (campo 2) puede contener espacios y paréntesis.
pub fn parse_stat_starttime(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // rest empieza en el campo 3 (state); starttime es el campo 22 => índice 19.
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// ¿El proceso observado es el mismo que registramos?
pub fn entry_matches(entry: &RunningEntry, info: &ProcInfo) -> bool {
    if entry.server_name.is_empty() || !info.cmdline.contains(&entry.server_name) {
        return false;
    }
    match (entry.proc_start, info.start) {
        (Some(a), Some(b)) => a == b,
        // Sin tiempo de arranque no se puede descartar la reutilización de PID.
        _ => false,
    }
}

/// Separa las entradas en (vivas y coincidentes, ids obsoletos).
pub fn classify(
    entries: Vec<RunningEntry>,
    probe: impl Fn(i32) -> Option<ProcInfo>,
) -> (Vec<RunningEntry>, Vec<String>) {
    let mut alive = Vec::new();
    let mut stale = Vec::new();
    for e in entries {
        match probe(e.pid) {
            Some(info) if entry_matches(&e, &info) => alive.push(e),
            _ => stale.push(e.id),
        }
    }
    (alive, stale)
}

#[cfg(target_os = "linux")]
pub fn probe(pid: i32) -> Option<ProcInfo> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let cmdline = raw
        .split(|b| *b == 0)
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    Some(ProcInfo { cmdline, start: parse_stat_starttime(&stat) })
}

#[cfg(windows)]
pub fn probe(pid: i32) -> Option<ProcInfo> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    let p = Pid::from_u32(pid as u32);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[p]),
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always).with_exe(UpdateKind::Always),
    );
    let proc = sys.process(p)?;
    let mut cmdline = proc.exe().map(|e| e.display().to_string()).unwrap_or_default();
    for a in proc.cmd() {
        cmdline.push(' ');
        cmdline.push_str(&a.to_string_lossy());
    }
    Some(ProcInfo { cmdline, start: Some(proc.start_time()) })
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn probe(_pid: i32) -> Option<ProcInfo> {
    None
}

/// Tiempo de arranque del proceso para guardarlo al registrar.
pub fn start_time(pid: i32) -> Option<u64> {
    probe(pid).and_then(|i| i.start)
}

/// Divide los bytes nuevos en líneas completas; el resto queda en `pending`.
pub fn split_lines(pending: &mut Vec<u8>, new: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    for &b in new {
        if b == b'\n' {
            out.push(String::from_utf8_lossy(pending).trim_end_matches('\r').to_string());
            pending.clear();
        } else {
            pending.push(b);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> RunningEntry {
        RunningEntry {
            id: "a".into(),
            pid: 4242,
            pgid: 4242,
            started_at: "2026-12-14T10:00:00Z".into(),
            proc_start: Some(123456),
            server_name: "servidor_1".into(),
            tail_file: None,
        }
    }
    fn info(cmd: &str, start: Option<u64>) -> ProcInfo {
        ProcInfo { cmdline: cmd.into(), start }
    }

    #[test]
    fn stat_starttime_with_tricky_comm() {
        let stat = "4242 (java (x) y) S 1 4242 4242 0 -1 4194560 100 0 0 0 5 1 0 0 20 0 30 0 123456 1000 200 18446744073709551615 0 0";
        assert_eq!(parse_stat_starttime(stat), Some(123456));
        assert_eq!(parse_stat_starttime("garbage"), None);
        assert_eq!(parse_stat_starttime("1 (a) S 1 2"), None);
    }

    #[test]
    fn matches_same_process() {
        assert!(entry_matches(&entry(), &info("bash start-server.sh -servername servidor_1 -adminpassword x", Some(123456))));
    }

    #[test]
    fn rejects_reused_pid_or_other_command() {
        let e = entry();
        assert!(!entry_matches(&e, &info("bash start-server.sh -servername servidor_1", Some(999))));
        assert!(!entry_matches(&e, &info("firefox", Some(123456))));
        assert!(!entry_matches(&e, &info("bash -servername servidor_1", None)));
        let mut no_start = e.clone();
        no_start.proc_start = None;
        assert!(!entry_matches(&no_start, &info("servidor_1", Some(1))));
    }

    #[test]
    fn classify_splits_alive_and_stale() {
        let mut b = entry();
        b.id = "b".into();
        b.pid = 5;
        let mut c = entry();
        c.id = "c".into();
        c.pid = 6;
        let probe = |pid: i32| match pid {
            4242 => Some(info("java -servername servidor_1", Some(123456))),
            5 => Some(info("java -servername servidor_1", Some(1))),
            _ => None,
        };
        let (alive, stale) = classify(vec![entry(), b, c], probe);
        assert_eq!(alive.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec!["a"]);
        assert_eq!(stale, vec!["b", "c"]);
    }

    #[test]
    fn split_lines_keeps_partial() {
        let mut p = Vec::new();
        assert_eq!(split_lines(&mut p, b"uno\r\ndos\ntr"), vec!["uno", "dos"]);
        assert_eq!(split_lines(&mut p, b"es\n"), vec!["tres"]);
        assert!(p.is_empty());
    }

    #[test]
    fn entry_json_roundtrip() {
        let e = entry();
        let s = serde_json::to_string(&vec![e.clone()]).unwrap();
        let back: Vec<RunningEntry> = serde_json::from_str(&s).unwrap();
        assert_eq!(back, vec![e]);
    }
}
