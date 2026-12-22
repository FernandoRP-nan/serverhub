//! Túnel integrado (playit.gg): cualquiera puede alojar y todos entran aunque haya CGNAT / doble NAT.
//! El dueño vincula su cuenta de playit una vez; el túnel (su forma depende del juego: 2 puertos UDP en
//! Project Zomboid, 1 TCP en Minecraft Java y Terraria, 1 UDP en Bedrock) se comparte con el grupo
//! (`tunnel.json` en la nube e invitación) y quien aloja ejecuta el agente mientras el servidor corre.

pub mod agent;
pub mod api;

use crate::cloud::manager::is_cloud;
use crate::commands::AppState;
use crate::models::{Config, ServerInstance, SharedRole};
use crate::providers::TunnelSpec;
use crate::util::serverhub_root;
use api::{ApiErr, PlayitApi};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

type Res<T> = Result<T, String>;

/// Fichero con los datos del túnel dentro del bucket del grupo.
pub const TUNNEL_FILE: &str = "tunnel.json";

/// "Conexión" del grupo en este PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnMode {
    /// Túnel si el grupo tiene uno.
    #[default]
    Auto,
    /// Sin túnel: IP pública + UPnP como siempre.
    Direct,
    /// Túnel (si no hay ninguno configurado, se usa conexión directa).
    Tunnel,
}

/// ¿Se hospeda por túnel? Automática y Túnel lo usan si existe; Directa nunca.
pub fn use_tunnel(mode: ConnMode, configured: bool) -> bool {
    configured && mode != ConnMode::Direct
}

/// Datos del túnel que viajan por la nube y las invitaciones. Contienen el secreto del agente.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelInfo {
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub tunnel_id: String,
    /// IP (o nombre) público del túnel.
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub udp_port: u16,
}

impl TunnelInfo {
    pub fn configured(&self) -> bool {
        !self.secret.is_empty() && !self.host.is_empty() && self.port > 0
    }
}

/// Lo que guarda `config.json` por grupo (nunca se envía a la interfaz).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelConf {
    #[serde(flatten)]
    pub info: TunnelInfo,
    #[serde(default)]
    pub mode: ConnMode,
}

/// Lo que ve la interfaz (sin secreto).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelView {
    pub configured: bool,
    pub host: String,
    pub hostname: String,
    pub port: u16,
    pub udp_port: u16,
    pub mode: ConnMode,
    /// Con este modo y este grupo se hospedaría por túnel.
    pub use_tunnel: bool,
    /// Ya hay una cuenta de playit vinculada en este PC (aunque falte crear el túnel).
    pub linked: bool,
    /// Solo el dueño puede vincular / cambiar el túnel.
    pub can_pair: bool,
    /// El agente de playit no se puede ejecutar en este equipo (resultado de la comprobación de arranque).
    pub agent_error: Option<String>,
}

pub fn view_for(cfg: &Config, inst: &ServerInstance) -> TunnelView {
    let sh = inst.shared.as_ref();
    let conf = sh.and_then(|s| cfg.tunnels.get(&s.group_id)).cloned().unwrap_or_default();
    let configured = conf.info.configured();
    TunnelView {
        configured,
        host: conf.info.host.clone(),
        hostname: conf.info.hostname.clone(),
        port: conf.info.port,
        udp_port: conf.info.udp_port,
        mode: conf.mode,
        use_tunnel: use_tunnel(conf.mode, configured),
        linked: !conf.info.secret.is_empty(),
        can_pair: sh.map(|s| s.role == SharedRole::Owner).unwrap_or(false) && is_cloud(inst),
        agent_error: agent::check_error(),
    }
}

/// ¿Este servidor se hospedaría ahora mismo por túnel?
pub fn in_use(app: &AppHandle, id: &str) -> bool {
    app.state::<AppState>().store.read(|c| c.instance(id).map(|i| view_for(c, i).use_tunnel).unwrap_or(false))
}

fn group_of(inst: &ServerInstance) -> Res<String> {
    inst.shared.as_ref().map(|s| s.group_id.clone()).ok_or_else(|| "Este servidor no está compartido".to_string())
}

/// Nombre del túnel en la cuenta de playit (reutilizable si se vuelve a vincular).
pub fn tunnel_name(group: &str) -> String {
    let g: String = group.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(16).collect();
    format!("serverhub-{g}")
}

