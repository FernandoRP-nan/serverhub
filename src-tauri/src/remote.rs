//! Control desde el celular: una página web pequeña que ServerHub sirve en la red local.
//!
//! Viene **desactivada de fábrica**. Al activarla se genera un código de acceso aleatorio; sin él
//! la API no responde. Solo atiende a equipos de redes privadas (casa, VPN tipo Tailscale), y
//! tras varios códigos erróneos bloquea esa dirección un rato. Encender y apagar la PC es un
//! permiso aparte, también desactivado.
//!
//! Límite: la conexión es HTTP sin cifrar. Dentro de tu Wi‑Fi de casa es razonable; fuera de casa
//! usa una VPN (Tailscale, WireGuard) en vez de abrir el puerto en el router.

use crate::autoshutdown::ShutdownAction;
use crate::commands::{self, AppState};
use crate::process::ServerStatus;
use crate::util::serverhub_root;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Semaphore};

type Res<T> = Result<T, String>;

const DEFAULT_PORT: u16 = 8787;
const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 2 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CONNS: usize = 32;
const MAX_FAILS: u32 = 5;
const LOCK_FOR: Duration = Duration::from_secs(5 * 60);
/// Aviso a los jugadores antes de detener (si hay alguien conectado o no se sabe).
const WARN_DELAY: Duration = Duration::from_secs(30);
const PLAYERS_MAX_AGE: Duration = Duration::from_secs(150);
const PAGE: &str = include_str!("remote_page.html");

// ---------- configuración ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteConf {
    pub enabled: bool,
    pub port: u16,
    /// Código de acceso (secreto). Solo se envía a la ventana de ServerHub, nunca a la red.
    pub token: String,
    /// Permite apagar, suspender o hibernar la PC desde el celular.
    pub allow_pc: bool,
}

impl Default for RemoteConf {
    fn default() -> Self {
        RemoteConf { enabled: false, port: DEFAULT_PORT, token: String::new(), allow_pc: false }
    }
}

fn conf_path() -> PathBuf {
    serverhub_root().join("remote.json")
}

fn load_conf() -> RemoteConf {
    std::fs::read_to_string(conf_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_conf(c: &RemoteConf) -> Res<()> {
    use std::io::Write;
    let path = conf_path();
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut f = opts.open(&tmp).map_err(|e| e.to_string())?;
        f.write_all(serde_json::to_string_pretty(c).map_err(|e| e.to_string())?.as_bytes()).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Código aleatorio de 32 caracteres hexadecimales (122 bits del generador del sistema).
pub fn new_token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

// ---------- lógica pura (probada) ----------

/// Comparación sin atajos por posición, para no filtrar el código por tiempos de respuesta.
pub fn token_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= (a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0)) as usize;
    }
    diff == 0
}

/// Solo se atiende a equipos de una red privada: casa, enlace local, VPN (CGNAT 100.64/10) o el propio PC.
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_private() || v.is_loopback() || v.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return is_private(IpAddr::V4(m));
            }
            let s = v.segments()[0];
            v.is_loopback() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}

/// Bloquea una dirección tras varios códigos erróneos seguidos.
#[derive(Default)]
pub struct Limiter {
    fails: HashMap<IpAddr, (u32, Instant)>,
}

