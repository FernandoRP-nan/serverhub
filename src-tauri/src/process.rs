use crate::logfile::{self, LogWriter};
use crate::models::Installation;
use crate::orphan::{self, RunningEntry};
use crate::providers::LaunchSpec;
use crate::steam;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, Command};

const MAX_LOG_LINES: usize = 5000;
const FATAL_GRACE: Duration = Duration::from_secs(5);
const STOP_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ServerStatus {
    Stopped,
    Updating,
    Starting,
    Running,
    Stopping,
    Crashed,
    /// La actualización con steamcmd falló; el servidor no se arrancó.
    UpdateFailed,
}

impl ServerStatus {
    pub fn is_active(self) -> bool {
        !matches!(
            self,
            ServerStatus::Stopped | ServerStatus::Crashed | ServerStatus::UpdateFailed
        )
    }
}

#[derive(Serialize, Clone)]
struct LogEvent<'a> {
    id: &'a str,
    line: &'a str,
}
#[derive(Serialize, Clone)]
struct LogClearEvent<'a> {
    id: &'a str,
}
#[derive(Serialize, Clone)]
struct StatusEvent<'a> {
    id: &'a str,
    status: ServerStatus,
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent<'a> {
    id: &'a str,
    percent: Option<f32>,
    line: &'a str,
}

#[derive(Serialize, Clone)]
struct ErrorEvent<'a> {
    id: &'a str,
    message: &'a str,
}

/// Motivo del último fallo (actualización o caída) y últimas líneas de error del log.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub message: String,
    pub lines: Vec<String>,
}

/// ¿La línea contiene alguno de los patrones fatales?
pub fn matches_fatal(line: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| !p.is_empty() && line.contains(p.as_str()))
}

const HEAP_PATTERNS: [&str; 3] = [
    "Failed to allocate initial Java heap",
    "Could not create the Java Virtual Machine",
    "Error occurred during initialization of VM",
];

const CLASS_PATTERNS: [&str; 3] = [
    "ClassNotFoundException: zombie.network.GameServer",
    "no se ha encontrado o cargado la clase principal",
    "Could not find or load main class",
];

/// Frases de "pulsa una tecla" del .bat oficial (PAUSE): hay que escribir un Enter para que termine.
pub fn is_pause_prompt(text: &str) -> bool {
    text.contains("Presione una tecla") || text.contains("Press any key to continue")
}

/// Preguntas de contraseña de administrador que hace el servidor cuando no recibe `-adminpassword`
/// (la inicial y su confirmación): hay que contestarlas por stdin o se queda esperando para siempre.
pub fn is_admin_prompt(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("enter new administrator password") || t.contains("confirm the password") || t.contains("confirm password")
}

/// Motivo (en español) para una línea fatal. `total_gb` = RAM del equipo.
pub fn fatal_reason(line: &str, total_gb: u32) -> String {
    if HEAP_PATTERNS.iter().any(|p| line.contains(p)) {
        format!("No hay suficiente RAM: baja la memoria del servidor en Ajustes (tienes {total_gb} GB).")
    } else if CLASS_PATTERNS.iter().any(|p| line.contains(p)) {
        "No se pudo iniciar Java con la instalación actual. Prueba 'Reparar instalación' en la pestaña Versión.".to_string()
    } else {
        format!("El servidor cayó por un error fatal: {}", line.trim())
    }
}

/// ¿Se da por colgado un arranque? (tiempo total y silencio, con límites 10 min / 3 min)
pub fn watchdog_expired(since_start: Duration, silent_for: Duration) -> bool {
    since_start > Duration::from_secs(600) && silent_for > Duration::from_secs(180)
}

/// Últimas `n` líneas que parecen errores (para el banner de caída).
pub fn last_error_lines(logs: &VecDeque<String>, n: usize) -> Vec<String> {
    let mut v: Vec<String> = logs
        .iter()
        .rev()
        .filter(|l| {
            l.contains("ERROR") || l.contains("SEVERE") || l.contains("Exception")
                || l.contains("Terminated") || l.contains("Error!")
        })
        .take(n)
        .cloned()
        .collect();
    v.reverse();
    v
}