/// Código de vinculación: 5 bytes aleatorios en hexadecimal (como `playit claim generate`).
pub fn new_claim_code() -> String {
    uuid::Uuid::new_v4().as_bytes()[..5].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn claim_url(code: &str) -> String {
    format!("https://playit.gg/claim/{code}")
}

// ---------- estado del agente en ejecución ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentState {
    /// "starting" | "ready" | "error"
    pub phase: String,
    pub message: String,
}

struct Running {
    pid: i32,
    address: String,
    state: AgentState,
}

static RUN: Mutex<BTreeMap<String, Running>> = Mutex::new(BTreeMap::new());

/// Para `HostInfo`: (dirección, listo, error) si este PC aloja `id` por túnel.
pub fn host_view(id: &str) -> Option<(String, bool, Option<String>)> {
    let r = RUN.lock().unwrap();
    let x = r.get(id)?;
    Some((x.address.clone(), x.state.phase == "ready", (x.state.phase == "error").then(|| x.state.message.clone())))
}

#[derive(Clone)]
pub struct TunnelManager {
    app: AppHandle,
    cancel: std::sync::Arc<Mutex<HashSet<String>>>,
}

#[derive(Clone, Serialize)]
struct PairEvent<'a> {
    id: &'a str,
    message: &'a str,
    url: Option<&'a str>,
}

impl TunnelManager {
    pub fn new(app: AppHandle) -> Self {
        // Comprobación de arranque: un binario roto se detecta aquí y no al intentar hospedar.
        std::thread::spawn(agent::self_check);
        TunnelManager { app, cancel: Default::default() }
    }