impl Limiter {
    pub fn blocked(&self, ip: IpAddr, now: Instant) -> bool {
        matches!(self.fails.get(&ip), Some((n, at)) if *n >= MAX_FAILS && now.duration_since(*at) < LOCK_FOR)
    }
    pub fn fail(&mut self, ip: IpAddr, now: Instant) {
        self.fails.retain(|_, (_, at)| now.duration_since(*at) < LOCK_FOR);
        let e = self.fails.entry(ip).or_insert((0, now));
        e.0 += 1;
        e.1 = now;
    }
    pub fn ok(&mut self, ip: IpAddr) {
        self.fails.remove(&ip);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Head {
    pub method: String,
    pub path: String,
    pub bearer: Option<String>,
    pub content_length: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseErr {
    Bad,
    TooBig,
}

/// Interpreta la cabecera de una petición HTTP/1.x (sin el cuerpo). `head` acaba antes de `\r\n\r\n`.
pub fn parse_head(head: &str) -> Result<Head, ParseErr> {
    let mut lines = head.split("\r\n");
    let first = lines.next().ok_or(ParseErr::Bad)?;
    let mut it = first.split(' ');
    let (method, target, ver) = (it.next(), it.next(), it.next());
    let (Some(method), Some(target), Some(ver)) = (method, target, ver) else { return Err(ParseErr::Bad) };
    if !ver.starts_with("HTTP/1.") || !target.starts_with('/') {
        return Err(ParseErr::Bad);
    }
    let path = target.split(['?', '#']).next().unwrap_or("/").to_string();
    let mut bearer = None;
    let mut content_length = 0usize;
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        match k.as_str() {
            "authorization" => {
                bearer = v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")).map(|t| t.trim().to_string());
            }
            "content-length" => {
                content_length = v.parse().map_err(|_| ParseErr::Bad)?;
                if content_length > MAX_BODY {
                    return Err(ParseErr::TooBig);
                }
            }
            "transfer-encoding" => return Err(ParseErr::Bad),
            _ => {}
        }
    }
    Ok(Head { method: method.to_string(), path, bearer, content_length })
}

pub struct Resp {
    status: u16,
    ctype: &'static str,
    body: Vec<u8>,
}

impl Resp {
    fn json(status: u16, v: serde_json::Value) -> Resp {
        Resp { status, ctype: "application/json; charset=utf-8", body: v.to_string().into_bytes() }
    }
    fn err(status: u16, msg: &str) -> Resp {
        Resp::json(status, json!({ "error": msg }))
    }
    fn bytes(self) -> Vec<u8> {
        let reason = match self.status {
            200 => "OK",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            413 => "Payload Too Large",
            429 => "Too Many Requests",
            _ => "Error",
        };
        let mut out = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n",
            self.status,
            reason,
            self.ctype,
            self.body.len()
        )
        .into_bytes();
        out.extend_from_slice(&self.body);
        out
    }
}

// ---------- manager ----------

struct Shared {
    conf: Mutex<RemoteConf>,
    limiter: Mutex<Limiter>,
}

struct Running {
    stop: Option<oneshot::Sender<()>>,
    port: u16,
}

pub struct RemoteManager {
    app: AppHandle,
    shared: Arc<Shared>,
    running: tokio::sync::Mutex<Option<Running>>,
    error: Mutex<Option<String>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteView {
    pub enabled: bool,
    pub port: u16,
    /// El servidor web está escuchando ahora mismo.
    pub listening: bool,
    pub token: String,
    pub allow_pc: bool,
    /// Direcciones con el código incluido (se abren en el celular).
    pub urls: Vec<String>,
    pub error: Option<String>,
}

fn lan_ips() -> Vec<String> {
    let mut v: Vec<String> = if_addrs::get_if_addrs()
        .map(|l| {
            l.into_iter()
                .filter_map(|i| match i.ip() {
                    IpAddr::V4(a) if !a.is_loopback() && !a.is_link_local() && is_private(IpAddr::V4(a)) => Some(a.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v.dedup();
    v
}

impl RemoteManager {
    pub fn new(app: AppHandle) -> Self {
        RemoteManager {
            app,
            shared: Arc::new(Shared { conf: Mutex::new(load_conf()), limiter: Mutex::new(Limiter::default()) }),
            running: tokio::sync::Mutex::new(None),
            error: Mutex::new(None),
        }
    }

    /// Arranca el servidor si está activado (al abrir ServerHub).
    pub fn spawn_start(&self, app: &AppHandle) {
        if !self.shared.conf.lock().unwrap().enabled {
            return;
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let m = app.state::<RemoteManager>();
            let _ = m.apply().await;
        });
    }

    /// Hace que lo que escucha coincida con la configuración.
    async fn apply(&self) -> Res<()> {
        let conf = self.shared.conf.lock().unwrap().clone();
        let mut run = self.running.lock().await;
        if let Some(r) = run.as_ref() {
            if conf.enabled && r.port == conf.port {
                return Ok(());
            }
        }
        if let Some(mut r) = run.take() {
            if let Some(tx) = r.stop.take() {
                let _ = tx.send(());
            }
        }
        *self.error.lock().unwrap() = None;
        if !conf.enabled {
            return Ok(());
        }
        // Dejamos un instante para que el puerto anterior se libere al cambiarlo.
        let listener = match TcpListener::bind(("0.0.0.0", conf.port)).await {
            Ok(l) => l,
            Err(e) => {
                let msg = format!("No se pudo usar el puerto {}: {e}. Prueba con otro.", conf.port);
                *self.error.lock().unwrap() = Some(msg.clone());
                return Err(msg);
            }
        };
        let (tx, rx) = oneshot::channel();
        *run = Some(Running { stop: Some(tx), port: conf.port });
        let app = self.app.clone();
        let shared = self.shared.clone();
        tauri::async_runtime::spawn(serve(app, shared, listener, rx));
        Ok(())
    }

    async fn view(&self) -> RemoteView {
        let c = self.shared.conf.lock().unwrap().clone();
        let listening = self.running.lock().await.is_some();
        let urls = if c.enabled && !c.token.is_empty() {
            lan_ips().into_iter().map(|ip| format!("http://{ip}:{}/#k={}", c.port, c.token)).collect()
        } else {
            Vec::new()
        };
        RemoteView {
            enabled: c.enabled,
            port: c.port,
            listening,
            token: c.token,
            allow_pc: c.allow_pc,
            urls,
            error: self.error.lock().unwrap().clone(),
        }
    }
}

async fn serve(app: AppHandle, shared: Arc<Shared>, listener: TcpListener, mut stop: oneshot::Receiver<()>) {
    let permits = Arc::new(Semaphore::new(MAX_CONNS));
    loop {
        tokio::select! {
            _ = &mut stop => break,
            r = listener.accept() => {
                let Ok((sock, peer)) = r else {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                if !is_private(peer.ip()) {
                    continue; // se cierra sin responder
                }
                let Ok(permit) = permits.clone().try_acquire_owned() else { continue };
                let (app, shared) = (app.clone(), shared.clone());
                tauri::async_runtime::spawn(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(60), handle(app, shared, sock, peer)).await;
                    drop(permit);
                });
            }
        }
    }
}

async fn read_request(sock: &mut TcpStream) -> Result<(Head, Vec<u8>), ParseErr> {
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let mut tmp = [0u8; 1024];
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD {
            return Err(ParseErr::TooBig);
        }
        let n = tokio::time::timeout(READ_TIMEOUT, sock.read(&mut tmp)).await.map_err(|_| ParseErr::Bad)?.map_err(|_| ParseErr::Bad)?;
        if n == 0 {
            return Err(ParseErr::Bad);
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head_text = std::str::from_utf8(&buf[..end]).map_err(|_| ParseErr::Bad)?.to_string();
    let head = parse_head(&head_text)?;
    let mut body = buf[end + 4..].to_vec();
    while body.len() < head.content_length {
        let n = tokio::time::timeout(READ_TIMEOUT, sock.read(&mut tmp)).await.map_err(|_| ParseErr::Bad)?.map_err(|_| ParseErr::Bad)?;
        if n == 0 {
            return Err(ParseErr::Bad);
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(head.content_length);
    Ok((head, body))
}

async fn handle(app: AppHandle, shared: Arc<Shared>, mut sock: TcpStream, peer: SocketAddr) {
    let resp = match read_request(&mut sock).await {
        Ok((head, body)) => route(&app, &shared, peer.ip(), head, body).await,
        Err(ParseErr::TooBig) => Resp::err(413, "Petición demasiado grande"),
        Err(ParseErr::Bad) => Resp::err(400, "Petición no válida"),
    };
    let _ = sock.write_all(&resp.bytes()).await;
    let _ = sock.shutdown().await;
}

async fn route(app: &AppHandle, shared: &Shared, ip: IpAddr, head: Head, body: Vec<u8>) -> Resp {
    let conf = shared.conf.lock().unwrap().clone();
    if !conf.enabled {
        return Resp::err(403, "El control desde el celular está desactivado");
    }
    if head.method == "GET" && (head.path == "/" || head.path == "/index.html") {
        // La página no contiene nada secreto: el código lo escribe quien la abre.
        return Resp { status: 200, ctype: "text/html; charset=utf-8", body: PAGE.as_bytes().to_vec() };
    }
    if !head.path.starts_with("/api/") {
        return Resp::err(404, "No existe");
    }
    if let Err(r) = authorize(&conf, &shared.limiter, ip, head.bearer.as_deref(), Instant::now()) {
        return r;
    }
    match (head.method.as_str(), head.path.as_str()) {
        ("GET", "/api/state") => state_json(app, &conf),
        ("POST", p) => match serde_json::from_slice::<ActionBody>(if body.is_empty() { b"{}" } else { &body }) {
            Ok(b) => action(app, &conf, p, b).await,
            Err(_) => Resp::err(400, "Datos no válidos"),
        },
        _ => Resp::err(405, "Método no permitido"),
    }
}

/// Comprueba el código de acceso (y el bloqueo por intentos) antes de tocar nada.
fn authorize(conf: &RemoteConf, limiter: &Mutex<Limiter>, ip: IpAddr, bearer: Option<&str>, now: Instant) -> Result<(), Resp> {
    if limiter.lock().unwrap().blocked(ip, now) {
        return Err(Resp::err(429, "Demasiados intentos con un código incorrecto. Espera unos minutos."));
    }
    let ok = !conf.token.is_empty() && bearer.map(|t| token_eq(t, &conf.token)).unwrap_or(false);
    if !ok {
        if bearer.is_some() {
            limiter.lock().unwrap().fail(ip, now);
        }
        return Err(Resp::err(401, "Falta el código de acceso o no es correcto"));
    }
    limiter.lock().unwrap().ok(ip);
    Ok(())
}

// ---------- API ----------

#[derive(Deserialize, Default)]
#[serde(default)]
struct ActionBody {
    id: String,
    confirmed: bool,
    action: String,
}

fn status_name(s: ServerStatus) -> serde_json::Value {
    serde_json::to_value(s).unwrap_or(json!("stopped"))
}

fn state_json(app: &AppHandle, conf: &RemoteConf) -> Resp {
    let s = app.state::<AppState>();
    let rows: Vec<serde_json::Value> = s.store.read(|cfg| {
        cfg.instances
            .iter()
            .map(|i| {
                let game = s.registry.get(&i.provider).map(|p| p.display_name().to_string()).unwrap_or_else(|_| i.provider.clone());
                let port = s.registry.get(&i.provider).ok().and_then(|p| p.ports(i).first().copied());
                let status = s.procs.status(&i.id);
                let active = status.is_active();
                json!({
                    "id": i.id,
                    "name": i.name,
                    "game": game,
                    "port": port,
                    "status": status_name(status),
                    "players": if active { s.procs.players(&i.id, PLAYERS_MAX_AGE) } else { None },
                    "names": if active { crate::history::active_players(&i.id) } else { Vec::new() },
                })
            })
            .collect()
    });
    let pending = rows
        .first()
        .and_then(|r| r["id"].as_str().map(str::to_string))
        .and_then(|id| s.shutdown.view(&id).ok())
        .and_then(|v| v.pending);
    Resp::json(
        200,
        json!({
            "host": s.sync.device_name(),
            "allowPc": conf.allow_pc,
            "servers": rows,
            "pending": pending,
        }),
    )
}

async fn action(app: &AppHandle, conf: &RemoteConf, path: &str, b: ActionBody) -> Resp {
    let s = app.state::<AppState>();
    if path == "/api/cancel" {
        s.shutdown.cancel();
        return Resp::json(200, json!({ "ok": true }));
    }
    if !s.store.read(|c| c.instances.iter().any(|i| i.id == b.id)) {
        return Resp::err(404, "Servidor no encontrado");
    }
    let status = s.procs.status(&b.id);
    let busy = |s: &AppState| s.shutdown.view(&b.id).ok().and_then(|v| v.pending).is_some();
    match path {
        "/api/start" => {
            if status.is_active() {
                return Resp::err(400, "El servidor ya está en marcha");
            }
            let st = app.state::<AppState>();
            match commands::start_instance(app.clone(), st, b.id.clone(), Some(b.confirmed)).await {
                Ok(out) => Resp::json(200, json!({ "ok": true, "outcome": out })),
                Err(e) => Resp::err(400, &e),
            }
        }
        "/api/stop" | "/api/restart" => {
            if !status.is_active() {
                return Resp::err(400, "El servidor no está en marcha");
            }
            if busy(&s) {
                return Resp::err(400, "Ya hay un apagado en curso");
            }
            let act = if path == "/api/restart" { ShutdownAction::Restart } else { ShutdownAction::Server };
            // Con jugadores (o sin saberlo) se avisa 30 s antes; si no hay nadie, casi al instante.
            let empty = s.procs.players(&b.id, PLAYERS_MAX_AGE) == Some(0);
            let delay = if empty { Duration::from_secs(3) } else { WARN_DELAY };
            s.shutdown.schedule(&b.id, act, "Pedido desde el celular".into(), delay);
            Resp::json(200, json!({ "ok": true }))
        }
        "/api/pc" => {
            if !conf.allow_pc {
                return Resp::err(403, "Apagar la PC desde el celular no está permitido en ServerHub");
            }
            let act = match b.action.as_str() {
                "pc" => ShutdownAction::Pc,
                "suspend" => ShutdownAction::Suspend,
                "hibernate" => ShutdownAction::Hibernate,
                _ => return Resp::err(400, "Acción no válida"),
            };
            if busy(&s) {
                return Resp::err(400, "Ya hay un apagado en curso");
            }
            s.shutdown.schedule(&b.id, act, "Pedido desde el celular".into(), WARN_DELAY);
            Resp::json(200, json!({ "ok": true }))
        }
        _ => Resp::err(404, "No existe"),
    }
}

// ---------- comandos de la ventana ----------

#[tauri::command]
pub async fn remote_get(m: tauri::State<'_, RemoteManager>) -> Res<RemoteView> {
    Ok(m.view().await)
}

/// Activa o desactiva el control, cambia el puerto o el permiso de la PC.
#[tauri::command]
pub async fn remote_set(m: tauri::State<'_, RemoteManager>, enabled: bool, port: u16, allow_pc: bool) -> Res<RemoteView> {
    if port < 1024 {
        return Err("Usa un puerto entre 1024 y 65535".into());
    }
    let new = {
        let mut c = m.shared.conf.lock().unwrap();
        c.enabled = enabled;
        c.port = port;
        c.allow_pc = allow_pc;
        if enabled && c.token.is_empty() {
            c.token = new_token();
        }
        c.clone()
    };
    save_conf(&new)?;
    let r = m.apply().await;
    let v = m.view().await;
    r.map(|_| v)
}

/// Genera un código nuevo: el anterior deja de servir al instante.
#[tauri::command]
pub async fn remote_regenerate(m: tauri::State<'_, RemoteManager>) -> Res<RemoteView> {
    let new = {
        let mut c = m.shared.conf.lock().unwrap();
        c.token = new_token();
        c.clone()
    };
    save_conf(&new)?;
    m.shared.limiter.lock().unwrap().fails.clear();
    Ok(m.view().await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn token_comparison() {
        assert!(token_eq("abc123", "abc123"));
        assert!(!token_eq("abc123", "abc124"));
        assert!(!token_eq("abc", "abc123"));
        assert!(!token_eq("", "abc"));
        assert!(token_eq("", ""));
    }

    #[test]
    fn tokens_are_random_and_long() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }

    #[test]
    fn only_private_peers() {
        for a in ["192.168.1.20", "10.0.0.5", "172.16.3.4", "127.0.0.1", "100.101.102.103", "169.254.1.1", "::1", "fd00::1", "fe80::1", "::ffff:192.168.1.9"] {
            assert!(is_private(ip(a)), "{a}");
        }
        for a in ["8.8.8.8", "100.63.0.1", "100.128.0.1", "172.32.0.1", "2001:4860:4860::8888", "::ffff:8.8.8.8"] {
            assert!(!is_private(ip(a)), "{a}");
        }
    }

    #[test]
    fn limiter_locks_after_five_failures_and_recovers() {
        let mut l = Limiter::default();
        let t = Instant::now();
        let a = ip("192.168.1.2");
        for _ in 0..4 {
            l.fail(a, t);
            assert!(!l.blocked(a, t));
        }
        l.fail(a, t);
        assert!(l.blocked(a, t));
        assert!(!l.blocked(ip("192.168.1.3"), t));
        assert!(!l.blocked(a, t + LOCK_FOR + Duration::from_secs(1)));
        l.ok(a);
        assert!(!l.blocked(a, t));
    }

    #[test]
    fn parses_requests() {
        let h = parse_head("POST /api/stop?x=1 HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer tok\r\nContent-Length: 12").unwrap();
        assert_eq!(h.method, "POST");
        assert_eq!(h.path, "/api/stop");
        assert_eq!(h.bearer.as_deref(), Some("tok"));
        assert_eq!(h.content_length, 12);
        let h = parse_head("GET / HTTP/1.1\r\nHost: a").unwrap();
        assert_eq!((h.bearer, h.content_length), (None, 0));
    }

    #[test]
    fn rejects_bad_requests() {
        assert_eq!(parse_head("GET http://x/ HTTP/1.1"), Err(ParseErr::Bad));
        assert_eq!(parse_head("GET / SPDY/3"), Err(ParseErr::Bad));
        assert_eq!(parse_head("GET /"), Err(ParseErr::Bad));
        assert_eq!(parse_head("POST / HTTP/1.1\r\nContent-Length: 999999"), Err(ParseErr::TooBig));
        assert_eq!(parse_head("POST / HTTP/1.1\r\nContent-Length: abc"), Err(ParseErr::Bad));
        assert_eq!(parse_head("POST / HTTP/1.1\r\nTransfer-Encoding: chunked"), Err(ParseErr::Bad));
    }

    #[test]
    fn authorize_requires_the_exact_code_and_locks_guessers() {
        let conf = RemoteConf { enabled: true, token: "a".repeat(32), ..Default::default() };
        let lim = Mutex::new(Limiter::default());
        let (me, other) = (ip("192.168.1.5"), ip("192.168.1.6"));
        let t = Instant::now();
        let status = |r: Result<(), Resp>| r.err().map(|r| r.status);
        assert_eq!(status(authorize(&conf, &lim, me, None, t)), Some(401));
        assert_eq!(status(authorize(&conf, &lim, me, Some("nope"), t)), Some(401));
        assert_eq!(status(authorize(&conf, &lim, me, Some(&conf.token), t)), None);
        for _ in 0..5 {
            let _ = authorize(&conf, &lim, other, Some("bad"), t);
        }
        // Bloqueado: ni el código correcto pasa desde esa dirección.
        assert_eq!(status(authorize(&conf, &lim, other, Some(&conf.token), t)), Some(429));
        assert_eq!(status(authorize(&conf, &lim, me, Some(&conf.token), t)), None);
        // Sin código configurado nada pasa, ni siquiera un código vacío.
        let none = RemoteConf { enabled: true, ..Default::default() };
        assert_eq!(status(authorize(&none, &lim, me, Some(""), t)), Some(401));
    }

    #[tokio::test]
    async fn reads_requests_with_body_over_a_socket() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let client = tokio::spawn(async move {
            let mut c = TcpStream::connect(addr).await.unwrap();
            c.write_all(b"POST /api/stop HTTP/1.1\r\nAuthorization: Bearer t\r\nContent-Length: 10\r\n\r\n{\"id\":\"a\"}").await.unwrap();
            let mut out = Vec::new();
            c.read_to_end(&mut out).await.unwrap();
            out
        });
        let (mut sock, _) = l.accept().await.unwrap();
        let (head, body) = read_request(&mut sock).await.unwrap();
        assert_eq!((head.path.as_str(), head.bearer.as_deref()), ("/api/stop", Some("t")));
        assert_eq!(body, br#"{"id":"a"}"#.to_vec());
        sock.write_all(&Resp::err(401, "x").bytes()).await.unwrap();
        drop(sock);
        assert!(String::from_utf8(client.await.unwrap()).unwrap().starts_with("HTTP/1.1 401"));
    }

    #[test]
    fn disabled_by_default() {
        let c = RemoteConf::default();
        assert!(!c.enabled && !c.allow_pc && c.token.is_empty());
        let parsed: RemoteConf = serde_json::from_str("{}").unwrap();
        assert!(!parsed.enabled && !parsed.allow_pc);
        assert_eq!(parsed.port, DEFAULT_PORT);
    }

    #[test]
    fn response_has_security_headers() {
        let s = String::from_utf8(Resp::err(401, "x").bytes()).unwrap();
        assert!(s.starts_with("HTTP/1.1 401 Unauthorized\r\n"));
        assert!(s.contains("Cache-Control: no-store"));
        assert!(s.contains("frame-ancestors 'none'"));
    }
}