struct Entry {
    log_file: Option<LogWriter>,
    fail_reason: Option<String>,
    fatal: Option<String>,
    status: ServerStatus,
    logs: VecDeque<String>,
    stdin: Option<Arc<tokio::sync::Mutex<ChildStdin>>>,
    pid: Option<i32>,
    update_pid: Option<i32>,
    stopping: bool,
    cancel: bool,
    /// Recuperado tras reiniciar ServerHub: sin stdin, solo se sigue el log del juego.
    orphan: bool,
    /// Llegó a estar listo (Running) en esta ejecución.
    reached_running: bool,
    last_output: Option<std::time::Instant>,
    /// Motivo fijado por ServerHub al matar el proceso (vigilante de arranque).
    kill_reason: Option<String>,
    /// Veces que se contestó una pregunta de contraseña de admin (tope contra bucles).
    admin_answers: u32,
    /// Último recuento de jugadores leído de la consola y cuándo.
    players: Option<(u32, std::time::Instant)>,
    player_parser: Option<fn(&str) -> Option<u32>>,
    /// Consola remota (RCON, telnet o interrupción) para los juegos sin stdin.
    remote: Option<crate::remote_console::Remote>,
}

impl Entry {
    fn new() -> Self {
        Entry {
            log_file: None,
            fail_reason: None,
            fatal: None,
            status: ServerStatus::Stopped,
            logs: VecDeque::new(),
            stdin: None,
            pid: None,
            update_pid: None,
            stopping: false,
            cancel: false,
            orphan: false,
            reached_running: false,
            last_output: None,
            kill_reason: None,
            admin_answers: 0,
            players: None,
            player_parser: None,
            remote: None,
        }
    }
}

/// Todo lo necesario para arrancar, ya resuelto (sin referencias al proveedor).
pub struct StartPlan {
    pub id: String,
    /// Resuelve el lanzamiento (Java, argumentos). Se llama DESPUÉS de actualizar, nunca antes.
    pub launch: Box<dyn Fn() -> Result<LaunchSpec, String> + Send + Sync>,
    /// Contraseña de administrador con la que se contestan las preguntas del servidor.
    pub admin_password: String,
    pub ready_pattern: Option<String>,
    pub stop_commands: Vec<String>,
    pub fatal_patterns: Vec<String>,
    /// Si es Some, se actualiza antes de arrancar.
    pub update: Option<Installation>,
    /// Nombre del servidor (debe aparecer en su línea de comandos; se usa para reconocerlo).
    pub server_name: String,
    /// Log del juego que se sigue si el servidor queda huérfano.
    pub tail_file: Option<std::path::PathBuf>,
    /// Interpreta la respuesta del comando de jugadores (None si el juego no lo permite).
    pub player_parser: Option<fn(&str) -> Option<u32>>,
    /// Consola remota del juego (None si lee comandos por stdin).
    pub remote: Option<crate::remote_console::Remote>,
}

#[derive(Clone)]
pub struct ProcessManager {
    app: AppHandle,
    inner: Arc<Mutex<HashMap<String, Entry>>>,
    stop_cmds: Arc<Mutex<HashMap<String, Vec<String>>>>,
}

#[cfg(unix)]
pub fn kill_tree(pid: i32) {
    unsafe {
        libc::killpg(pid, libc::SIGKILL);
        libc::kill(pid, libc::SIGKILL);
    }
}

/// Interrupción (Ctrl+C): SIGINT al grupo en Unix. En Windows no hay equivalente sin consola: cierre amable.
#[cfg(unix)]
pub fn interrupt_tree(pid: i32) {
    unsafe {
        libc::killpg(pid, libc::SIGINT);
        libc::kill(pid, libc::SIGINT);
    }
}

#[cfg(not(unix))]
pub fn interrupt_tree(pid: i32) {
    terminate_tree(pid);
}

/// Petición de cierre amable (SIGTERM al grupo en Unix; taskkill sin /F en Windows).
#[cfg(unix)]
pub fn terminate_tree(pid: i32) {
    unsafe {
        libc::killpg(pid, libc::SIGTERM);
        libc::kill(pid, libc::SIGTERM);
    }
}

#[cfg(windows)]
pub fn terminate_tree(pid: i32) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T"])
        .creation_flags(0x0800_0000)
        .status();
}

#[cfg(windows)]
pub fn kill_tree(pid: i32) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .creation_flags(0x0800_0000)
        .status();
}