    fn st(&self) -> State<'_, AppState> {
        self.app.state::<AppState>()
    }

    fn conf(&self, group: &str) -> TunnelConf {
        self.st().store.read(|c| c.tunnels.get(group).cloned().unwrap_or_default())
    }

    fn progress(&self, id: &str, message: &str, url: Option<&str>) {
        let _ = self.app.emit("tunnel-pair", PairEvent { id, message, url });
    }

    fn console(&self, id: &str, line: &str) {
        self.st().procs.log(id, line);
    }

    // ---------- anfitrión: agente mientras corre el servidor ----------

    /// Lanza el agente si este servidor se hospeda por túnel. Devuelve si se usa el túnel.
    pub fn start(&self, id: &str) -> bool {
        let Some((group, conf)) = self.st().store.read(|c| {
            let i = c.instance(id).ok()?;
            if !view_for(c, i).use_tunnel {
                return None;
            }
            let g = i.shared.as_ref()?.group_id.clone();
            let conf = c.tunnels.get(&g).cloned().unwrap_or_default();
            Some((g, conf))
        }) else {
            return false;
        };
        if RUN.lock().unwrap().contains_key(id) {
            return true;
        }
        let address = format!("{}:{}", conf.info.host, conf.info.port);
        let state = |phase: &str, message: &str| AgentState { phase: phase.into(), message: message.into() };
        let child = agent::binary().and_then(|bin| spawn_agent(&bin, &group, &conf.info.secret));
        let (mut child, secret_file) = match child {
            Ok(c) => c,
            Err(e) => {
                RUN.lock().unwrap().insert(id.to_string(), Running { pid: 0, address, state: state("error", &e) });
                self.console(id, &format!("[ServerHub] Túnel: {e}"));
                return true;
            }
        };
        let pid = child.id().unwrap_or(0) as i32;
        RUN.lock().unwrap().insert(id.to_string(), Running { pid, address: address.clone(), state: state("starting", "") });
        self.console(id, "[ServerHub] Túnel: conectando con playit…");
        let me = self.clone();
        let id = id.to_string();
        tauri::async_runtime::spawn(async move {
            if let Some(err) = child.stderr.take() {
                let mut lines = BufReader::new(err).lines();
                let mut last = String::new();
                while let Ok(Some(l)) = lines.next_line().await {
                    let new = match agent::classify(&l) {
                        Some(agent::Line::Ready) => state("ready", ""),
                        Some(agent::Line::Pending) => state("starting", ""),
                        Some(agent::Line::Problem(m)) => state("error", &m),
                        None => continue,
                    };
                    let key = format!("{}|{}", new.phase, new.message);
                    if key == last {
                        continue;
                    }
                    last = key;
                    match new.phase.as_str() {
                        "ready" => me.console(&id, &format!("[ServerHub] Túnel: listo en {address} ✓")),
                        "error" => me.console(&id, &format!("[ServerHub] Túnel: {}", new.message)),
                        _ => {}
                    }
                    if let Some(r) = RUN.lock().unwrap().get_mut(&id) {
                        r.state = new;
                    }
                    let _ = me.st().cloud.publish_host_info(&id).await;
                }
            }
            let _ = child.wait().await;
            let _ = std::fs::remove_file(&secret_file);
            let stopped_by_us = RUN.lock().unwrap().remove(&id).is_none();
            if !stopped_by_us {
                me.console(&id, "[ServerHub] Túnel: el agente de playit se cerró");
                let _ = me.st().cloud.publish_host_info(&id).await;
            }
        });
        true
    }

    /// Detiene el agente de `id` (si lo hay).
    pub fn stop(&self, id: &str) {
        if let Some(r) = RUN.lock().unwrap().remove(id) {
            if r.pid > 0 {
                crate::process::terminate_tree(r.pid);
            }
        }
    }

    /// Al salir de ServerHub: ningún agente debe quedar vivo.
    pub fn shutdown_all(&self) {
        let all: Vec<Running> = std::mem::take(&mut *RUN.lock().unwrap()).into_values().collect();
        for r in all {
            if r.pid > 0 {
                crate::process::kill_tree(r.pid);
            }
        }
    }

    // ---------- dueño: vincular + crear el túnel ----------

    pub fn cancel_pair(&self, id: &str) {
        self.cancel.lock().unwrap().insert(id.to_string());
    }

    fn cancelled(&self, id: &str) -> bool {
        self.cancel.lock().unwrap().contains(id)
    }

    fn save_info(&self, group: &str, f: impl FnOnce(&mut TunnelInfo)) -> Res<()> {
        self.st().store.write(|c| {
            f(&mut c.tunnels.entry(group.to_string()).or_default().info);
            Ok(())
        })
    }

    fn api(&self, id: &str, secret: Option<String>) -> PlayitApi {
        let app = self.app.clone();
        let id = id.to_string();
        PlayitApi::new(secret, std::sync::Arc::new(move |l: &str| app.state::<AppState>().procs.log(&id, l)))
    }

    /// Arranca el agente con la clave recién obtenida y espera a que conecte con playit
    /// (la web de playit lo ve "en línea"); después lo detiene. Los fallos no impiden seguir.
    async fn warm_up_agent(&self, id: &str, group: &str, secret: &str) {
        let spawned = agent::binary().and_then(|bin| spawn_agent(&bin, group, secret));
        let (mut child, file) = match spawned {
            Ok(x) => x,
            Err(e) => {
                self.console(id, &format!("[ServerHub] playit: no se pudo probar el agente ({e}); se continúa"));
                return;
            }
        };
        self.progress(id, "Conectando el agente con playit.gg…", None);
        let pid = child.id().unwrap_or(0) as i32;
        let mut connected = false;
        if let Some(err) = child.stderr.take() {
            let mut lines = BufReader::new(err).lines();
            let seen = std::sync::Mutex::new(Vec::<String>::new());
            let wait = async {
                while let Ok(Some(l)) = lines.next_line().await {
                    match agent::classify(&l) {
                        Some(agent::Line::Ready | agent::Line::Pending) => return true,
                        Some(agent::Line::Problem(m)) => self.console(id, &format!("[ServerHub] playit agente: {m}")),
                        None => {
                            let mut v = seen.lock().unwrap();
                            v.push(l.replace(secret, "***").chars().take(200).collect());
                            if v.len() > 4 {
                                v.remove(0);
                            }
                        }
                    }
                }
                false
            };
            connected = tokio::time::timeout(Duration::from_secs(60), wait).await.unwrap_or(false);
            if !connected {
                for l in seen.lock().unwrap().iter() {
                    self.console(id, &format!("[ServerHub] playit agente: {l}"));
                }
            }
        }
        self.console(id, &format!("[ServerHub] playit: agente {}", if connected { "conectado" } else { "sin confirmar conexión (se continúa)" }));
        if pid > 0 {
            crate::process::terminate_tree(pid);
        }
        let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        let _ = std::fs::remove_file(&file);
    }

    async fn claim(&self, id: &str) -> Res<String> {
        let api = self.api(id, None);
        let code = new_claim_code();
        let url = claim_url(&code);
        self.progress(id, "Se abrió playit.gg en tu navegador: inicia sesión y acepta la vinculación.", Some(&url));
        let _ = crate::commands::open_folder(url.clone());
        let deadline = tokio::time::Instant::now() + Duration::from_secs(600);
        let mut errors = 0;
        loop {
            if self.cancelled(id) {
                return Err("Vinculación cancelada".into());
            }
            if tokio::time::Instant::now() > deadline {
                return Err("Pasaron 10 minutos sin que se aceptara la vinculación en playit.gg".into());
            }
            match api.claim_setup(&code).await {
                Ok(s) if s == "UserAccepted" => break,
                Ok(s) if s == "UserRejected" => return Err("Rechazaste la vinculación en playit.gg".into()),
                Ok(_) => errors = 0,
                Err(ApiErr::Fail(f)) if f == "CodeExpired" || f == "InvalidCode" => return Err(format!("El código de vinculación no es válido ({f}); inténtalo de nuevo")),
                Err(e) => {
                    errors += 1;
                    if errors > 15 {
                        return Err(e.to_string());
                    }
                }
            }
            // La web de playit solo ve el "agente" en línea mientras /claim/setup se repite; el agente oficial lo hace cada 200 ms.
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let mut last = ApiErr::Transport("sin respuesta".into());
        for _ in 0..15 {
            match api.claim_exchange(&code).await {
                Ok(secret) => return Ok(secret),
                Err(e) => last = e,
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        Err(last.to_string())
    }

    /// Vincula (si hace falta), crea o reutiliza el túnel, ajusta los puertos del servidor y lo comparte con el grupo.
    pub async fn pair(&self, id: &str) -> Res<TunnelView> {
        let inst = self.st().cloud.instance(id)?;
        let spec = self
            .st()
            .registry
            .get(&inst.provider)
            .ok()
            .and_then(|p| p.tunnel_spec())
            .ok_or("El túnel de playit no está disponible para este juego. Abre el puerto en tu router.")?;
        let v = self.st().store.read(|c| view_for(c, &inst));
        if !v.can_pair {
            return Err("Solo quien creó el grupo puede configurar el túnel".into());
        }
        let group = group_of(&inst)?;
        self.cancel.lock().unwrap().remove(id);
        let res = self.pair_inner(id, &inst, &group, spec).await;
        self.cancel.lock().unwrap().remove(id);
        let _ = self.st().cloud.refresh(Some(id.to_string())).await;
        res?;
        Ok(self.st().store.read(|c| view_for(c, &inst)))
    }

    async fn pair_inner(&self, id: &str, inst: &ServerInstance, group: &str, spec: TunnelSpec) -> Res<()> {
        let proto = spec.proto.as_str();
        agent::binary()?;
        if agent::check_error().is_none() {
            // Si la comprobación aún no terminó o falló, se repite aquí (bloqueante y breve).
            let _ = tokio::task::spawn_blocking(agent::self_check).await;
        }
        if let Some(e) = agent::check_error() {
            return Err(e);
        }
        let explain = |e: ApiErr| match e {
            ApiErr::Fail(f) => format!("playit.gg no creó el túnel: {}", api::explain(&f)),
            other => other.to_string(),
        };
        // Con una clave guardada no se vuelve a vincular, salvo que playit diga que ya no es válida.
        let mut secret = self.conf(group).info.secret;
        if !secret.is_empty() {
            match self.api(id, Some(secret.clone())).agent_id().await {
                Err(e) if e.is_auth() => {
                    self.console(id, "[ServerHub] playit: la clave guardada ya no es válida; se vinculará de nuevo");
                    self.save_info(group, |i| *i = TunnelInfo::default())?;
                    secret.clear();
                }
                Err(e) => return Err(explain(e)),
                Ok(_) => {}
            }
        }
        if secret.is_empty() {
            secret = self.claim(id).await?;
            let s = secret.clone();
            self.save_info(group, |i| i.secret = s)?;
        }
        // El agente debe conectar de verdad para quedar registrado (si no, playit responde AgentVersionTooOld al crear).
        self.warm_up_agent(id, group, &secret).await;
        let api = self.api(id, Some(secret.clone()));
        self.progress(id, "Preparando el túnel en playit.gg…", None);
        let agent_id = api.agent_id().await.map_err(explain)?;
        let name = tunnel_name(group);
        let known = self.conf(group).info.tunnel_id;
        let is_ours = |t: &api::TunnelSummary| (t.id == known || t.name == name) && t.port_type == proto && t.port_count >= spec.count;
        let mut tunnel = api.list_tunnels().await.map_err(explain)?.into_iter().find(is_ours);
        // Un túnel atado a otro agente (p. ej. una vinculación anterior) no llegaría a este PC: se reapunta o se recrea.
        if let Some(t) = tunnel.clone().filter(|t| t.origin_agent_id.as_deref().is_some_and(|a| a != agent_id)) {
            self.progress(id, "Reapuntando el túnel a este agente…", None);
            if let Err(e) = api.update_tunnel_origin(&t.id, &agent_id).await {
                self.console(id, &format!("[ServerHub] playit: no se pudo reapuntar el túnel ({e}); se recreará"));
                api.delete_tunnel(&t.id).await.map_err(explain)?;
                tunnel = None;
            } else {
                tunnel = None; // se vuelve a leer para tomar el estado actual
            }
        }
        if tunnel.is_none() && !api.list_tunnels().await.map_err(explain)?.iter().any(is_ours) {
            let mut attempt = 0;
            loop {
                match api.create_tunnel(&agent_id, &name, proto, spec.count).await {
                    Ok(_) => break,
                    // El agente acaba de registrarse: playit puede tardar unos segundos en aceptarlo.
                    Err(ApiErr::Fail(f)) if f == "AgentVersionTooOld" && attempt < 4 => {
                        attempt += 1;
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                    Err(e) => return Err(explain(e)),
                }
            }
        }
        // playit asigna la IP y el puerto unos segundos después de crear el túnel.
        let mut tries = 0;
        let ready = loop {
            let found = match tunnel.take() {
                Some(t) => Some(t),
                None => api.list_tunnels().await.map_err(explain)?.into_iter().find(is_ours),
            };
            if let Some(t) = found {
                if t.port.is_some() && t.host.is_some() {
                    break t;
                }
                if tries >= 20 {
                    let why = t.offline.first().map(|r| api::explain(r)).unwrap_or_else(|| "playit no asignó un puerto a tiempo".into());
                    return Err(format!("El túnel no quedó activo: {why}"));
                }
            } else if tries >= 20 {
                return Err("El túnel no aparece en tu cuenta de playit".into());
            }
            if self.cancelled(id) {
                return Err("Vinculación cancelada".into());
            }
            tries += 1;
            tokio::time::sleep(Duration::from_secs(3)).await;
        };
        let (port, host) = (ready.port.unwrap_or(0), ready.host.clone().unwrap_or_default());
        let info = TunnelInfo {
            secret,
            tunnel_id: ready.id.clone(),
            host,
            hostname: ready.hostname.clone().unwrap_or_default(),
            port,
            udp_port: if spec.count >= 2 { port.saturating_add(1) } else { 0 },
        };
        let i2 = info.clone();
        self.save_info(group, move |x| *x = i2)?;
        self.progress(id, "Ajustando los puertos del servidor…", None);
        self.apply_ports(id, inst, &info, spec).await.map_err(|e| format!("El túnel está listo, pero no se pudieron ajustar los puertos del servidor: {e}. Pulsa «Vincular» otra vez para reintentar."))?;
        self.st().cloud.put_tunnel_file(id, &info).await.map_err(|e| format!("No se pudo compartir el túnel con el grupo: {e}"))?;
        self.progress(id, "Listo", None);
        Ok(())
    }

    /// Los puertos del servidor = puertos públicos del túnel (el agente reenvía a la misma cifra).
    async fn apply_ports(&self, id: &str, inst: &ServerInstance, info: &TunnelInfo, spec: TunnelSpec) -> Res<()> {
        let (current, values) = {
            let s = self.st();
            let p = s.registry.get(&inst.provider)?;
            (p.connection_info(inst), p.tunnel_port_values(info.port))
        };
        let same = |c: &crate::providers::ConnectionInfo| c.port == info.port && (spec.count < 2 || c.udp_port == info.udp_port);
        if current.map(|c| same(&c)) == Some(true) {
            return Ok(());
        }
        let app = self.app.clone();
        let inst2 = inst.clone();
        self.st()
            .cloud
            .edit_config(id, move || {
                let s = app.state::<AppState>();
                let p = s.registry.get(&inst2.provider)?;
                crate::providers::write_settings(p, &inst2, &values)
            })
            .await
    }

    pub async fn unlink(&self, id: &str) -> Res<()> {
        let inst = self.st().cloud.instance(id)?;
        if !self.st().store.read(|c| view_for(c, &inst)).can_pair {
            return Err("Solo quien creó el grupo puede desvincular el túnel".into());
        }
        if RUN.lock().unwrap().contains_key(id) {
            return Err("Detén el servidor primero".into());
        }
        let group = group_of(&inst)?;
        self.st().cloud.delete_tunnel_file(id).await?;
        self.st().store.write(|c| {
            c.tunnels.remove(&group);
            Ok(())
        })?;
        let _ = self.st().cloud.refresh(Some(id.to_string())).await;
        Ok(())
    }

    pub fn set_mode(&self, id: &str, mode: ConnMode) -> Res<()> {
        let inst = self.st().cloud.instance(id)?;
        let group = group_of(&inst)?;
        self.st().store.write(|c| {
            c.tunnels.entry(group).or_default().mode = mode;
            Ok(())
        })
    }
}

/// Escribe el secreto (0600) y lanza el agente sin ventana. Devuelve el proceso y el fichero del secreto.
fn spawn_agent(bin: &std::path::Path, group: &str, secret: &str) -> Res<(tokio::process::Child, std::path::PathBuf)> {
    let dir = serverhub_root().join("tunnel");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe: String = group.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    let file = dir.join(format!("{safe}.secret"));
    write_secret(&file, secret)?;
    #[cfg(windows)]
    let socket = format!(r"\\.\pipe\serverhub-playit-{}", std::process::id());
    #[cfg(not(windows))]
    let socket = dir.join(format!("agent-{}.sock", std::process::id())).display().to_string();
    let mut cmd = Command::new(bin);
    cmd.arg("--secret-path").arg(&file).arg("--socket-path").arg(socket).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    crate::steam::configure(&mut cmd);
    cmd.kill_on_drop(true);
    cmd.spawn().map(|c| (c, file)).map_err(|e| format!("No se pudo iniciar el agente de playit: {e}"))
}

fn write_secret(path: &std::path::Path, secret: &str) -> Res<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(|e| e.to_string())?;
    f.write_all(secret.as_bytes()).map_err(|e| e.to_string())
}

// ---------- comandos ----------

#[tauri::command]
pub fn tunnel_status(s: State<'_, AppState>, id: String) -> Res<TunnelView> {
    s.store.read(|c| c.instance(&id).map(|i| view_for(c, i)))
}

#[tauri::command]
pub async fn tunnel_pair(s: State<'_, AppState>, id: String) -> Res<TunnelView> {
    s.tunnel.pair(&id).await
}

#[tauri::command]
pub fn tunnel_cancel_pair(s: State<'_, AppState>, id: String) {
    s.tunnel.cancel_pair(&id)
}

#[tauri::command]
pub async fn tunnel_unlink(s: State<'_, AppState>, id: String) -> Res<()> {
    s.tunnel.unlink(&id).await
}

#[tauri::command]
pub async fn tunnel_set_mode(s: State<'_, AppState>, id: String, mode: ConnMode) -> Res<()> {
    s.tunnel.set_mode(&id, mode)?;
    let _ = s.cloud.refresh(Some(id)).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_selection() {
        assert!(use_tunnel(ConnMode::Auto, true));
        assert!(use_tunnel(ConnMode::Tunnel, true));
        assert!(!use_tunnel(ConnMode::Direct, true));
        assert!(!use_tunnel(ConnMode::Auto, false));
        assert!(!use_tunnel(ConnMode::Tunnel, false));
    }

    #[test]
    fn claim_code_and_url() {
        let c = new_claim_code();
        assert_eq!(c.len(), 10);
        assert!(c.chars().all(|x| x.is_ascii_hexdigit()));
        assert_eq!(claim_url("0a1b2c3d4e"), "https://playit.gg/claim/0a1b2c3d4e");
    }

    #[test]
    fn tunnel_names_are_short_and_ascii() {
        assert_eq!(tunnel_name("g-ab12"), "serverhub-g-ab12");
        assert!(tunnel_name("ñandú/../x1234567890123456789").len() <= 26);
    }

    #[test]
    fn conf_roundtrip_and_compat() {
        let c = TunnelConf { info: TunnelInfo { secret: "ab".into(), tunnel_id: "t".into(), host: "203.0.113.9".into(), hostname: "h".into(), port: 10233, udp_port: 10234 }, mode: ConnMode::Direct };
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains("\"udpPort\":10234") && j.contains("\"mode\":\"direct\""));
        assert_eq!(serde_json::from_str::<TunnelConf>(&j).unwrap(), c);
        // Configuración a medias (vinculado, sin túnel): no cuenta como configurado.
        let half: TunnelConf = serde_json::from_str(r#"{"secret":"ab"}"#).unwrap();
        assert!(!half.info.configured() && half.mode == ConnMode::Auto);
        assert!(c.info.configured());
    }
}
