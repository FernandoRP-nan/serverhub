//! Integración con la aplicación: estado para la interfaz, bloqueo + latido, descarga al iniciar,
//! subida al parar, reintentos y operaciones de configuración de la "Nube del grupo".

use super::engine::{self, Ctx, EngErr, Progress};
use super::lock::{self as clock, Acquire, Beat};
use super::presence::{self, MemberFile, MemberView};
use super::probe::{self, TestReport};
use super::repo::CloudLock;
use super::s3::{CloudConfig, CloudInput, CloudStore, S3Store};
use crate::commands::{self, AppState};
use crate::hostinfo::{self, HostInfo};
use crate::models::{Peer, ServerInstance, SharedInfo, SharedRole, SyncMode};
use crate::sharing::eval::StartEval;
use crate::sharing::invite::{CloudInvite, InviteV2};
use crate::util::serverhub_root;
use chrono::{DateTime, Duration as CDuration, Local, Utc};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

type Res<T> = Result<T, String>;

const AUTO_PULL_EVERY: Duration = Duration::from_secs(180);
const POLL_EVERY: Duration = Duration::from_secs(60);
const HEARTBEAT_EVERY: Duration = Duration::from_secs(60);
const PRESENCE_EVERY: Duration = Duration::from_secs(120);
const MEMBERS_REFRESH_BG: Duration = Duration::from_secs(170);
const MEMBERS_REFRESH_UI: Duration = Duration::from_secs(15);
const PUSH_BACKOFF_SECS: [u64; 5] = [5, 15, 30, 60, 120];

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteInfo {
    pub generation: u64,
    pub host_name: Option<String>,
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudHost {
    pub device_id: String,
    pub name: String,
    pub started_at: DateTime<Utc>,
    pub heartbeat_at: DateTime<Utc>,
    pub is_me: bool,
    pub stale: bool,
    /// Cómo unirse (lo publica el anfitrión cuando el servidor ya está listo).
    pub info: Option<HostInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudStatus {
    pub instance_id: String,
    pub provider: String,
    pub bucket: String,
    pub endpoint: String,
    pub atomic_lock: bool,
    /// "idle" | "acquiring" | "pulling" | "pushing" | "error"
    pub phase: String,
    pub percent: f64,
    pub message: String,
    pub remote: Option<RemoteInfo>,
    pub local_generation: u64,
    pub host: Option<CloudHost>,
    /// Hay un servidor (o una subida pendiente) con el bloqueo en nuestras manos.
    pub hosting: bool,
    pub push_failed: bool,
    pub error: Option<String>,
    pub start: StartEval,
    pub checked_at: Option<DateTime<Utc>>,
    /// Resumen de la última subida/descarga (informativo).
    pub last_result: Option<String>,
    /// Miembros del grupo (de `members/` en el bucket).
    pub members: Vec<MemberView>,
    /// El dueño te quitó de la lista de miembros.
    pub removed: bool,
    /// Túnel (playit.gg) del grupo en este PC.
    pub tunnel: Option<crate::tunnel::TunnelView>,
}

impl CloudStatus {
    fn new(id: &str, cfg: &CloudConfig) -> Self {
        CloudStatus {
            instance_id: id.to_string(),
            provider: cfg.provider.clone(),
            bucket: cfg.bucket.clone(),
            endpoint: cfg.endpoint.clone(),
            atomic_lock: cfg.atomic_lock,
            phase: "idle".into(),
            percent: 0.0,
            message: String::new(),
            remote: None,
            local_generation: 0,
            host: None,
            hosting: false,
            push_failed: false,
            error: None,
            start: StartEval::Go,
            checked_at: None,
            last_result: None,
            members: vec![],
            removed: false,
            tunnel: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    pub generation: u64,
    pub created_at: DateTime<Utc>,
    pub is_current: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct HandoffDone<'a> {
    id: &'a str,
    name: &'a str,
}

#[derive(Clone)]
struct Session {
    lock: CloudLock,
    etag: String,
    lost: bool,
}

#[derive(Default)]
struct Rt {
    status: HashMap<String, CloudStatus>,
    sessions: HashMap<String, Session>,
    finishing: HashSet<String>,
    watching: HashSet<String>,
    stores: HashMap<String, (CloudConfig, Arc<S3Store>)>,
    last_emit: Option<String>,
    last_progress: Option<Instant>,
    member_cache: HashMap<String, HashMap<String, (String, MemberFile)>>,
    members_at: HashMap<String, Instant>,
    joined: HashMap<String, DateTime<Utc>>,
    pres_last: HashMap<String, (Instant, (String, u64, bool))>,
}

struct Inner {
    rt: Mutex<Rt>,
    /// Una operación pesada (arrancar, subir, restaurar…) por servidor a la vez.
    ops: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Serializa latido y liberación del bloqueo (comparten ETag).
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

#[derive(Clone)]
pub struct CloudManager {
    app: AppHandle,
    inner: Arc<Inner>,
}

/// Entradas de la decisión de descargar sola la última versión.
pub struct PullCtx {
    pub status: crate::process::ServerStatus,
    /// Tenemos el bloqueo (servidor arrancando/parado con subida pendiente) o una subida en curso.
    pub holds_lock: bool,
    /// Otra operación de nube en curso para este servidor.
    pub busy: bool,
    pub head_gen: Option<u64>,
    pub local_gen: u64,
    pub have_data: bool,
    /// Pulsado a mano («Comprobar ahora»): ignora el interruptor.
    pub manual: bool,
    pub toggle: bool,
}

/// ¿Descargar ahora la versión de la nube? Nunca con el servidor activo ni con el bloqueo en nuestras manos.
pub fn should_auto_pull(c: &PullCtx) -> bool {
    if c.status.is_active() || c.holds_lock || c.busy {
        return false;
    }
    if !c.manual && !c.toggle {
        return false;
    }
    match c.head_gen {
        None => false,
        Some(h) => h > c.local_gen || !c.have_data,
    }
}

pub enum StartPrep {
    Ready,
    Confirm(Vec<String>),
}

fn human_bytes(b: u64) -> String {
    const U: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 3 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} B") } else { format!("{v:.1} {}", U[i]) }
}

pub fn hhmm(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%H:%M").to_string()
}

pub fn is_cloud(i: &ServerInstance) -> bool {
    i.shared.as_ref().map(|s| s.sync_mode == SyncMode::Cloud).unwrap_or(false)
}

impl CloudManager {
    pub fn new(app: AppHandle) -> Self {
        CloudManager {
            app,
            inner: Arc::new(Inner { rt: Mutex::new(Rt::default()), ops: Mutex::new(HashMap::new()), locks: Mutex::new(HashMap::new()) }),
        }
    }

    fn st(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }
    fn rt<R>(&self, f: impl FnOnce(&mut Rt) -> R) -> R {
        f(&mut self.inner.rt.lock().unwrap())
    }
    fn gate(map: &Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        map.lock().unwrap().entry(id.to_string()).or_default().clone()
    }

    fn device_name(&self) -> String {
        self.st().sync.device_name()
    }

    fn device_id(&self) -> Res<String> {
        if let Some(d) = self.st().store.read(|c| c.device_id.clone()) {
            return Ok(d);
        }
        self.st().store.write(|c| {
            Ok(c.device_id.get_or_insert_with(|| uuid::Uuid::new_v4().to_string()).clone())
        })
    }

    pub fn instance(&self, id: &str) -> Res<ServerInstance> {
        let inst = self.st().store.read(|c| c.instance(id).cloned())?;
        if !is_cloud(&inst) {
            return Err("Este servidor no usa la nube del grupo".into());
        }
        Ok(inst)
    }

    fn config_of(&self, inst: &ServerInstance) -> Res<CloudConfig> {
        let g = &inst.shared.as_ref().ok_or("Este servidor no está compartido")?.group_id;
        self.st().store.read(|c| c.cloud.get(g).cloned()).ok_or_else(|| "Falta la configuración de la nube de este grupo".to_string())
    }

    /// Almacén del grupo + id y nombre de este dispositivo, para los ficheros de control (apagado remoto).
    pub fn control_access(&self, id: &str) -> Res<(Arc<dyn super::s3::CloudStore>, String, String)> {
        let inst = self.instance(id)?;
        let (store, _) = self.store_for(&inst)?;
        Ok((store as Arc<dyn super::s3::CloudStore>, self.device_id()?, self.device_name()))
    }

    fn store_for(&self, inst: &ServerInstance) -> Res<(Arc<S3Store>, CloudConfig)> {
        let cfg = self.config_of(inst)?;
        let g = inst.shared.as_ref().map(|s| s.group_id.clone()).unwrap_or_default();
        if let Some((c, s)) = self.rt(|r| r.stores.get(&g).cloned()) {
            if c == cfg {
                return Ok((s, cfg));
            }
        }
        let s = Arc::new(S3Store::new(cfg.clone())?);
        self.rt(|r| r.stores.insert(g, (cfg.clone(), s.clone())));
        Ok((s, cfg))
    }

    // ---------- estado ----------

    pub fn statuses(&self) -> Vec<CloudStatus> {
        let mut v: Vec<CloudStatus> = self.rt(|r| r.status.values().cloned().collect());
        v.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));
        v
    }

    fn emit(&self, force: bool) {
        let v = self.statuses();
        let json = serde_json::to_string(&v).unwrap_or_default();
        let changed = self.rt(|r| {
            let c = r.last_emit.as_deref() != Some(json.as_str());
            if c || force {
                r.last_emit = Some(json);
            }
            c
        });
        if changed {
            let _ = self.app.emit("cloud-update", v);
        }
    }

    fn update(&self, id: &str, cfg: Option<&CloudConfig>, f: impl FnOnce(&mut CloudStatus)) {
        self.rt(|r| {
            let s = r.status.entry(id.to_string()).or_insert_with(|| {
                CloudStatus::new(id, cfg.unwrap_or(&CloudConfig {
                    provider: String::new(),
                    endpoint: String::new(),
                    region: String::new(),
                    bucket: String::new(),
                    prefix: String::new(),
                    access_key_id: String::new(),
                    secret: String::new(),
                    atomic_lock: true,
                }))
            });
            f(s);
        });
        self.emit(false);
    }

    fn set_phase(&self, id: &str, phase: &str, msg: &str) {
        self.update(id, None, |s| {
            s.phase = phase.into();
            s.message = msg.into();
            s.percent = 0.0;
            if phase != "error" {
                s.error = None;
            }
            s.start = match phase {
                "acquiring" | "pulling" => StartEval::Wait { message: msg.into() },
                _ => StartEval::Go,
            };
        });
    }

    fn on_progress(&self, id: &str, mode: &str, p: Progress) {
        let (msg, pct) = match (p.phase, mode) {
            ("scan", _) => ("Analizando el mundo…".to_string(), 0.0),
            ("cleanup", _) => ("Terminando…".to_string(), 99.0),
            ("upload", _) => {
                let pct = if p.total == 0 { 100.0 } else { (p.done as f64 / p.total as f64 * 100.0).min(100.0) };
                (format!("Subiendo mundo a la nube… {}%", pct.floor() as u32), pct)
            }
            _ => {
                let pct = if p.total == 0 { 100.0 } else { (p.done as f64 / p.total as f64 * 100.0).min(100.0) };
                (format!("Descargando el mundo de la nube… {}%", pct.floor() as u32), pct)
            }
        };
        let phase = if mode == "pushing" { "pushing" } else { "pulling" };
        let throttle_ok = self.rt(|r| {
            let ok = r.last_progress.map(|t| t.elapsed() >= Duration::from_millis(200)).unwrap_or(true) || p.done >= p.total;
            if ok {
                r.last_progress = Some(Instant::now());
            }
            ok
        });
        let first = self.rt(|r| r.status.get(id).map(|s| s.phase != phase).unwrap_or(true));
        if !throttle_ok && !first {
            return;
        }
        self.update(id, None, |s| {
            s.phase = phase.into();
            s.percent = pct;
            s.message = msg.clone();
            s.start = StartEval::Wait { message: msg };
        });
    }

    fn fail(&self, id: &str, msg: &str, push_failed: bool) {
        self.update(id, None, |s| {
            s.phase = "error".into();
            s.error = Some(msg.to_string());
            s.message = msg.to_string();
            s.push_failed = push_failed;
            s.start = StartEval::Go;
        });
    }

    fn have_data(&self, inst: &ServerInstance) -> bool {
        self.st()
            .registry
            .get(&inst.provider)
            .ok()
            .and_then(|p| p.config_files(inst).into_iter().next())
            .map(|f| f.path.is_file())
            .unwrap_or(true)
    }

    // ---------- sondeo ----------

    pub fn spawn_loop(&self) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            loop {
                me.poll_all().await;
                tokio::time::sleep(POLL_EVERY).await;
            }
        });
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(6)).await;
            loop {
                for inst in me.cloud_instances() {
                    me.write_presence(&inst.id).await;
                }
                tokio::time::sleep(PRESENCE_EVERY).await;
            }
        });
    }

    /// Cada pocos minutos, descarga las versiones nuevas de los grupos que lo tienen activado.
    pub fn spawn_auto_pull_loop(&self) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            loop {
                for inst in me.cloud_instances() {
                    let _ = me.sync_latest(&inst.id, false).await;
                }
                tokio::time::sleep(AUTO_PULL_EVERY).await;
            }
        });
    }

    /// Comprueba la nube y descarga la última versión si procede. `manual` = botón «Comprobar ahora»
    /// (ignora el interruptor y espera si hay otra operación). Devuelve la versión descargada.
    pub async fn sync_latest(&self, id: &str, manual: bool) -> Res<Option<u64>> {
        let inst = self.instance(id)?;
        let gate = Self::gate(&self.inner.ops, id);
        let _g = if manual {
            gate.lock().await
        } else {
            match gate.try_lock() {
                Ok(g) => g,
                Err(_) => return Ok(None),
            }
        };
        let (store, _cfg) = self.store_for(&inst)?;
        self.poll_one(&inst).await;
        let head = engine::read_head(&*store).await.map_err(|e| e.to_string())?.map(|(h, _)| h.generation);
        let toggle = inst.shared.as_ref().map(|s| s.auto_pull).unwrap_or(true);
        let c = PullCtx {
            status: self.st().procs.status(id),
            holds_lock: self.rt(|r| r.sessions.contains_key(id) || r.finishing.contains(id)),
            busy: self.rt(|r| r.status.get(id).map(|s| matches!(s.phase.as_str(), "acquiring" | "pulling" | "pushing")).unwrap_or(false)),
            head_gen: head,
            local_gen: engine::read_state(&inst.data_dir).synced_generation,
            have_data: self.have_data(&inst),
            manual,
            toggle,
        };
        if !should_auto_pull(&c) {
            return Ok(None);
        }
        self.set_phase(id, "pulling", "Descargando la última versión…");
        match self.run_pull(&inst, &*store, None).await {
            Ok(out) => {
                let other = self.rt(|r| r.status.get(id).and_then(|s| s.host.as_ref().map(|h| !h.is_me && !h.stale)).unwrap_or(false));
                let mut text = format!("Actualizado a la versión {}", out.generation);
                if other {
                    text.push_str(" (última versión subida; quien lo hospeda aún puede tener cambios nuevos)");
                }
                if out.backed_up > 0 {
                    text.push_str(&format!(". {} archivo(s) tuyos se guardaron en .serverhub/cloud-backup", out.backed_up));
                }
                self.update(id, None, |s| s.last_result = Some(text));
                self.set_phase(id, "idle", "");
                self.poll_one(&inst).await;
                self.kick_presence(id);
                let _ = self.app.emit("cloud-pulled", serde_json::json!({ "id": id }));
                Ok(Some(out.generation))
            }
            Err(e) => {
                if manual {
                    self.fail(id, &e, false);
                    Err(e)
                } else {
                    self.set_phase(id, "idle", "");
                    self.update(id, None, |s| s.last_result = Some(format!("No se pudo descargar la versión nueva: {e}")));
                    Ok(None)
                }
            }
        }
    }

    pub fn set_auto_pull(&self, id: &str, enabled: bool) -> Res<()> {
        self.instance(id)?;
        self.st().store.write(|c| {
            let i = c.instances.iter_mut().find(|i| i.id == id).ok_or("Servidor no encontrado")?;
            if let Some(s) = i.shared.as_mut() {
                s.auto_pull = enabled;
            }
            Ok(())
        })
    }

    fn cloud_instances(&self) -> Vec<ServerInstance> {
        self.st().store.read(|c| c.instances.iter().filter(|i| is_cloud(i)).cloned().collect())
    }

    pub async fn poll_all(&self) {
        let list = self.cloud_instances();
        let ids: HashSet<String> = list.iter().map(|i| i.id.clone()).collect();
        self.rt(|r| {
            r.status.retain(|k, _| ids.contains(k));
        });
        for inst in list {
            self.poll_one(&inst).await;
            self.refresh_members(&inst.id, false).await;
        }
        self.emit(false);
    }

    pub async fn poll_one(&self, inst: &ServerInstance) {
        let Ok((store, cfg)) = self.store_for(inst) else {
            self.update(&inst.id, None, |s| s.error = Some("Falta la configuración de la nube".into()));
            return;
        };
        let busy = self.rt(|r| r.status.get(&inst.id).map(|s| matches!(s.phase.as_str(), "acquiring" | "pulling" | "pushing")).unwrap_or(false));
        if busy {
            return;
        }
        let me = self.device_id().unwrap_or_default();
        self.sync_tunnel(inst, &*store).await;
        let tunnel = self.st().store.read(|c| c.instance(&inst.id).ok().map(|i| crate::tunnel::view_for(c, i)));
        let head = engine::read_head(&*store).await;
        let lock = clock::read_lock(&*store).await;
        let now = Utc::now();
        let local_gen = engine::read_state(&inst.data_dir).synced_generation;
        let have_data = self.have_data(inst);
        let role_member = inst.shared.as_ref().map(|s| s.role == SharedRole::Member).unwrap_or(false);
        let active = self.st().procs.status(&inst.id).is_active();
        self.update(&inst.id, Some(&cfg), |s| {
            s.provider = cfg.provider.clone();
            s.bucket = cfg.bucket.clone();
            s.endpoint = cfg.endpoint.clone();
            s.atomic_lock = cfg.atomic_lock;
            s.local_generation = local_gen;
            s.checked_at = Some(now);
            s.tunnel = tunnel;
            let mut err: Option<String> = None;
            match &head {
                Ok(Some((h, _))) => {
                    s.remote = Some(RemoteInfo { generation: h.generation, host_name: h.host_name.clone(), updated_at: h.updated_at })
                }
                Ok(None) => s.remote = None,
                Err(e) => err = Some(e.to_string()),
            }
            let mut blocked: Option<String> = None;
            match &lock {
                Ok(l) => {
                    s.host = l.as_ref().map(|(l, _)| {
                        let stale = matches!(clock::decide(Some(l), &me, now), crate::sharing::lock::LockDecision::Stale { .. });
                        CloudHost {
                            device_id: l.host_device_id.clone(),
                            name: l.host_name.clone(),
                            started_at: l.started_at,
                            heartbeat_at: l.heartbeat_at,
                            is_me: l.host_device_id == me,
                            stale,
                            info: l.host_info.clone(),
                        }
                    });
                    if let Some(h) = &s.host {
                        if !h.is_me && !h.stale && !active {
                            blocked = Some(format!("Lo tiene prendido {} desde {}", h.name, hhmm(h.started_at)));
                        }
                    }
                }
                Err(e) => err = err.or(Some(e.to_string())),
            }
            if blocked.is_none() && s.remote.is_none() && role_member && !have_data && err.is_none() {
                blocked = Some("Aún no hay un mundo en la nube: quien creó el grupo debe subirlo primero".into());
            }
            s.start = match blocked {
                Some(message) => StartEval::Blocked { message },
                None => StartEval::Go,
            };
            if s.phase == "idle" || s.phase == "error" && !s.push_failed {
                s.error = err.clone();
                s.phase = if err.is_some() { "error".into() } else { "idle".into() };
                if let Some(e) = &err {
                    s.message = e.clone();
                } else {
                    s.message.clear();
                }
            }
        });
    }

    pub async fn refresh(&self, id: Option<String>) -> Vec<CloudStatus> {
        match id {
            Some(i) => {
                if let Ok(inst) = self.instance(&i) {
                    self.poll_one(&inst).await;
                }
            }
            None => self.poll_all().await,
        }
        self.statuses()
    }

    // ---------- arranque ----------

    pub async fn begin_start(&self, id: &str, confirmed: bool) -> Res<StartPrep> {
        let gate = Self::gate(&self.inner.ops, id);
        let _g = gate.lock().await;
        let inst = self.instance(id)?;
        let (store, cfg) = self.store_for(&inst)?;
        let dev = self.device_id()?;
        let name = self.device_name();
        self.update(id, Some(&cfg), |_| {});
        self.set_phase(id, "acquiring", "Reservando el servidor en la nube…");
        let acq = match clock::acquire(&*store, &dev, &name, Utc::now(), confirmed, cfg.atomic_lock).await {
            Ok(a) => a,
            Err(e) => {
                self.set_phase(id, "idle", "");
                return Err(e.to_string());
            }
        };
        match acq {
            Acquire::Held { name, since } => {
                self.set_phase(id, "idle", "");
                return Err(format!("Lo tiene prendido {name} desde {}", hhmm(since)));
            }
            Acquire::StaleNeedsConfirm { name, .. } => {
                self.set_phase(id, "idle", "");
                return Ok(StartPrep::Confirm(vec![format!(
                    "Parece que {name} se desconectó sin apagar el servidor. Si arrancas tomarás su lugar y podrías perder los cambios que no llegó a subir."
                )]));
            }
            Acquire::Acquired { etag, lock } => {
                self.rt(|r| r.sessions.insert(id.to_string(), Session { lock, etag, lost: false }));
                self.update(id, None, |s| s.hosting = true);
                self.spawn_heartbeat(id.to_string());
                self.kick_presence(id);
            }
        }
        if let Err(e) = self.pull_if_needed(&inst, &*store, &cfg).await {
            self.abort_session(id).await;
            self.fail(id, &e, false);
            return Err(e);
        }
        self.set_phase(id, "idle", "");
        self.kick_presence(id);
        Ok(StartPrep::Ready)
    }

    async fn pull_if_needed(&self, inst: &ServerInstance, store: &dyn CloudStore, _cfg: &CloudConfig) -> Res<()> {
        let head = engine::read_head(store).await.map_err(|e| e.to_string())?;
        let synced = engine::read_state(&inst.data_dir).synced_generation;
        let have = self.have_data(inst);
        match head {
            None => {
                if !have {
                    return Err("Aún no hay un mundo en la nube: quien creó el grupo debe subirlo primero".into());
                }
                Ok(())
            }
            Some((h, _)) if h.generation > synced || !have => {
                self.set_phase(&inst.id, "pulling", "Descargando el mundo de la nube…");
                self.run_pull(inst, store, None).await.map(|_| ())
            }
            Some(_) => Ok(()),
        }
    }

    async fn run_pull(&self, inst: &ServerInstance, store: &dyn CloudStore, target: Option<u64>) -> Res<engine::PullOutcome> {
        let (me, id) = (self.clone(), inst.id.clone());
        let prog = move |p: Progress| me.on_progress(&id, "pulling", p);
        let name = self.device_name();
        let ctx = Ctx {
            store,
            dir: &inst.data_dir,
            server: &inst.server_name,
            host_name: &name,
            progress: &prog,
            gc_grace: CDuration::minutes(60),
            keep: engine::KEEP_SNAPSHOTS,
        };
        let out = engine::pull(&ctx, target).await.map_err(|e| e.to_string())?;
        let mut text = format!(
            "Descargada la versión {} ({} archivos, {}; {} borrados)",
            out.generation, out.files_written, human_bytes(out.downloaded_bytes), out.files_deleted
        );
        if out.backed_up > 0 {
            text.push_str(&format!(". {} archivo(s) tuyos se guardaron en .serverhub/cloud-backup", out.backed_up));
        }
        self.update(&inst.id, None, |s| s.last_result = Some(text));
        Ok(out)
    }

    async fn run_push(&self, inst: &ServerInstance, store: &dyn CloudStore) -> Result<engine::PushOutcome, EngErr> {
        let (me, id) = (self.clone(), inst.id.clone());
        let prog = move |p: Progress| me.on_progress(&id, "pushing", p);
        let name = self.device_name();
        let ctx = Ctx {
            store,
            dir: &inst.data_dir,
            server: &inst.server_name,
            host_name: &name,
            progress: &prog,
            gc_grace: CDuration::minutes(60),
            keep: engine::KEEP_SNAPSHOTS,
        };
        engine::push(&ctx).await
    }

    // ---------- bloqueo y latido ----------

    fn spawn_heartbeat(&self, id: String) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(HEARTBEAT_EVERY).await;
                let Some(sess) = me.rt(|r| r.sessions.get(&id).cloned()) else { break };
                if sess.lost {
                    break;
                }
                let Ok(inst) = me.instance(&id) else { break };
                let Ok((store, cfg)) = me.store_for(&inst) else { continue };
                let gate = Self::gate(&me.inner.locks, &id);
                let _g = gate.lock().await;
                // Releída bajo la compuerta: puede haberse liberado mientras esperábamos.
                let Some(sess) = me.rt(|r| r.sessions.get(&id).cloned()) else { break };
                let mut lock = sess.lock.clone();
                match clock::heartbeat(&*store, &mut lock, &sess.etag, Utc::now(), cfg.atomic_lock).await {
                    Ok(Beat::Ok(etag)) => {
                        me.rt(|r| {
                            if let Some(s) = r.sessions.get_mut(&id) {
                                s.etag = etag;
                                s.lock = lock;
                            }
                        });
                    }
                    Ok(Beat::Lost) => {
                        me.rt(|r| {
                            if let Some(s) = r.sessions.get_mut(&id) {
                                s.lost = true;
                            }
                        });
                        me.fail(&id, "Otro PC tomó el control del servidor mientras estabas sin conexión. Tus cambios no se subirán; siguen en este PC.", false);
                        break;
                    }
                    Err(_) => {} // sin red: se reintenta en el siguiente latido
                }
            }
        });
    }

    async fn release_session(&self, id: &str) {
        let gate = Self::gate(&self.inner.locks, id);
        let _g = gate.lock().await;
        let Some(sess) = self.rt(|r| r.sessions.remove(id)) else { return };
        self.update(id, None, |s| s.hosting = false);
        self.kick_presence(id);
        let Ok(inst) = self.instance(id) else { return };
        let Ok((store, _)) = self.store_for(&inst) else { return };
        if sess.lost {
            return;
        }
        for attempt in 0..3u64 {
            match clock::release(&*store, &sess.etag).await {
                Ok(_) => return,
                Err(_) => tokio::time::sleep(Duration::from_secs(2 * (attempt + 1))).await,
            }
        }
    }

    async fn abort_session(&self, id: &str) {
        self.release_session(id).await;
    }

    // ---------- anfitrión: latido mientras corre, subida al parar ----------

    pub fn begin_hosting(&self, id: String) {
        if !self.rt(|r| r.watching.insert(id.clone())) {
            return;
        }
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut published = false;
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let st = me.st().procs.status(&id);
                if st.is_active() {
                    if st == crate::process::ServerStatus::Running && !published {
                        published = true;
                        let m2 = me.clone();
                        let id2 = id.clone();
                        tauri::async_runtime::spawn(async move {
                            // Con túnel, el agente de playit corre mientras este PC aloja el servidor.
                            m2.st().tunnel.start(&id2);
                            let _ = m2.publish_host_info(&id2).await;
                        });
                    }
                    continue;
                }
                break;
            }
            me.rt(|r| r.watching.remove(&id));
            me.st().tunnel.stop(&id);
            if clock::push_needed(me.st().procs.reached_running(&id)) {
                me.finish_hosting(&id).await;
            } else {
                // Nunca llegó a estar listo: se libera el bloqueo sin subir nada.
                me.cancel_start(&id).await;
            }
        });
    }

    /// Sube el mundo (con reintentos) y libera el bloqueo.
    pub async fn finish_hosting(&self, id: &str) {
        if !self.rt(|r| r.finishing.insert(id.to_string())) {
            return;
        }
        self.finish_inner(id).await;
        self.rt(|r| r.finishing.remove(id));
    }

    async fn finish_inner(&self, id: &str) {
        let Some(sess) = self.rt(|r| r.sessions.get(id).cloned()) else { return };
        let Ok(inst) = self.instance(id) else { return };
        if sess.lost {
            self.rt(|r| r.sessions.remove(id));
            self.update(id, None, |s| s.hosting = false);
            return;
        }
        let Ok((store, _)) = self.store_for(&inst) else { return };
        let mut attempt = 0usize;
        loop {
            self.set_phase(id, "pushing", "Analizando el mundo…");
            match self.run_push(&inst, &*store).await {
                Ok(out) => {
                    self.release_session(id).await;
                    self.set_phase(id, "idle", "");
                    let result = if out.unchanged {
                        "Sin cambios que subir".to_string()
                    } else {
                        format!("Subida la versión {} ({} archivos, {} en {} paquetes)", out.generation, out.files, human_bytes(out.uploaded_bytes), out.packs_uploaded)
                    };
                    let gc_err = out.gc.error.clone();
                    self.update(id, None, |s| {
                        s.last_result = Some(match gc_err { Some(e) => format!("{result}. Limpieza pendiente: {e}"), None => result });
                        s.push_failed = false;
                        s.local_generation = out.generation;
                        s.remote = Some(RemoteInfo { generation: out.generation, host_name: Some(self.device_name()), updated_at: Some(Utc::now()) });
                        s.host = None;
                    });
                    let _ = self.app.emit("handoff-done", HandoffDone { id: &inst.id, name: &inst.name });
                    use tauri_plugin_notification::NotificationExt;
                    let _ = self
                        .app
                        .notification()
                        .builder()
                        .title("ServerHub")
                        .body(format!("Ya puedes apagar la PC: «{}» está guardado en la nube.", inst.name))
                        .show();
                    return;
                }
                Err(e) if e.is_transient() && attempt < PUSH_BACKOFF_SECS.len() => {
                    let wait = PUSH_BACKOFF_SECS[attempt];
                    attempt += 1;
                    for left in (1..=wait).rev() {
                        self.set_phase(id, "pushing", &format!("Sin conexión con la nube. Reintentando en {left} s…"));
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
                Err(e) => {
                    let msg = match e {
                        EngErr::Cloud(_) => format!("No se pudo subir el mundo a la nube: {e}. El servidor sigue reservado a tu nombre; pulsa «Reintentar»."),
                        other => format!("{other}"),
                    };
                    self.fail(id, &msg, true);
                    return;
                }
            }
        }
    }

    /// Botón «Reintentar» tras un fallo de subida.
    pub async fn retry_push(&self, id: &str) -> Res<()> {
        let inst = self.instance(id)?;
        if self.st().procs.status(&inst.id).is_active() {
            return Err("Detén el servidor primero".into());
        }
        if self.rt(|r| !r.sessions.contains_key(id)) {
            return Err("No hay nada pendiente de subir".into());
        }
        self.finish_hosting(id).await;
        Ok(())
    }

    /// Hay subidas/descargas en curso o servidores parados con la subida pendiente.
    pub fn busy(&self) -> bool {
        let ids: Vec<(String, bool)> = self.rt(|r| {
            r.sessions.keys().map(|k| (k.clone(), r.status.get(k).map(|s| s.push_failed).unwrap_or(false))).collect()
        });
        let any_session = ids.iter().any(|(id, _)| !self.st().procs.status(id).is_active());
        any_session || self.rt(|r| r.status.values().any(|s| matches!(s.phase.as_str(), "pulling" | "pushing" | "acquiring")))
    }

    /// ¿Esta instancia tiene una subida/descarga en curso o pendiente?
    pub fn busy_for(&self, id: &str) -> bool {
        self.rt(|r| r.sessions.contains_key(id) || r.status.get(id).map(|s| matches!(s.phase.as_str(), "pulling" | "pushing" | "acquiring")).unwrap_or(false))
    }

    /// Antes de salir: lanza la subida de los servidores ya parados.
    pub async fn finalize_pending(&self) {
        let ids: Vec<String> = self.rt(|r| r.sessions.keys().cloned().collect());
        for id in ids {
            if !self.st().procs.status(&id).is_active() {
                self.finish_hosting(&id).await;
            }
        }
    }

    /// Espera a que terminen las subidas. Error si alguna falló (no se debe cerrar sin forzar).
    pub async fn wait_pushes(&self) -> Res<()> {
        loop {
            let (finishing, failed) = self.rt(|r| {
                let failed: Vec<String> = r
                    .status
                    .values()
                    .filter(|s| s.push_failed && r.sessions.contains_key(&s.instance_id))
                    .map(|s| s.error.clone().unwrap_or_default())
                    .collect();
                (!r.finishing.is_empty(), failed)
            });
            if !finishing {
                return match failed.first() {
                    Some(e) => Err(format!("La subida a la nube no se completó. {e}")),
                    None => Ok(()),
                };
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Reengancha servidores que seguían en marcha al reiniciar ServerHub.
    pub fn resume_sessions(&self) {
        for inst in self.cloud_instances() {
            if !self.st().procs.status(&inst.id).is_active() {
                continue;
            }
            let me = self.clone();
            tauri::async_runtime::spawn(async move {
                let Ok((store, _)) = me.store_for(&inst) else { return };
                let Ok(dev) = me.device_id() else { return };
                if let Ok(Some((l, etag))) = clock::read_lock(&*store).await {
                    if l.host_device_id == dev {
                        me.rt(|r| r.sessions.insert(inst.id.clone(), Session { lock: l, etag, lost: false }));
                        me.update(&inst.id, None, |s| s.hosting = true);
                        me.spawn_heartbeat(inst.id.clone());
                        me.begin_hosting(inst.id.clone());
                    }
                }
            });
        }
    }

    /// Liberación manual del bloqueo (el nuestro de una sesión anterior, o uno abandonado si eres el dueño).
    pub async fn force_release(&self, id: &str) -> Res<()> {
        let inst = self.instance(id)?;
        let (store, _) = self.store_for(&inst)?;
        let dev = self.device_id()?;
        let owner = inst.shared.as_ref().map(|s| s.role == SharedRole::Owner).unwrap_or(false);
        let active = self.st().procs.status(id).is_active() || self.rt(|r| r.sessions.contains_key(id));
        match clock::force_release(&*store, &dev, owner, active, Utc::now()).await.map_err(|e| e.to_string())? {
            clock::Forced::Denied(m) => Err(m),
            _ => {
                self.poll_one(&inst).await;
                self.refresh_members(id, true).await;
                Ok(())
            }
        }
    }

    /// El servidor no llegó a arrancar: se libera el bloqueo sin subir nada.
    pub async fn cancel_start(&self, id: &str) {
        self.release_session(id).await;
        self.set_phase(id, "idle", "");
    }

    // ---------- configuración ----------

    pub async fn test(&self, input: &CloudInput) -> Res<TestReport> {
        let cfg = CloudConfig::from_input(input, "serverhub/_probe/")?;
        let store = S3Store::new(cfg)?;
        Ok(probe::test_connection(&store).await)
    }

    fn new_ids() -> (String, String) {
        (
            format!("sh-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]),
            format!("g-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]),
        )
    }

    /// Valida y prueba la conexión; devuelve la configuración definitiva (con `atomic_lock` detectado).
    async fn checked_config(&self, input: &CloudInput, group_id: &str) -> Res<CloudConfig> {
        let mut cfg = CloudConfig::from_input(input, &format!("serverhub/{group_id}/"))?;
        let store = S3Store::new(cfg.clone())?;
        let rep = probe::test_connection(&store).await;
        if !rep.ok {
            return Err(rep.message);
        }
        cfg.atomic_lock = rep.atomic_lock;
        Ok(cfg)
    }

    /// Convierte un servidor en compartido por nube. Después hay que llamar a `upload_world`.
    pub async fn share(&self, id: &str, input: &CloudInput) -> Res<String> {
        let st = self.st();
        if st.procs.status(id).is_active() {
            return Err("Detén el servidor antes de compartirlo".into());
        }
        let inst = st.store.read(|c| c.instance(id).cloned())?;
        if inst.shared.is_some() {
            return Err("Este servidor ya está compartido".into());
        }
        self.device_id()?;
        let (folder_id, group_id) = Self::new_ids();
        let cfg = self.checked_config(input, &group_id).await?;
        let own_dir = inst.data_dir.starts_with(serverhub_root().join("instances"));
        let (target, created) = if own_dir {
            (id.to_string(), false)
        } else {
            let dir = serverhub_root().join("shared").join(&folder_id).join(st.registry.get(&inst.provider)?.data_dir_name());
            let new_id = commands::do_clone_to(&st, id, &format!("{} (compartido)", inst.name), Some(dir))?;
            (new_id, true)
        };
        let t = st.store.read(|c| c.instance(&target).cloned())?;
        let res = (|| {
            std::fs::create_dir_all(t.data_dir.join(".serverhub")).map_err(|e| e.to_string())?;
            st.store.write(|c| {
                c.cloud.insert(group_id.clone(), cfg.clone());
                c.instances
                    .iter_mut()
                    .find(|i| i.id == target)
                    .ok_or("Servidor no encontrado")?
                    .shared = Some(SharedInfo {
                    group_id: group_id.clone(),
                    folder_id: folder_id.clone(),
                    role: SharedRole::Owner,
                    peers: vec![],
                    sync_mode: SyncMode::Cloud,
                    auto_pull: true,
                });
                Ok(())
            })
        })();
        if let Err(e) = res {
            if created {
                let _ = st.store.write(|c| {
                    c.instances.retain(|i| i.id != target);
                    Ok(())
                });
                if let Some(root) = t.data_dir.parent() {
                    let _ = std::fs::remove_dir_all(root);
                }
            }
            return Err(e);
        }
        self.poll_all().await;
        self.write_presence(&target).await;
        Ok(target)
    }

    /// El dueño pasa un grupo de Syncthing a la nube (los archivos locales se conservan).
    pub async fn convert(&self, id: &str, input: &CloudInput) -> Res<()> {
        let st = self.st();
        if st.procs.status(id).is_active() {
            return Err("Detén el servidor antes de cambiar el modo".into());
        }
        let inst = st.store.read(|c| c.instance(id).cloned())?;
        let sh = inst.shared.clone().ok_or("Este servidor no está compartido")?;
        if sh.sync_mode != SyncMode::Syncthing || sh.role != SharedRole::Owner {
            return Err("Solo el dueño de un grupo de Syncthing puede pasarlo a la nube".into());
        }
        self.device_id()?;
        let cfg = self.checked_config(input, &sh.group_id).await?;
        // Primero se quita de Syncthing (si no, los borrados posteriores podrían propagarse).
        st.sync.remove_folder_everywhere(&sh.folder_id).await?;
        st.store.write(|c| {
            c.cloud.insert(sh.group_id.clone(), cfg.clone());
            let i = c.instances.iter_mut().find(|i| i.id == id).ok_or("Servidor no encontrado")?;
            if let Some(s) = i.shared.as_mut() {
                s.sync_mode = SyncMode::Cloud;
                s.peers.clear();
            }
            Ok(())
        })?;
        st.sync.after_instance_removed().await;
        self.poll_all().await;
        Ok(())
    }

    /// Cambia las credenciales de un grupo ya configurado (la misma cuenta y bucket).
    pub async fn save_config(&self, id: &str, input: &CloudInput) -> Res<()> {
        let inst = self.instance(id)?;
        let sh = inst.shared.as_ref().expect("nube");
        let cfg = self.checked_config(input, &sh.group_id).await?;
        let g = sh.group_id.clone();
        self.st().store.write(|c| {
            c.cloud.insert(g, cfg);
            Ok(())
        })?;
        self.poll_all().await;
        Ok(())
    }

    /// Edita la configuración con el mundo de la nube al día: toma el bloqueo, descarga si hace
    /// falta, ejecuta `apply`, sube una versión nueva y suelta el bloqueo.
    pub async fn edit_config(&self, id: &str, apply: impl FnOnce() -> Res<()>) -> Res<()> {
        let gate = Self::gate(&self.inner.ops, id);
        let _g = gate.lock().await;
        let inst = self.instance(id)?;
        if self.st().procs.status(id).is_active() {
            return Err("Detén el servidor primero".into());
        }
        // Ya tenemos el bloqueo (subida pendiente o fallida): se aplica y se reintenta la subida.
        if self.rt(|r| r.sessions.contains_key(id)) {
            apply()?;
            self.finish_hosting(id).await;
            return Ok(());
        }
        let (store, cfg) = self.store_for(&inst)?;
        let dev = self.device_id()?;
        self.set_phase(id, "acquiring", "Reservando el servidor en la nube…");
        match clock::acquire(&*store, &dev, &self.device_name(), Utc::now(), false, cfg.atomic_lock).await {
            Ok(Acquire::Acquired { etag, lock }) => {
                self.rt(|r| r.sessions.insert(id.to_string(), Session { lock, etag, lost: false }));
                self.update(id, None, |s| s.hosting = true);
                self.spawn_heartbeat(id.to_string());
            }
            Ok(Acquire::Held { name, since }) => {
                self.set_phase(id, "idle", "");
                return Err(format!("Lo tiene prendido {name} desde {}", hhmm(since)));
            }
            Ok(Acquire::StaleNeedsConfirm { name, .. }) => {
                self.set_phase(id, "idle", "");
                return Err(format!("{name} dejó el servidor reservado sin apagarlo. Arranca el servidor una vez para tomar su lugar o espera unos minutos."));
            }
            Err(e) => {
                self.set_phase(id, "idle", "");
                return Err(e.to_string());
            }
        }
        if let Err(e) = self.pull_if_needed(&inst, &*store, &cfg).await {
            self.abort_session(id).await;
            self.fail(id, &e, false);
            return Err(e);
        }
        if let Err(e) = apply() {
            self.abort_session(id).await;
            self.set_phase(id, "idle", "");
            return Err(e);
        }
        self.set_phase(id, "pushing", "Analizando el mundo…");
        match self.run_push(&inst, &*store).await {
            Ok(out) => {
                self.release_session(id).await;
                self.set_phase(id, "idle", "");
                self.update(id, None, |s| {
                    s.push_failed = false;
                    s.local_generation = out.generation;
                    s.last_result = Some(if out.unchanged { "Sin cambios que subir".into() } else { format!("Subida la versión {} (ajustes)", out.generation) });
                });
                self.poll_one(&inst).await;
                Ok(())
            }
            Err(e) => {
                let msg = format!("Los cambios se guardaron en este PC, pero no se pudieron subir a la nube: {e}. El servidor sigue reservado a tu nombre; pulsa «Reintentar».");
                self.fail(id, &msg, true);
                Err(msg)
            }
        }
    }

    /// Primera subida del mundo (el dueño, tras compartir o convertir).
    pub async fn upload_world(&self, id: &str) -> Res<()> {
        let gate = Self::gate(&self.inner.ops, id);
        let _g = gate.lock().await;
        let inst = self.instance(id)?;
        if self.st().procs.status(id).is_active() {
            return Err("Detén el servidor primero".into());
        }
        let (store, cfg) = self.store_for(&inst)?;
        if let Some((h, _)) = engine::read_head(&*store).await.map_err(|e| e.to_string())? {
            self.poll_one(&inst).await;
            return Err(format!("La nube ya contiene un mundo (versión {}); no se sobrescribe", h.generation));
        }
        let dev = self.device_id()?;
        self.set_phase(id, "acquiring", "Reservando la nube…");
        let acq = clock::acquire(&*store, &dev, &self.device_name(), Utc::now(), true, cfg.atomic_lock).await.map_err(|e| e.to_string());
        let etag = match acq {
            Ok(Acquire::Acquired { etag, lock }) => {
                self.rt(|r| r.sessions.insert(id.to_string(), Session { lock, etag: etag.clone(), lost: false }));
                self.spawn_heartbeat(id.to_string());
                etag
            }
            Ok(Acquire::Held { name, .. }) => {
                self.set_phase(id, "idle", "");
                return Err(format!("Lo tiene prendido {name}"));
            }
            Ok(Acquire::StaleNeedsConfirm { .. }) => unreachable!("allow_stale"),
            Err(e) => {
                self.set_phase(id, "idle", "");
                return Err(e);
            }
        };
        let _ = etag;
        self.set_phase(id, "pushing", "Analizando el mundo…");
        let r = self.run_push(&inst, &*store).await;
        self.release_session(id).await;
        match r {
            Ok(_) => {
                self.set_phase(id, "idle", "");
                self.poll_one(&inst).await;
                Ok(())
            }
            Err(e) => {
                self.fail(id, &e.to_string(), false);
                Err(e.to_string())
            }
        }
    }

    pub async fn list_versions(&self, id: &str) -> Res<Vec<VersionInfo>> {
        let inst = self.instance(id)?;
        let (store, _) = self.store_for(&inst)?;
        let head = engine::read_head(&*store).await.map_err(|e| e.to_string())?.map(|h| h.0.generation);
        Ok(engine::list_generations(&*store)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|(generation, created_at)| VersionInfo { generation, created_at, is_current: Some(generation) == head })
            .collect())
    }

    /// Restaurar una versión anterior: toma el bloqueo, la descarga y la publica como versión nueva.
    pub async fn restore(&self, id: &str, generation: u64) -> Res<()> {
        let gate = Self::gate(&self.inner.ops, id);
        let _g = gate.lock().await;
        let inst = self.instance(id)?;
        if self.st().procs.status(id).is_active() || self.rt(|r| r.sessions.contains_key(id)) {
            return Err("Detén el servidor y espera a que termine la subida antes de restaurar".into());
        }
        let (store, cfg) = self.store_for(&inst)?;
        let dev = self.device_id()?;
        self.set_phase(id, "acquiring", "Reservando la nube…");
        match clock::acquire(&*store, &dev, &self.device_name(), Utc::now(), false, cfg.atomic_lock).await.map_err(|e| e.to_string()) {
            Ok(Acquire::Acquired { etag, lock }) => {
                self.rt(|r| r.sessions.insert(id.to_string(), Session { lock, etag, lost: false }));
                self.spawn_heartbeat(id.to_string());
            }
            Ok(Acquire::Held { name, since }) => {
                self.set_phase(id, "idle", "");
                return Err(format!("Lo tiene prendido {name} desde {}", hhmm(since)));
            }
            Ok(Acquire::StaleNeedsConfirm { name, .. }) => {
                self.set_phase(id, "idle", "");
                return Err(format!("{name} dejó el servidor reservado sin apagarlo. Arranca el servidor una vez para tomar su lugar o espera unos minutos."));
            }
            Err(e) => {
                self.set_phase(id, "idle", "");
                return Err(e);
            }
        }
        self.set_phase(id, "pulling", "Descargando la versión…");
        let (me, idc) = (self.clone(), id.to_string());
        let prog = move |p: Progress| {
            let mode = if p.phase == "upload" { "pushing" } else { "pulling" };
            me.on_progress(&idc, mode, p)
        };
        let name = self.device_name();
        let ctx = Ctx {
            store: &*store,
            dir: &inst.data_dir,
            server: &inst.server_name,
            host_name: &name,
            progress: &prog,
            gc_grace: CDuration::minutes(60),
            keep: engine::KEEP_SNAPSHOTS,
        };
        let r = engine::restore(&ctx, generation).await;
        self.release_session(id).await;
        match r {
            Ok(_) => {
                self.set_phase(id, "idle", "");
                self.poll_one(&inst).await;
                Ok(())
            }
            Err(e) => {
                self.fail(id, &e.to_string(), false);
                Err(e.to_string())
            }
        }
    }

    // ---------- miembros y presencia ----------

    fn kick_presence(&self, id: &str) {
        let me = self.clone();
        let id = id.to_string();
        tauri::async_runtime::spawn(async move { me.write_presence(&id).await });
    }

    fn my_member_file(&self, inst: &ServerInstance, joined_at: DateTime<Utc>) -> Res<MemberFile> {
        let owner = inst.shared.as_ref().map(|s| s.role == SharedRole::Owner).unwrap_or(false);
        Ok(MemberFile {
            device_id: self.device_id()?,
            name: self.device_name(),
            role: if owner { "owner" } else { "member" }.into(),
            joined_at,
            last_seen: Utc::now(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            os: std::env::consts::OS.into(),
            local_generation: engine::read_state(&inst.data_dir).synced_generation,
            hosting: self.rt(|r| r.sessions.contains_key(&inst.id)),
        })
    }

    /// Escribe nuestro `members/<id>.json`. Sin errores hacia fuera: es solo informativo.
    pub async fn write_presence(&self, id: &str) {
        let Ok(inst) = self.instance(id) else { return };
        if self.rt(|r| r.status.get(id).map(|s| s.removed).unwrap_or(false)) {
            return;
        }
        let Ok((store, _)) = self.store_for(&inst) else { return };
        let Ok(dev) = self.device_id() else { return };
        let joined = match self.rt(|r| r.joined.get(id).copied()) {
            Some(j) => j,
            None => {
                let j = presence::read_own(&*store, &dev).await.map(|m| m.joined_at).unwrap_or_else(Utc::now);
                self.rt(|r| r.joined.insert(id.to_string(), j));
                j
            }
        };
        let Ok(m) = self.my_member_file(&inst, joined) else { return };
        let sig = (m.name.clone(), m.local_generation, m.hosting);
        let skip = self.rt(|r| r.pres_last.get(id).map(|(t, s)| *s == sig && t.elapsed() < Duration::from_secs(10)).unwrap_or(false));
        if skip {
            return;
        }
        if presence::write_member(&*store, &m).await.is_ok() {
            self.rt(|r| r.pres_last.insert(id.to_string(), (Instant::now(), sig)));
        }
    }

    /// Vuelve a leer la lista de miembros (limitado: la interfaz pide cada 60 s; de fondo cada ~3 min).
    pub async fn refresh_members(&self, id: &str, from_ui: bool) {
        let min = if from_ui { MEMBERS_REFRESH_UI } else { MEMBERS_REFRESH_BG };
        let recent = self.rt(|r| r.members_at.get(id).map(|t| t.elapsed() < min).unwrap_or(false));
        if recent {
            return;
        }
        let Ok(inst) = self.instance(id) else { return };
        let Ok((store, _)) = self.store_for(&inst) else { return };
        let Ok(dev) = self.device_id() else { return };
        self.rt(|r| r.members_at.insert(id.to_string(), Instant::now()));
        let mut cache = self.rt(|r| r.member_cache.remove(id)).unwrap_or_default();
        let listing = presence::list_members(&*store, &mut cache).await;
        self.rt(|r| r.member_cache.insert(id.to_string(), cache));
        let Ok(listing) = listing else { return };
        let now = Utc::now();
        let removed = listing.removed.contains(&dev);
        let mut files = listing.members;
        // Yo siempre aparezco con datos al instante, aunque mi fichero aún no se haya escrito.
        if !removed {
            let joined = self.rt(|r| r.joined.get(id).copied()).unwrap_or(now);
            if let Ok(mine) = self.my_member_file(&inst, joined) {
                match files.iter_mut().find(|m| m.device_id == dev) {
                    Some(m) => {
                        m.last_seen = now;
                        m.local_generation = mine.local_generation;
                        m.hosting = mine.hosting;
                        m.name = mine.name;
                    }
                    None => files.push(mine),
                }
            }
        } else {
            files.retain(|m| m.device_id != dev);
        }
        let (holder, head_gen) = self.rt(|r| {
            let s = r.status.get(id);
            let holder = s.and_then(|s| s.host.as_ref()).filter(|h| !h.stale).map(|h| h.device_id.clone());
            (holder, s.and_then(|s| s.remote.as_ref()).map(|x| x.generation))
        });
        let mut views: Vec<MemberView> = files.iter().map(|m| presence::view(m, &dev, now, holder.as_deref(), head_gen)).collect();
        presence::sort_views(&mut views);
        self.update(id, None, |s| {
            s.members = views;
            s.removed = removed;
        });
    }

    pub async fn refresh_members_ui(&self, id: &str) -> Res<()> {
        self.instance(id)?;
        self.refresh_members(id, true).await;
        Ok(())
    }

    /// El dueño quita a alguien de la lista (no revoca su acceso al bucket).
    pub async fn remove_member(&self, id: &str, device_id: &str) -> Res<()> {
        let inst = self.instance(id)?;
        if inst.shared.as_ref().map(|s| s.role != SharedRole::Owner).unwrap_or(true) {
            return Err("Solo quien creó el grupo puede quitar miembros".into());
        }
        if device_id == self.device_id()? {
            return Err("No puedes quitarte a ti mismo; usa «Dejar de compartir»".into());
        }
        let (store, _) = self.store_for(&inst)?;
        presence::remove_member(&*store, device_id).await.map_err(|e| e.to_string())?;
        self.refresh_members(id, true).await;
        Ok(())
    }

    /// Publica en `lock.json` cómo unirse, cuando el servidor ya está listo.
    pub async fn publish_host_info(&self, id: &str) -> Res<()> {
        let inst = self.instance(id)?;
        let (store, cfg) = self.store_for(&inst)?;
        let st = self.st();
        let p = st.registry.get(&inst.provider)?;
        let Some(info) = hostinfo::collect(p, &inst, &self.device_name(), true, st.procs.status(id) == crate::process::ServerStatus::Running).await else { return Ok(()) };
        let gate = Self::gate(&self.inner.locks, id);
        let _g = gate.lock().await;
        let Some(sess) = self.rt(|r| r.sessions.get(id).cloned()) else { return Ok(()) };
        if sess.lost {
            return Ok(());
        }
        let mut lock = sess.lock.clone();
        lock.host_info = Some(info);
        match clock::heartbeat(&*store, &mut lock, &sess.etag, Utc::now(), cfg.atomic_lock).await {
            Ok(Beat::Ok(etag)) => {
                self.rt(|r| {
                    if let Some(s) = r.sessions.get_mut(id) {
                        s.etag = etag;
                        s.lock = lock;
                    }
                });
                self.kick_presence(id);
                Ok(())
            }
            Ok(Beat::Lost) => Ok(()), // el siguiente latido lo detecta y avisa
            Err(e) => Err(e.to_string()),
        }
    }

    // ---------- túnel del grupo (tunnel.json) ----------

    /// Los miembros copian el túnel que publicó el dueño; el dueño lo vuelve a publicar si falta.
    async fn sync_tunnel(&self, inst: &ServerInstance, store: &dyn CloudStore) {
        let Some(sh) = inst.shared.as_ref() else { return };
        let owner = sh.role == SharedRole::Owner;
        match store.get(crate::tunnel::TUNNEL_FILE, None).await {
            Ok(o) if !owner => {
                let Ok(info) = serde_json::from_slice::<crate::tunnel::TunnelInfo>(&o.bytes) else { return };
                if !info.configured() {
                    return;
                }
                let g = sh.group_id.clone();
                let _ = self.st().store.write(|c| {
                    let conf = c.tunnels.entry(g).or_default();
                    if conf.info != info {
                        conf.info = info;
                        Ok(())
                    } else {
                        Err(String::new())
                    }
                });
            }
            Err(super::s3::CloudError::NotFound) if owner => {
                let info = self.st().store.read(|c| c.tunnels.get(&sh.group_id).map(|t| t.info.clone()));
                if let Some(info) = info.filter(|i| i.configured()) {
                    let _ = self.put_tunnel_file(&inst.id, &info).await;
                }
            }
            Err(super::s3::CloudError::NotFound) => {
                let g = sh.group_id.clone();
                let _ = self.st().store.write(|c| if c.tunnels.remove(&g).is_some() { Ok(()) } else { Err(String::new()) });
            }
            _ => {}
        }
    }

    pub async fn put_tunnel_file(&self, id: &str, info: &crate::tunnel::TunnelInfo) -> Res<()> {
        let inst = self.instance(id)?;
        let (store, _) = self.store_for(&inst)?;
        let bytes = serde_json::to_vec_pretty(info).map_err(|e| e.to_string())?;
        store.put(crate::tunnel::TUNNEL_FILE, bytes).await.map(|_| ()).map_err(|e| e.to_string())
    }

    pub async fn delete_tunnel_file(&self, id: &str) -> Res<()> {
        let inst = self.instance(id)?;
        let (store, _) = self.store_for(&inst)?;
        store.delete(crate::tunnel::TUNNEL_FILE).await.map_err(|e| e.to_string())
    }

    // ---------- invitaciones ----------

    pub fn create_invite(&self, id: &str) -> Res<String> {
        let inst = self.instance(id)?;
        let sh = inst.shared.as_ref().expect("nube");
        if sh.role != SharedRole::Owner {
            return Err("Solo quien creó el grupo puede generar invitaciones".into());
        }
        let cfg = self.config_of(&inst)?;
        let branch = self.st().store.read(|c| c.installation(&inst.installation_id).map(|i| i.branch.clone()))?;
        Ok(InviteV2 {
            v: 2,
            group_id: sh.group_id.clone(),
            folder_id: sh.folder_id.clone(),
            owner_name: self.device_name(),
            provider: inst.provider.clone(),
            branch,
            server_name: inst.server_name.clone(),
            display_name: inst.name.clone(),
            admin_password: inst.admin_password.clone(),
            cloud: CloudInvite::from(&cfg),
            tunnel: self.st().store.read(|c| c.tunnels.get(&sh.group_id).map(|t| t.info.clone())).filter(|t| t.configured()),
        }
        .encode())
    }

    /// Un amigo pega un código `SH2-`: se crea el servidor compartido local (sin Syncthing).
    pub async fn join(&self, inv: &InviteV2) -> Res<String> {
        let st = self.st();
        let p = st.registry.get(&inv.provider)?;
        if st.store.read(|c| c.instances.iter().any(|i| i.shared.as_ref().map(|s| s.folder_id == inv.folder_id).unwrap_or(false))) {
            return Err("Ya perteneces a este grupo".into());
        }
        self.device_id()?;
        let cfg: CloudConfig = (&inv.cloud).into();
        let dir = serverhub_root().join("shared").join(&inv.folder_id).join(p.data_dir_name());
        std::fs::create_dir_all(dir.join(".serverhub")).map_err(|e| e.to_string())?;
        let id = uuid::Uuid::new_v4().to_string();
        let res = st.store.write(|c| {
            let ins_id = commands::ensure_installation(c, p, &inv.branch)?;
            c.cloud.insert(inv.group_id.clone(), cfg.clone());
            if let Some(t) = inv.tunnel.clone().filter(|t| t.configured()) {
                c.tunnels.entry(inv.group_id.clone()).or_default().info = t;
            }
            c.instances.push(ServerInstance {
                id: id.clone(),
                name: inv.display_name.trim().to_string(),
                provider: inv.provider.clone(),
                installation_id: ins_id,
                server_name: inv.server_name.clone(),
                data_dir: dir.clone(),
                admin_password: inv.admin_password.clone(),
                auto_update_on_start: true,
                extra_args: vec![],
                memory_gb: None,
                upnp_off: false,
                created_at: Utc::now(),
                shared: Some(SharedInfo {
                    group_id: inv.group_id.clone(),
                    folder_id: inv.folder_id.clone(),
                    role: SharedRole::Member,
                    peers: vec![Peer { device_id: String::new(), name: inv.owner_name.clone() }],
                    sync_mode: SyncMode::Cloud,
                    auto_pull: true,
                }),
            });
            Ok(())
        });
        if let Err(e) = res {
            let _ = std::fs::remove_dir_all(dir.parent().unwrap_or(&dir));
            return Err(e);
        }
        // Si el dueño nos había quitado antes, volver a entrar con un código lo anula.
        if let Ok(inst) = self.instance(&id) {
            if let Ok((store, _)) = self.store_for(&inst) {
                if let Ok(dev) = self.device_id() {
                    let _ = store.delete(&presence::removed_key(&dev)).await;
                }
            }
        }
        self.poll_all().await;
        self.write_presence(&id).await;
        Ok(id)
    }

    /// Sale del grupo: se conservan los archivos locales.
    pub async fn leave(&self, id: &str) -> Res<()> {
        let inst = self.instance(id)?;
        if self.st().procs.status(id).is_active() || self.rt(|r| r.sessions.contains_key(id)) {
            return Err("Detén el servidor y espera a que termine la subida antes".into());
        }
        let g = inst.shared.as_ref().map(|s| s.group_id.clone()).unwrap_or_default();
        // Se borra nuestro fichero de miembro (si no hay red, se queda hasta que alguien lo limpie).
        if let (Ok((store, _)), Ok(dev)) = (self.store_for(&inst), self.device_id()) {
            let _ = tokio::time::timeout(Duration::from_secs(6), presence::delete_member(&*store, &dev)).await;
        }
        self.st().store.write(|c| {
            if let Some(i) = c.instances.iter_mut().find(|i| i.id == id) {
                i.shared = None;
            }
            if !c.instances.iter().any(|i| i.shared.as_ref().map(|s| s.group_id == g).unwrap_or(false)) {
                c.cloud.remove(&g);
            }
            Ok(())
        })?;
        self.rt(|r| {
            r.status.remove(id);
            r.stores.remove(&g);
            r.member_cache.remove(id);
            r.members_at.remove(id);
            r.joined.remove(id);
            r.pres_last.remove(id);
        });
        self.emit(false);
        Ok(())
    }
}

#[cfg(test)]
mod pull_tests {
    use super::*;
    use crate::process::ServerStatus as S;

    fn base() -> PullCtx {
        PullCtx { status: S::Stopped, holds_lock: false, busy: false, head_gen: Some(5), local_gen: 3, have_data: true, manual: false, toggle: true }
    }

    #[test]
    fn pulls_when_stopped_and_behind() {
        assert!(should_auto_pull(&base()));
        for st in [S::Stopped, S::Crashed, S::UpdateFailed] {
            assert!(should_auto_pull(&PullCtx { status: st, ..base() }));
        }
    }

    #[test]
    fn never_while_active() {
        for st in [S::Starting, S::Running, S::Stopping, S::Updating] {
            assert!(!should_auto_pull(&PullCtx { status: st, manual: true, ..base() }));
        }
    }

    #[test]
    fn never_while_locked_or_busy() {
        assert!(!should_auto_pull(&PullCtx { holds_lock: true, manual: true, ..base() }));
        assert!(!should_auto_pull(&PullCtx { busy: true, manual: true, ..base() }));
    }

    #[test]
    fn generations() {
        assert!(!should_auto_pull(&PullCtx { local_gen: 5, ..base() }));
        assert!(!should_auto_pull(&PullCtx { local_gen: 9, ..base() }));
        assert!(!should_auto_pull(&PullCtx { head_gen: None, ..base() }));
        assert!(should_auto_pull(&PullCtx { local_gen: 5, have_data: false, ..base() }));
    }

    #[test]
    fn toggle_only_gates_background() {
        assert!(!should_auto_pull(&PullCtx { toggle: false, ..base() }));
        assert!(should_auto_pull(&PullCtx { toggle: false, manual: true, ..base() }));
    }
}