impl ProcessManager {
    pub fn new(app: AppHandle) -> Self {
        ProcessManager {
            app,
            inner: Arc::new(Mutex::new(HashMap::new())),
            stop_cmds: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn with<R>(&self, id: &str, f: impl FnOnce(&mut Entry) -> R) -> R {
        let mut g = self.inner.lock().unwrap();
        f(g.entry(id.to_string()).or_insert_with(Entry::new))
    }

    fn set_status(&self, id: &str, st: ServerStatus) {
        let changed = self.with(id, |e| {
            let c = e.status != st;
            e.status = st;
            if st == ServerStatus::Running {
                e.reached_running = true;
            }
            c
        });
        if changed {
            let _ = self.app.emit("server-status", StatusEvent { id, status: st });
            if matches!(st, ServerStatus::Stopped | ServerStatus::Crashed | ServerStatus::UpdateFailed) {
                let fail = self.with(id, |e| e.fail_reason.clone());
                crate::history::on_end(&self.app, id, st, fail);
            }
            crate::discord::on_status(&self.app, id, st);
            if st == ServerStatus::Running {
                // Cualquier servidor que llegue a "listo" (también recuperados) pasa el diagnóstico de red.
                crate::netdiag::spawn_session(self.app.clone(), id.to_string());
            }
        }
    }

    /// Escribe una línea en la consola de la instancia (avisos de ServerHub).
    pub fn log(&self, id: &str, line: &str) {
        self.push_log(id, line);
    }

    fn push_log(&self, id: &str, line: &str) {
        crate::netdiag::observe_log(id, line);
        crate::history::observe_line(id, line);
        crate::players::observe_line(id, line);
        crate::history::write_session_line(id, line);
        self.with(id, |e| {
            if e.logs.len() >= MAX_LOG_LINES {
                e.logs.pop_front();
            }
            e.logs.push_back(line.to_string());
            e.log_file
                .get_or_insert_with(|| LogWriter::new(logfile::log_path(id)))
                .write_line(line);
        });
        let _ = self.app.emit("server-log", LogEvent { id, line });
    }

    pub fn status(&self, id: &str) -> ServerStatus {
        self.inner
            .lock()
            .unwrap()
            .get(id)
            .map(|e| e.status)
            .unwrap_or(ServerStatus::Stopped)
    }

    pub fn logs(&self, id: &str) -> Vec<String> {
        self.inner
            .lock()
            .unwrap()
            .get(id)
            .map(|e| e.logs.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// ¿Esta ejecución llegó a estar lista? (si no, no hay nada que subir a la nube)
    pub fn reached_running(&self, id: &str) -> bool {
        self.inner.lock().unwrap().get(id).map(|e| e.reached_running).unwrap_or(false)
    }

    pub fn is_reattached(&self, id: &str) -> bool {
        self.inner.lock().unwrap().get(id).map(|e| e.orphan && e.status.is_active()).unwrap_or(false)
    }

    /// Reconoce al arrancar los servidores que siguieron vivos (running.json) y los reengancha.
    /// `known` filtra por ids de instancias existentes.
    pub fn reattach_orphans(&self, known: &[String]) {
        let entries = orphan::load();
        if entries.is_empty() {
            return;
        }
        // Las obsoletas (proceso muerto, PID reutilizado o instancia borrada) se descartan.
        let (alive, _stale) = orphan::classify(entries, orphan::probe);
        let alive: Vec<_> = alive.into_iter().filter(|e| known.contains(&e.id)).collect();
        orphan::replace_all(&alive);
        for e in alive {
            self.with(&e.id, |x| {
                x.pid = Some(e.pid);
                x.orphan = true;
                x.stopping = false;
                x.cancel = false;
                x.stdin = None;
            });
            self.set_status(&e.id, ServerStatus::Running);
            crate::history::adopt(&self.app, &e.id);
            self.push_log(
                &e.id,
                "[ServerHub] Servidor recuperado: la consola no está disponible; detenlo para recuperar el control.",
            );
            let me = self.clone();
            tauri::async_runtime::spawn(async move { me.watch_orphan(e).await });
        }
    }

    /// Sigue el log del juego (cada 1 s) y vigila que el proceso siga vivo.
    async fn watch_orphan(&self, e: RunningEntry) {
        use tokio::io::AsyncSeekExt;
        let mut offset: u64 = 0;
        let mut first = true;
        let mut pending: Vec<u8> = Vec::new();
        loop {
            if let Some(path) = &e.tail_file {
                if let Ok(mut f) = tokio::fs::File::open(path).await {
                    let len = f.metadata().await.map(|m| m.len()).unwrap_or(0);
                    if first {
                        // Primera vez: se muestran las últimas ~32 KB.
                        offset = len.saturating_sub(32 * 1024);
                        first = false;
                    } else if len < offset {
                        offset = 0; // rotado o truncado
                        pending.clear();
                    }
                    if len > offset && f.seek(std::io::SeekFrom::Start(offset)).await.is_ok() {
                        let mut buf = Vec::new();
                        if f.take(len - offset).read_to_end(&mut buf).await.is_ok() {
                            offset += buf.len() as u64;
                            for l in orphan::split_lines(&mut pending, &buf) {
                                self.push_log(&e.id, &l);
                            }
                        }
                    }
                }
            }
            let alive = orphan::probe(e.pid).map(|i| orphan::entry_matches(&e, &i)).unwrap_or(false);
            if !alive {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        orphan::forget(&e.id);
        self.with(&e.id, |x| {
            x.pid = None;
            x.orphan = false;
        });
        self.push_log(&e.id, "[ServerHub] Servidor detenido.");
        self.set_status(&e.id, ServerStatus::Stopped);
    }

    pub fn failure(&self, id: &str) -> Option<Failure> {
        let g = self.inner.lock().unwrap();
        let e = g.get(id)?;
        if !matches!(e.status, ServerStatus::Crashed | ServerStatus::UpdateFailed) {
            return None;
        }
        let message = e.fail_reason.clone()?;
        Some(Failure { message, lines: last_error_lines(&e.logs, 6) })
    }

    /// Marca un fallo: guarda el motivo, cambia el estado y avisa a la interfaz.
    fn fail(&self, id: &str, st: ServerStatus, message: String) {
        self.push_log(id, &format!("[ServerHub] {message}"));
        self.with(id, |e| e.fail_reason = Some(message.clone()));
        self.set_status(id, st);
        let _ = self.app.emit("server-error", ErrorEvent { id, message: &message });
    }

    /// Jugadores conectados según el último recuento no más viejo que `max_age`.
    pub fn players(&self, id: &str, max_age: Duration) -> Option<u32> {
        self.with(id, |e| e.players.filter(|(_, t)| t.elapsed() <= max_age).map(|(n, _)| n))
    }

    /// PID del proceso principal del servidor, si está en marcha.
    pub fn pid(&self, id: &str) -> Option<i32> {
        self.with(id, |e| e.pid)
    }

    pub fn any_running(&self) -> bool {
        self.inner.lock().unwrap().values().any(|e| e.status.is_active())
    }

    pub fn active_ids(&self) -> Vec<String> {
        self.inner
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, e)| e.status.is_active())
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// Arranca (y opcionalmente actualiza antes). Devuelve error si ya está activo.
    pub fn start(&self, plan: StartPlan) -> Result<(), String> {
        let id = plan.id.clone();
        {
            let mut g = self.inner.lock().unwrap();
            let e = g.entry(id.clone()).or_insert_with(Entry::new);
            if e.status.is_active() {
                return Err("El servidor ya está en marcha".into());
            }
            e.stopping = false;
            e.cancel = false;
            e.pid = None;
            e.update_pid = None;
            e.stdin = None;
            e.orphan = false;
            e.fail_reason = None;
            e.fatal = None;
            e.reached_running = false;
            e.last_output = None;
            e.kill_reason = None;
            e.admin_answers = 0;
            e.players = None;
            e.player_parser = plan.player_parser;
            e.remote = plan.remote.clone();
            // Sesión nueva: la consola empieza limpia (el registro en disco sigue con un separador).
            e.logs.clear();
            e.log_file
                .get_or_insert_with(|| LogWriter::new(logfile::log_path(&id)))
                .write_line(&format!("──────── Sesión iniciada {} ────────", chrono::Local::now().format("%Y-%m-%d %H:%M:%S")));
        }
        let _ = self.app.emit("server-log-clear", LogClearEvent { id: &id });
        crate::history::on_start(&self.app, &id);
        self.stop_cmds
            .lock()
            .unwrap()
            .insert(id.clone(), plan.stop_commands.clone());
        self.set_status(
            &id,
            if plan.update.is_some() {
                ServerStatus::Updating
            } else {
                ServerStatus::Starting
            },
        );
        let me = self.clone();
        tauri::async_runtime::spawn(async move { me.run(plan).await });
        Ok(())
    }

    async fn run(&self, plan: StartPlan) {
        let id = plan.id.clone();
        if let Some(inst) = &plan.update {
            if let Err(e) = self.do_update(&id, inst, false).await {
                if self.with(&id, |e| e.cancel) {
                    self.push_log(&id, "[ServerHub] Actualización cancelada.");
                    self.set_status(&id, ServerStatus::Stopped);
                    return;
                }
                self.fail(
                    &id,
                    ServerStatus::UpdateFailed,
                    format!("La actualización falló: {e}. Reintenta o repara la instalación."),
                );
                return;
            }
            if self.with(&id, |e| e.cancel) {
                self.set_status(&id, ServerStatus::Stopped);
                return;
            }
            self.set_status(&id, ServerStatus::Starting);
        }
        let spec = match (plan.launch)() {
            Ok(s) => s,
            Err(e) => {
                self.fail(&id, ServerStatus::Crashed, e);
                return;
            }
        };
        if !spec.cwd.is_dir() {
            self.fail(
                &id,
                ServerStatus::Crashed,
                format!("La carpeta de instalación no existe: {}", spec.cwd.display()),
            );
            return;
        }
        crate::netdiag::reset_upnp_log(&id);
        for n in &spec.notes {
            self.push_log(&id, n);
        }
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .current_dir(&spec.cwd)
            .envs(spec.env.iter().cloned())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        steam::configure(&mut cmd);
        let mut child: Child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.fail(&id, ServerStatus::Crashed, format!("No se pudo arrancar: {e}"));
                return;
            }
        };
        let pid = child.id().map(|p| p as i32);
        let stdin = child.stdin.take().map(|s| Arc::new(tokio::sync::Mutex::new(s)));
        let already_stopping = self.with(&id, |e| {
            e.pid = pid;
            e.stdin = stdin;
            e.stopping || e.cancel
        });
        if let Some(p) = pid {
            orphan::record(RunningEntry {
                id: id.clone(),
                pid: p,
                pgid: p,
                started_at: chrono::Utc::now().to_rfc3339(),
                proc_start: orphan::start_time(p),
                server_name: plan.server_name.clone(),
                tail_file: plan.tail_file.clone(),
            });
        }
        if already_stopping {
            if let Some(p) = pid {
                kill_tree(p);
            }
        }
        self.with(&id, |e| e.last_output = Some(std::time::Instant::now()));
        self.spawn_watchdog(&id);
        let mut readers = Vec::new();
        for r in [
            child.stdout.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
            child.stderr.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let me = self.clone();
            let id2 = id.clone();
            let pat = plan.ready_pattern.clone();
            let fatal = plan.fatal_patterns.clone();
            let admin = plan.admin_password.clone();
            readers.push(tauri::async_runtime::spawn(async move {
                me.pump(&id2, r, pat.as_deref(), &fatal, &admin).await
            }));
        }
        let code = child.wait().await.ok().and_then(|s| s.code());
        for r in readers {
            // Un proceso nieto puede conservar las tuberías abiertas: no se espera más de 5 s.
            let _ = tokio::time::timeout(Duration::from_secs(5), r).await;
        }
        orphan::forget(&id);
        let (stopping, fatal, kill_reason) = self.with(&id, |e| {
            e.pid = None;
            e.stdin = None;
            (e.stopping || e.cancel, e.fatal.clone(), e.kill_reason.clone())
        });
        if stopping {
            self.push_log(&id, "[ServerHub] Servidor detenido.");
            self.set_status(&id, ServerStatus::Stopped);
        } else {
            let msg = match (kill_reason, fatal) {
                (Some(r), _) => r,
                (None, Some(l)) => fatal_reason(&l, crate::memory::total_gb(crate::memory::total_bytes())),
                (None, None) => format!("El servidor terminó inesperadamente (código {code:?})."),
            };
            self.fail(&id, ServerStatus::Crashed, msg);
        }
    }

    async fn pump(
        &self,
        id: &str,
        mut r: Box<dyn tokio::io::AsyncRead + Unpin + Send>,
        ready: Option<&str>,
        fatal: &[String],
        admin: &str,
    ) {
        let mut buf = [0u8; 8192];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            let n = match r.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            for &b in &buf[..n] {
                if b == b'\n' {
                    self.emit_line(id, &pending, ready, fatal, admin);
                    pending.clear();
                } else {
                    pending.push(b);
                }
            }
            // "Presione una tecla…" llega sin salto de línea: se atiende en cuanto aparece.
            if !pending.is_empty() && {
                let t = String::from_utf8_lossy(&pending);
                is_pause_prompt(&t) || is_admin_prompt(&t)
            } {
                self.emit_line(id, &pending, ready, fatal, admin);
                pending.clear();
            }
        }
        if !pending.is_empty() {
            self.emit_line(id, &pending, ready, fatal, admin);
        }
    }

    fn emit_line(&self, id: &str, bytes: &[u8], ready: Option<&str>, fatal: &[String], admin: &str) {
        let line = String::from_utf8_lossy(bytes);
        let line = line.trim_end_matches('\r');
        self.with(id, |e| e.last_output = Some(std::time::Instant::now()));
        self.push_log(id, line);
        if let Some(n) = self.with(id, |e| e.player_parser).and_then(|f| f(line)) {
            self.with(id, |e| e.players = Some((n, std::time::Instant::now())));
        }
        if is_pause_prompt(line) {
            // El .bat oficial termina con PAUSE: un Enter lo deja salir.
            let me = self.clone();
            let id = id.to_string();
            tauri::async_runtime::spawn(async move {
                let stdin = me.with(&id, |e| e.stdin.clone());
                if let Some(s) = stdin {
                    let mut g = s.lock().await;
                    let _ = g.write_all(b"\r\n").await;
                    let _ = g.flush().await;
                }
            });
        }
        if is_admin_prompt(line) && !admin.is_empty() {
            let n = self.with(id, |e| {
                e.admin_answers += 1;
                e.admin_answers
            });
            if n <= 4 {
                self.push_log(id, "[ServerHub] Respondiendo la contraseña de admin…");
                let me = self.clone();
                let id = id.to_string();
                let pw = format!("{admin}\n");
                tauri::async_runtime::spawn(async move {
                    let stdin = me.with(&id, |e| e.stdin.clone());
                    if let Some(s) = stdin {
                        let mut g = s.lock().await;
                        let _ = g.write_all(pw.as_bytes()).await;
                        let _ = g.flush().await;
                    }
                });
            }
        }
        if let Some(p) = ready {
            if line.contains(p) && self.status(id) == ServerStatus::Starting {
                self.set_status(id, ServerStatus::Running);
            }
        }
        if matches_fatal(line, fatal) {
            self.on_fatal(id, line);
        }
    }

    /// Línea fatal vista: si el proceso sigue vivo 5 s después, se mata su grupo.
    fn on_fatal(&self, id: &str, line: &str) {
        let first = self.with(id, |e| {
            if e.stopping || e.cancel || e.fatal.is_some() {
                false
            } else {
                e.fatal = Some(line.trim().to_string());
                true
            }
        });
        if !first {
            return;
        }
        let me = self.clone();
        let id = id.to_string();
        tauri::async_runtime::spawn(async move {
            // Si aún estaba arrancando no hay nada que guardar: se corta casi de inmediato.
            let grace = if me.status(&id) == ServerStatus::Starting { Duration::from_secs(1) } else { FATAL_GRACE };
            tokio::time::sleep(grace).await;
            let (pid, stopping) = me.with(&id, |e| (e.pid, e.stopping || e.cancel));
            if let (Some(p), false) = (pid, stopping) {
                me.push_log(
                    &id,
                    "[ServerHub] El servidor sigue vivo tras un error fatal; se fuerza el cierre.",
                );
                kill_tree(p);
            }
        });
    }

    /// Vigilante: si arrancando pasan 10 min y lleva 3 min sin escribir nada, se da por colgado.
    fn spawn_watchdog(&self, id: &str) {
        let me = self.clone();
        let id = id.to_string();
        tauri::async_runtime::spawn(async move {
            let began = std::time::Instant::now();
            loop {
                tokio::time::sleep(Duration::from_secs(10)).await;
                let (st, pid, last, stopping) = me.with(&id, |e| (e.status, e.pid, e.last_output, e.stopping || e.cancel));
                if pid.is_none() || st != ServerStatus::Starting || stopping {
                    return;
                }
                let silent = last.map(|t| t.elapsed()).unwrap_or_default();
                if watchdog_expired(began.elapsed(), silent) {
                    me.with(&id, |e| {
                        e.kill_reason = Some("El servidor no terminó de arrancar (lleva más de 10 minutos sin actividad). Revisa la consola, prueba con menos memoria o repara la instalación.".into())
                    });
                    if let Some(p) = pid {
                        kill_tree(p);
                    }
                    return;
                }
            }
        });
    }

    async fn do_update(&self, id: &str, inst: &Installation, validate: bool) -> Result<(), String> {
        if !inst.is_steam() {
            // Juegos sin Steam: descarga directa desde la fuente oficial.
            let me = self.clone();
            let id1 = id.to_string();
            return crate::installer::install(inst, validate, move |line, pct| {
                me.push_log(&id1, &line);
                let _ = me.app.emit("update-progress", ProgressEvent { id: &id1, percent: pct, line: &line });
            })
            .await;
        }
        let steamcmd = steam::ensure_steamcmd().await?;
        self.push_log(id, "[ServerHub] Actualizando con steamcmd...");
        let me = self.clone();
        let me2 = self.clone();
        let id1 = id.to_string();
        let id2 = id.to_string();
        steam::update_app(
            &steamcmd,
            inst,
            validate,
            move |line, pct| {
                if line.starts_with("[ServerHub]") {
                    me.push_log(&id1, &line);
                } else {
                    me.push_log(&id1, &format!("[steamcmd] {line}"));
                }
                let _ = me.app.emit(
                    "update-progress",
                    ProgressEvent { id: &id1, percent: pct, line: &line },
                );
            },
            move |pid| me2.with(&id2, |e| e.update_pid = Some(pid)),
        )
        .await?;
        self.with(id, |e| e.update_pid = None);
        Ok(())
    }

    /// Actualiza sin arrancar. Espera a que termine.
    pub async fn update(&self, id: &str, inst: &Installation, validate: bool) -> Result<(), String> {
        {
            let mut g = self.inner.lock().unwrap();
            let e = g.entry(id.to_string()).or_insert_with(Entry::new);
            if e.status.is_active() {
                return Err("El servidor está ocupado".into());
            }
            e.cancel = false;
            e.fail_reason = None;
        }
        self.set_status(id, ServerStatus::Updating);
        let r = self.do_update(id, inst, validate).await;
        self.with(id, |e| e.update_pid = None);
        match &r {
            Err(e) if !self.with(id, |x| x.cancel) => self.fail(
                id,
                ServerStatus::UpdateFailed,
                format!("La actualización falló: {e}. Reintenta o repara la instalación."),
            ),
            Err(_) => {
                self.push_log(id, "[ServerHub] Actualización cancelada.");
                self.set_status(id, ServerStatus::Stopped);
            }
            Ok(()) => {
                self.push_log(id, "[ServerHub] Actualización terminada.");
                self.set_status(id, ServerStatus::Stopped);
            }
        }
        r
    }

    pub async fn send_command(&self, id: &str, text: &str) -> Result<(), String> {
        let (stdin, orphan, remote, pid) = self.with(id, |e| (e.stdin.clone(), e.orphan, e.remote.clone(), e.pid));
        if let Some(r) = remote {
            return self.send_remote(id, &r, pid, text).await;
        }
        if orphan {
            return Err("Servidor recuperado: la consola no está disponible".into());
        }
        let stdin = stdin.ok_or("El servidor no está en marcha")?;
        let mut g = stdin.lock().await;
        g.write_all(format!("{text}\n").as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        g.flush().await.map_err(|e| e.to_string())
    }

    /// Comando por la consola remota del juego; la respuesta se escribe en la consola de ServerHub.
    async fn send_remote(&self, id: &str, r: &crate::remote_console::Remote, pid: Option<i32>, text: &str) -> Result<(), String> {
        if let crate::remote_console::Remote::Interrupt = r {
            let p = pid.ok_or("El servidor no está en marcha")?;
            interrupt_tree(p);
            return Ok(());
        }
        let out = crate::remote_console::exec(r, text).await?;
        for l in out.lines().map(str::trim).filter(|l| !l.is_empty()) {
            self.emit_line(id, l.as_bytes(), None, &[], "");
        }
        Ok(())
    }

    /// Parada limpia: save + quit por stdin; si no termina en 60 s, se mata.
    pub fn stop(&self, id: &str) -> Result<(), String> {
        let st = self.status(id);
        match st {
            ServerStatus::Stopped
            | ServerStatus::Crashed
            | ServerStatus::UpdateFailed
            | ServerStatus::Stopping => return Ok(()),
            ServerStatus::Updating => {
                let pid = self.with(id, |e| {
                    e.cancel = true;
                    e.update_pid
                });
                if let Some(p) = pid {
                    kill_tree(p);
                }
                return Ok(());
            }
            ServerStatus::Starting => {
                // Aún no está listo: no hay mundo que guardar, se corta directamente.
                let pid = self.with(id, |e| {
                    e.stopping = true;
                    e.cancel = true;
                    e.pid
                });
                self.set_status(id, ServerStatus::Stopping);
                if let Some(p) = pid {
                    kill_tree(p);
                }
                return Ok(());
            }
            _ => {}
        }
        self.with(id, |e| e.stopping = true);
        self.set_status(id, ServerStatus::Stopping);
        if self.with(id, |e| e.orphan) {
            // Sin stdin: SIGTERM al grupo, esperar y, si no basta, SIGKILL.
            if let Some(p) = self.with(id, |e| e.pid) {
                self.push_log(id, "[ServerHub] Servidor recuperado: enviando SIGTERM...");
                terminate_tree(p);
            }
            let me = self.clone();
            let id = id.to_string();
            tauri::async_runtime::spawn(async move {
                let deadline = tokio::time::Instant::now() + STOP_TIMEOUT;
                while tokio::time::Instant::now() < deadline {
                    if me.with(&id, |e| e.pid.is_none()) {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                if let Some(p) = me.with(&id, |e| e.pid) {
                    me.push_log(&id, "[ServerHub] No se detuvo a tiempo; se fuerza el cierre.");
                    kill_tree(p);
                }
            });
            return Ok(());
        }
        let cmds = self.stop_cmds.lock().unwrap().get(id).cloned().unwrap_or_default();
        let me = self.clone();
        let id = id.to_string();
        tauri::async_runtime::spawn(async move {
            let n = cmds.len();
            for (i, c) in cmds.iter().enumerate() {
                let _ = me.send_command(&id, c).await;
                if i + 1 < n {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            }
            let deadline = tokio::time::Instant::now() + STOP_TIMEOUT;
            while tokio::time::Instant::now() < deadline {
                if me.with(&id, |e| e.pid.is_none()) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            if let Some(p) = me.with(&id, |e| e.pid) {
                me.push_log(&id, "[ServerHub] No se detuvo a tiempo; se fuerza el cierre.");
                kill_tree(p);
            }
        });
        Ok(())
    }

    pub fn kill(&self, id: &str) -> Result<(), String> {
        let (pid, upid) = self.with(id, |e| {
            e.stopping = true;
            e.cancel = true;
            (e.pid, e.update_pid)
        });
        for p in [pid, upid].into_iter().flatten() {
            kill_tree(p);
        }
        Ok(())
    }

    /// Detiene todo limpiamente y espera (máx. ~75 s).
    pub async fn stop_all_and_wait(&self) {
        for id in self.active_ids() {
            let _ = self.stop(&id);
        }
        for _ in 0..150 {
            if !self.any_running() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::GameProvider;

    #[test]
    fn fatal_detection() {
        let pats = vec!["Server Terminated.".to_string(), "GameServer.main> Exception thrown".to_string()];
        assert!(matches_fatal("LOG  : General  > Server Terminated.", &pats));
        assert!(matches_fatal("ERROR: GameServer.main> Exception thrown java.lang.X", &pats));
        assert!(!matches_fatal("SERVER STARTED", &pats));
        assert!(!matches_fatal("anything", &[]));
        assert!(!matches_fatal("anything", &["".to_string()]));
    }

    #[test]
    fn startup_fatal_patterns_and_reasons() {
        let pats: Vec<String> = crate::providers::zomboid::Zomboid.fatal_line_patterns().into_iter().map(str::to_string).collect();
        let heap = "[0.685s][error][gc] Failed to allocate initial Java heap (16384M)";
        assert!(matches_fatal(heap, &pats));
        assert!(matches_fatal("Error: Could not create the Java Virtual Machine.", &pats));
        assert!(matches_fatal("Error occurred during initialization of VM", &pats));
        assert!(matches_fatal("Presione una tecla para continuar . . .", &pats));
        assert!(matches_fatal("Press any key to continue . . .", &pats));
        assert!(!matches_fatal("SERVER STARTED", &pats));
        let r = fatal_reason(heap, 12);
        assert_eq!(r, "No hay suficiente RAM: baja la memoria del servidor en Ajustes (tienes 12 GB).");
        assert!(fatal_reason("Server Terminated.", 12).starts_with("El servidor cayó por un error fatal"));
        assert!(is_pause_prompt("Presione una tecla para continuar . . ."));
        assert!(!is_pause_prompt("SERVER STARTED"));
    }

    #[test]
    fn admin_prompt_detection() {
        assert!(is_admin_prompt("LOG  : General  f:0, t:1> Enter new administrator password: "));
        assert!(is_admin_prompt("Confirm the password:"));
        assert!(!is_admin_prompt("Command line admin password: null"));
        assert!(!is_admin_prompt("User 'admin' not found, creating it"));
    }

    #[test]
    fn watchdog_needs_both_conditions() {
        let m = Duration::from_secs;
        assert!(!watchdog_expired(m(601), m(10)));
        assert!(!watchdog_expired(m(300), m(999)));
        assert!(watchdog_expired(m(601), m(181)));
    }

    #[test]
    fn error_tail() {
        let logs: VecDeque<String> = ["a", "ERROR: x", "b", "Server Terminated.", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(last_error_lines(&logs, 5), vec!["ERROR: x", "Server Terminated."]);
        assert_eq!(last_error_lines(&logs, 1), vec!["Server Terminated."]);
    }
}
