//! Orquestación: ciclo de vida de Syncthing, sondeo de estado, bloqueo de anfitrión y traspaso.

use super::api::SyncClient;
use super::eval::{evaluate_start, StartEval, StartInputs};
use super::invite::Invite;
use super::lock::{self, decide_lock, HostLock, LockDecision};
use super::ops;
use super::proc;
use crate::commands::{self, AppState};
use crate::models::{Peer, ServerInstance, SharedInfo, SharedRole, SyncMode};
use crate::util::serverhub_root;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

type Res<T> = Result<T, String>;

// ---------- tipos para la interfaz ----------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerStatus {
    pub device_id: String,
    pub name: String,
    pub connected: bool,
    pub completion: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostView {
    pub device_id: String,
    pub name: String,
    pub started_at: DateTime<Utc>,
    pub heartbeat_at: DateTime<Utc>,
    pub is_me: bool,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffView {
    /// "syncing" | "done" | "nobody"
    pub phase: String,
    pub percent: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedStatus {
    pub instance_id: String,
    pub folder_id: String,
    pub state: String,
    pub sync_percent: f64,
    pub need_items: u64,
    pub peers: Vec<PeerStatus>,
    pub host: Option<HostView>,
    pub conflicts: Vec<String>,
    pub handoff: Option<HandoffView>,
    pub start: StartEval,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingDevice {
    pub device_id: String,
    pub name: String,
    pub address: String,
    pub time: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub device_name: String,
    pub my_device_id: Option<String>,
    pub running: bool,
    pub error: Option<String>,
    pub pending: Vec<PendingDevice>,
    pub statuses: Vec<SharedStatus>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct HandoffDone<'a> {
    id: &'a str,
    name: &'a str,
}

struct Handoff {
    stopped_at: Instant,
    done_at: Option<Instant>,
    notified: bool,
}

#[derive(Default)]
struct Rt {
    client: Option<Arc<SyncClient>>,
    pid: Option<u32>,
    my_id: Option<String>,
    snapshot: Snapshot,
    last_emit: Option<String>,
    handoffs: HashMap<String, Handoff>,
    error: Option<String>,
    conflicts: HashMap<String, (Instant, Vec<String>)>,
}

struct Inner {
    gate: tokio::sync::Mutex<()>,
    rt: Mutex<Rt>,
    sessions: Mutex<HashSet<String>>,
}

#[derive(Clone)]
pub struct SyncManager {
    app: AppHandle,
    inner: Arc<Inner>,
}

const CONFLICT_REFRESH: Duration = Duration::from_secs(30);
/// Margen tras parar para que Syncthing detecte nuestros cambios antes de dar por bueno el 100 %.
const HANDOFF_SETTLE: Duration = Duration::from_secs(6);

/// Instancia compartida por Syncthing (las de nube no usan este gestor).
pub fn is_syncthing(i: &ServerInstance) -> bool {
    i.shared.as_ref().map(|s| s.sync_mode == SyncMode::Syncthing).unwrap_or(false)
}

pub fn default_device_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Amigo".to_string())
}

impl SyncManager {
    pub fn new(app: AppHandle) -> Self {
        SyncManager {
            app,
            inner: Arc::new(Inner {
                gate: tokio::sync::Mutex::new(()),
                rt: Mutex::new(Rt::default()),
                sessions: Mutex::new(HashSet::new()),
            }),
        }
    }

    fn st(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }

    fn rt<R>(&self, f: impl FnOnce(&mut Rt) -> R) -> R {
        f(&mut self.inner.rt.lock().unwrap())
    }

    pub fn client(&self) -> Option<Arc<SyncClient>> {
        self.rt(|r| r.client.clone())
    }

    pub fn device_name(&self) -> String {
        self.st()
            .store
            .read(|c| c.device_name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(default_device_name)
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut s = self.rt(|r| r.snapshot.clone());
        s.device_name = self.device_name();
        s
    }

    fn sync_home() -> std::path::PathBuf {
        serverhub_root().join("syncthing")
    }

    // ---------- ciclo de vida de Syncthing ----------

    /// Garantiza que Syncthing está en marcha (lo arranca o reengancha uno huérfano).
    pub async fn ensure_running(&self) -> Res<Arc<SyncClient>> {
        if let Some(c) = self.client() {
            return Ok(c);
        }
        let _g = self.inner.gate.lock().await;
        if let Some(c) = self.client() {
            return Ok(c);
        }
        let (key, saved_port) = self.st().store.write(|cfg| {
            if cfg.sync.api_key.is_empty() {
                cfg.sync.api_key = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
            }
            Ok((cfg.sync.api_key.clone(), cfg.sync.gui_port))
        })?;
        // ¿Quedó uno vivo de una sesión anterior?
        if let Some(p) = saved_port {
            let c = Arc::new(SyncClient::new(p, &key));
            if c.ping().await {
                return self.adopt(c, None).await;
            }
        }
        let bin = proc::syncthing_binary()?;
        let port = proc::free_port()?;
        self.st().store.write(|cfg| {
            cfg.sync.gui_port = Some(port);
            Ok(())
        })?;
        let mut child = proc::spawn(&bin, &Self::sync_home(), port, &key)?;
        let pid = child.id();
        let client = Arc::new(SyncClient::new(port, &key));
        if let Err(e) = proc::wait_ready(&client, &mut child, Duration::from_secs(45)).await {
            if let Some(p) = pid {
                crate::process::kill_tree(p as i32);
            }
            return Err(e);
        }
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let _ = child.wait().await;
            me.rt(|r| {
                if r.pid == pid {
                    r.client = None;
                    r.pid = None;
                }
            });
        });
        self.adopt(client, pid).await
    }

    async fn adopt(&self, client: Arc<SyncClient>, pid: Option<u32>) -> Res<Arc<SyncClient>> {
        client.apply_options().await?;
        let my_id = client.my_id().await?;
        client.set_device_name(&my_id, &self.device_name()).await?;
        self.rt(|r| {
            r.client = Some(client.clone());
            r.pid = pid;
            r.my_id = Some(my_id);
            r.error = None;
        });
        Ok(client)
    }

    async fn my_id(&self) -> Res<String> {
        self.ensure_running().await?;
        self.rt(|r| r.my_id.clone()).ok_or_else(|| "Syncthing no está listo".into())
    }

    /// Detiene Syncthing (cierre limpio por API y, si no basta, a la fuerza).
    pub async fn shutdown(&self) {
        let (client, pid) = self.rt(|r| (r.client.take(), r.pid.take()));
        let Some(c) = client else { return };
        let _ = c.shutdown().await;
        for _ in 0..20 {
            if !c.ping().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        if let Some(p) = pid {
            crate::process::kill_tree(p as i32);
        }
    }

    async fn stop_if_unused(&self) {
        let any = self.st().store.read(|c| c.instances.iter().any(is_syncthing));
        if !any {
            self.shutdown().await;
            self.rt(|r| {
                r.snapshot = Snapshot::default();
                r.last_emit = None;
            });
            self.emit_snapshot();
        }
    }

    // ---------- sondeo ----------

    pub fn spawn_loop(&self) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                me.tick().await;
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        });
    }

    fn emit_snapshot(&self) {
        let snap = self.snapshot();
        let json = serde_json::to_string(&snap).unwrap_or_default();
        let changed = self.rt(|r| {
            let c = r.last_emit.as_deref() != Some(json.as_str());
            r.last_emit = Some(json);
            c
        });
        if changed {
            let _ = self.app.emit("sharing-update", snap);
        }
    }

    pub async fn tick(&self) {
        let shared: Vec<ServerInstance> = self
            .st()
            .store
            .read(|c| c.instances.iter().filter(|i| is_syncthing(i)).cloned().collect());
        if shared.is_empty() {
            return;
        }
        let client = match self.ensure_running().await {
            Ok(c) => c,
            Err(e) => {
                self.rt(|r| {
                    r.error = Some(e.clone());
                    r.snapshot.running = false;
                    r.snapshot.error = Some(e);
                });
                self.emit_snapshot();
                return;
            }
        };
        if !client.ping().await {
            self.rt(|r| r.client = None);
            return;
        }
        match self.build_snapshot(&client, &shared).await {
            Ok(snap) => {
                self.rt(|r| r.snapshot = snap);
                self.emit_snapshot();
            }
            Err(e) => {
                self.rt(|r| r.snapshot.error = Some(e));
                self.emit_snapshot();
            }
        }
    }

    async fn build_snapshot(&self, c: &SyncClient, shared: &[ServerInstance]) -> Res<Snapshot> {
        let my_id = self.rt(|r| r.my_id.clone()).ok_or("sin ID")?;
        let folders = c.folders().await?;
        let devs = c.devices().await?;
        let conns = c.connections().await.unwrap_or_default();
        let known: HashSet<String> = devs.iter().filter_map(|d| d["deviceID"].as_str().map(str::to_string)).collect();
        let pending: Vec<PendingDevice> = c
            .pending_devices()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|(id, _)| !known.contains(id))
            .map(|(id, p)| PendingDevice {
                name: if p.name.trim().is_empty() { id.chars().take(7).collect() } else { p.name },
                device_id: id,
                address: p.address,
                time: p.time,
            })
            .collect();
        let mut statuses = Vec::new();
        for inst in shared {
            let mut s = self.collect(c, &my_id, inst, &folders, &devs, &conns).await;
            self.apply_handoff(inst, &mut s);
            statuses.push(s);
        }
        Ok(Snapshot {
            device_name: self.device_name(),
            my_device_id: Some(my_id),
            running: true,
            error: None,
            pending,
            statuses,
        })
    }

    async fn collect(
        &self,
        c: &SyncClient,
        my_id: &str,
        inst: &ServerInstance,
        folders: &[Value],
        devs: &[Value],
        conns: &HashMap<String, bool>,
    ) -> SharedStatus {
        let sh = inst.shared.as_ref().expect("compartido");
        let fid = sh.folder_id.clone();
        let in_syncthing = folders.iter().any(|f| f["id"] == fid.as_str());
        let raw_peers = ops::peers_from(folders, devs, &fid, my_id);
        let mut error = None;
        let (fs, local) = if in_syncthing {
            let fs = c.folder_status(&fid).await.map_err(|e| error = Some(e)).ok();
            if let Some(f) = fs.as_ref().filter(|f| !f.error.is_empty()) {
                error = Some(f.error.clone());
            }
            let local = c.completion(&fid, None).await.ok();
            (fs, local)
        } else {
            error = Some("La carpeta no está en Syncthing".to_string());
            (None, None)
        };
        let mut peers = Vec::new();
        for (id, name) in &raw_peers {
            let connected = conns.get(id).copied().unwrap_or(false);
            let completion = if in_syncthing {
                c.completion(&fid, Some(id)).await.map(|x| x.completion).unwrap_or(0.0)
            } else {
                0.0
            };
            peers.push(PeerStatus { device_id: id.clone(), name: name.clone(), connected, completion });
        }
        self.persist_peers(inst, &raw_peers, in_syncthing);
        let now = Utc::now();
        let host_lock = lock::read_lock(&inst.data_dir);
        let host_connected = host_lock
            .as_ref()
            .map(|l| conns.get(&l.host_device_id).copied().unwrap_or(false))
            .unwrap_or(false);
        let decision = decide_lock(host_lock.as_ref(), my_id, now, host_connected);
        let host = host_lock.map(|l| HostView {
            is_me: l.host_device_id == my_id,
            stale: matches!(decision, LockDecision::Stale { .. }),
            device_id: l.host_device_id,
            name: l.host_name,
            started_at: l.started_at,
            heartbeat_at: l.heartbeat_at,
        });
        let have_data = self
            .st()
            .registry
            .get(&inst.provider)
            .ok()
            .and_then(|p| p.config_files(inst).into_iter().next())
            .map(|f| f.path.is_file())
            .unwrap_or(true);
        let fs = fs.unwrap_or_default();
        let local_percent = local.as_ref().map(|l| l.completion).unwrap_or(0.0);
        let inputs = StartInputs {
            sync_ready: in_syncthing && error.is_none(),
            folder_state: fs.state.clone(),
            need_items: fs.need_items(),
            local_percent,
            peers_total: peers.len(),
            peers_connected: peers.iter().filter(|p| p.connected).count(),
            have_data,
            lock: decision,
        };
        let start = evaluate_start(&inputs);
        let conflicts = self.conflicts_for(&fid, inst);
        SharedStatus {
            instance_id: inst.id.clone(),
            folder_id: fid,
            state: fs.state,
            sync_percent: local_percent,
            need_items: inputs.need_items,
            peers,
            host,
            conflicts,
            handoff: None,
            start,
            error,
        }
    }

    fn conflicts_for(&self, fid: &str, inst: &ServerInstance) -> Vec<String> {
        let cached = self.rt(|r| {
            r.conflicts
                .get(fid)
                .filter(|(t, _)| t.elapsed() < CONFLICT_REFRESH)
                .map(|(_, v)| v.clone())
        });
        if let Some(v) = cached {
            return v;
        }
        let v = lock::find_conflicts(&inst.data_dir);
        self.rt(|r| r.conflicts.insert(fid.to_string(), (Instant::now(), v.clone())));
        v
    }

    fn persist_peers(&self, inst: &ServerInstance, raw: &[(String, String)], in_syncthing: bool) {
        if !in_syncthing {
            return;
        }
        let new: Vec<Peer> = raw.iter().map(|(d, n)| Peer { device_id: d.clone(), name: n.clone() }).collect();
        if inst.shared.as_ref().map(|s| s.peers != new).unwrap_or(false) {
            let id = inst.id.clone();
            let _ = self.st().store.write(|cfg| {
                if let Some(sh) = cfg.instances.iter_mut().find(|i| i.id == id).and_then(|i| i.shared.as_mut()) {
                    sh.peers = new;
                }
                Ok(())
            });
        }
    }

    /// Calcula el estado del traspaso tras parar el servidor (esperar a que los amigos reciban todo).
    fn apply_handoff(&self, inst: &ServerInstance, s: &mut SharedStatus) {
        let st = self.st();
        let active = st.procs.status(&inst.id).is_active();
        let mut notify = false;
        let view = self.rt(|r| {
            if active {
                r.handoffs.remove(&inst.id);
                return None;
            }
            let h = r.handoffs.get_mut(&inst.id)?;
            let connected: Vec<&PeerStatus> = s.peers.iter().filter(|p| p.connected).collect();
            if connected.is_empty() {
                return Some(HandoffView {
                    phase: "nobody".into(),
                    percent: 0.0,
                    message: "Nadie conectado: tus cambios se enviarán cuando tú y un amigo estén en línea a la vez.".into(),
                });
            }
            let pct = connected.iter().map(|p| p.completion).fold(100.0, f64::min);
            let local_idle = s.state == "idle" && s.need_items == 0;
            let settled = h.stopped_at.elapsed() >= HANDOFF_SETTLE;
            if h.done_at.is_some() || (settled && local_idle && pct >= 99.999) {
                h.done_at.get_or_insert_with(Instant::now);
                if !h.notified {
                    h.notified = true;
                    notify = true;
                }
                if h.done_at.map(|t| t.elapsed() > Duration::from_secs(600)).unwrap_or(false) {
                    r.handoffs.remove(&inst.id);
                    return None;
                }
                Some(HandoffView { phase: "done".into(), percent: 100.0, message: "Ya puedes apagar la PC".into() })
            } else {
                Some(HandoffView {
                    phase: "syncing".into(),
                    percent: if settled { pct.min(99.0) } else { 0.0 },
                    message: "Sincronizando con tus amigos…".into(),
                })
            }
        });
        s.handoff = view;
        if notify {
            let _ = self.app.emit("handoff-done", HandoffDone { id: &inst.id, name: &inst.name });
            use tauri_plugin_notification::NotificationExt;
            let _ = self
                .app
                .notification()
                .builder()
                .title("ServerHub")
                .body(format!("Ya puedes apagar la PC: «{}» está sincronizado con tus amigos.", inst.name))
                .show();
        }
    }

    // ---------- arranque / bloqueo de anfitrión ----------

    fn shared_instance(&self, id: &str) -> Res<ServerInstance> {
        let inst = self.st().store.read(|c| c.instance(id).cloned())?;
        if !is_syncthing(&inst) {
            return Err("Este servidor no está compartido por Syncthing".into());
        }
        Ok(inst)
    }

    /// Evalúa si se puede arrancar ahora (consulta Syncthing en directo).
    pub async fn preflight(&self, id: &str) -> Res<StartEval> {
        let inst = self.shared_instance(id)?;
        let c = self.ensure_running().await?;
        let my_id = self.rt(|r| r.my_id.clone()).ok_or("sin ID")?;
        let folders = c.folders().await?;
        let devs = c.devices().await?;
        let conns = c.connections().await.unwrap_or_default();
        let s = self.collect(&c, &my_id, &inst, &folders, &devs, &conns).await;
        Ok(s.start)
    }

    /// Escribe host.json (somos el anfitrión).
    pub fn acquire_lock(&self, id: &str) -> Res<()> {
        let inst = self.shared_instance(id)?;
        let my_id = self.rt(|r| r.my_id.clone()).ok_or("Syncthing no está listo")?;
        let now = Utc::now();
        lock::write_lock(
            &inst.data_dir,
            &HostLock {
                host_device_id: my_id,
                host_name: self.device_name(),
                started_at: now,
                heartbeat_at: now,
                generation: lock::read_state(&inst.data_dir).generation,
            },
        )?;
        self.rt(|r| r.handoffs.remove(id));
        Ok(())
    }

    pub fn release_lock_quiet(&self, id: &str) {
        if let Ok(inst) = self.shared_instance(id) {
            self.remove_own_lock(&inst);
        }
    }

    fn remove_own_lock(&self, inst: &ServerInstance) {
        let my_id = self.rt(|r| r.my_id.clone());
        if let (Some(l), Some(me)) = (lock::read_lock(&inst.data_dir), my_id) {
            if l.host_device_id == me {
                lock::remove_lock(&inst.data_dir);
            }
        }
    }

    /// Lanza la tarea que mantiene el latido y, al parar, libera el bloqueo y arranca el traspaso.
    pub fn begin_hosting(&self, id: String, already_ran: bool) {
        if !self.inner.sessions.lock().unwrap().insert(id.clone()) {
            return;
        }
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut ran = already_ran;
            let mut last_hb = Instant::now();
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let status = me.st().procs.status(&id);
                if status.is_active() {
                    use crate::process::ServerStatus::*;
                    ran |= matches!(status, Starting | Running | Stopping);
                    if last_hb.elapsed() >= Duration::from_secs(lock::HEARTBEAT_EVERY_SECS) {
                        last_hb = Instant::now();
                        me.heartbeat(&id);
                    }
                    continue;
                }
                break;
            }
            me.finish_hosting(&id, ran).await;
        });
    }

    fn heartbeat(&self, id: &str) {
        let Ok(inst) = self.shared_instance(id) else { return };
        let Some(me) = self.rt(|r| r.my_id.clone()) else { return };
        if let Some(mut l) = lock::read_lock(&inst.data_dir) {
            if l.host_device_id == me {
                l.heartbeat_at = Utc::now();
                let _ = lock::write_lock(&inst.data_dir, &l);
            }
        }
    }

    async fn finish_hosting(&self, id: &str, ran: bool) {
        if !self.inner.sessions.lock().unwrap().remove(id) {
            return; // otra tarea ya lo cerró
        }
        let Ok(inst) = self.shared_instance(id) else { return };
        if ran {
            let _ = lock::bump_generation(&inst.data_dir, &self.device_name(), Utc::now());
        }
        self.remove_own_lock(&inst);
        self.rt(|r| {
            r.handoffs.insert(id.to_string(), Handoff { stopped_at: Instant::now(), done_at: None, notified: false });
        });
        if let (Some(c), Some(sh)) = (self.client(), inst.shared.as_ref()) {
            let _ = c.scan(&sh.folder_id).await;
        }
    }

    /// Cierra ya las sesiones de anfitrión cuyo servidor terminó (antes de salir de la app).
    pub async fn finalize_pending(&self) {
        let ids: Vec<String> = self.inner.sessions.lock().unwrap().iter().cloned().collect();
        for id in ids {
            let st = self.st().procs.status(&id);
            if !st.is_active() {
                self.finish_hosting(&id, true).await;
            }
        }
    }

    /// Antes de salir: espera (máx. `max`) a que los amigos conectados reciban los últimos cambios.
    pub async fn wait_handoffs(&self, max: Duration) {
        let end = Instant::now() + max;
        while Instant::now() < end {
            self.tick().await;
            let busy = self.rt(|r| {
                r.snapshot
                    .statuses
                    .iter()
                    .any(|s| s.handoff.as_ref().map(|h| h.phase == "syncing").unwrap_or(false))
            });
            if !busy {
                return;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    /// Reengancha el latido de servidores recuperados tras reiniciar ServerHub.
    pub fn resume_sessions(&self) {
        let ids: Vec<String> = self.st().store.read(|c| {
            c.instances.iter().filter(|i| is_syncthing(i)).map(|i| i.id.clone()).collect()
        });
        for id in ids {
            if self.st().procs.status(&id).is_active() {
                // El id del dispositivo hace falta para el latido: lo traerá el sondeo.
                let me = self.clone();
                tauri::async_runtime::spawn(async move {
                    if me.my_id().await.is_ok() {
                        me.begin_hosting(id, true);
                    }
                });
            }
        }
    }

    // ---------- acciones del usuario ----------

    pub async fn set_device_name(&self, name: &str) -> Res<()> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("Escribe un nombre".into());
        }
        self.st().store.write(|c| {
            c.device_name = Some(name.clone());
            Ok(())
        })?;
        if let (Some(c), Some(id)) = (self.client(), self.rt(|r| r.my_id.clone())) {
            c.set_device_name(&id, &name).await?;
        }
        Ok(())
    }

    /// Convierte un servidor en compartido. Devuelve el id de la instancia compartida.
    pub async fn share_instance(&self, id: &str) -> Res<String> {
        let st = self.st();
        if st.procs.status(id).is_active() {
            return Err("Detén el servidor antes de compartirlo".into());
        }
        let inst = st.store.read(|c| c.instance(id).cloned())?;
        if inst.shared.is_some() {
            return Err("Este servidor ya está compartido".into());
        }
        let c = self.ensure_running().await?;
        let my_id = self.my_id().await?;
        let folder_id = format!("sh-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        let group_id = format!("g-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        let own_dir = inst.data_dir.starts_with(serverhub_root().join("instances"));
        let (target, created) = if own_dir {
            (id.to_string(), false)
        } else {
            let dir = serverhub_root().join("shared").join(&folder_id).join(st.registry.get(&inst.provider)?.data_dir_name());
            let new_id = commands::do_clone_to(&st, id, &format!("{} (compartido)", inst.name), Some(dir))?;
            (new_id, true)
        };
        let t = st.store.read(|c| c.instance(&target).cloned())?;
        let res = async {
            ops::prepare_dir(&t.data_dir, &t.server_name)?;
            ops::add_owner_folder(&c, &folder_id, &t.name, &t.data_dir, &my_id).await?;
            st.store.write(|cfg| {
                cfg.instances
                    .iter_mut()
                    .find(|i| i.id == target)
                    .ok_or("Servidor no encontrado")?
                    .shared = Some(SharedInfo {
                    group_id: group_id.clone(),
                    folder_id: folder_id.clone(),
                    role: SharedRole::Owner,
                    peers: vec![],
                    sync_mode: SyncMode::Syncthing,
                    auto_pull: true,
                });
                Ok(())
            })
        }
        .await;
        if let Err(e) = res {
            if created {
                let _ = st.store.write(|cfg| {
                    cfg.instances.retain(|i| i.id != target);
                    Ok(())
                });
                if let Some(root) = t.data_dir.parent() {
                    let _ = std::fs::remove_dir_all(root);
                }
            }
            return Err(e);
        }
        self.tick().await;
        Ok(target)
    }

    pub async fn create_invite(&self, id: &str) -> Res<String> {
        let inst = self.shared_instance(id)?;
        let sh = inst.shared.as_ref().unwrap();
        if sh.role != SharedRole::Owner {
            return Err("Solo quien creó el grupo puede generar invitaciones".into());
        }
        let my_id = self.my_id().await?;
        let branch = self.st().store.read(|c| c.installation(&inst.installation_id).map(|i| i.branch.clone()))?;
        Ok(Invite {
            v: 1,
            group_id: sh.group_id.clone(),
            folder_id: sh.folder_id.clone(),
            folder_label: inst.name.clone(),
            owner_device_id: my_id,
            owner_name: self.device_name(),
            provider: inst.provider.clone(),
            branch,
            server_name: inst.server_name.clone(),
            display_name: inst.name.clone(),
            admin_password: inst.admin_password.clone(),
        }
        .encode())
    }

    /// Un amigo pega el código: se une al grupo y se crea el servidor compartido local.
    pub async fn join(&self, code: &str) -> Res<String> {
        let inv = Invite::decode(code)?;
        let st = self.st();
        let p = st.registry.get(&inv.provider)?;
        if st
            .store
            .read(|c| c.instances.iter().any(|i| i.shared.as_ref().map(|s| s.folder_id == inv.folder_id).unwrap_or(false)))
        {
            return Err("Ya perteneces a este grupo".into());
        }
        let c = self.ensure_running().await?;
        let my_id = self.my_id().await?;
        let dir = serverhub_root().join("shared").join(&inv.folder_id).join(p.data_dir_name());
        ops::prepare_dir(&dir, &inv.server_name)?;
        if let Err(e) = ops::join_folder(&c, &inv, &dir, &my_id).await {
            let _ = std::fs::remove_dir_all(dir.parent().unwrap_or(&dir));
            return Err(e);
        }
        let id = uuid::Uuid::new_v4().to_string();
        st.store.write(|cfg| {
            let ins_id = commands::ensure_installation(cfg, p, &inv.branch)?;
            cfg.instances.push(ServerInstance {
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
                    peers: vec![Peer { device_id: inv.owner_device_id.clone(), name: inv.owner_name.clone() }],
                    sync_mode: SyncMode::Syncthing,
                    auto_pull: true,
                }),
            });
            Ok(())
        })?;
        self.tick().await;
        Ok(id)
    }

    /// Deja de compartir / sale del grupo: quita la carpeta de Syncthing y conserva los ficheros.
    pub async fn leave(&self, id: &str) -> Res<()> {
        let inst = self.shared_instance(id)?;
        if self.st().procs.status(id).is_active() {
            return Err("Detén el servidor antes".into());
        }
        let fid = inst.shared.as_ref().unwrap().folder_id.clone();
        self.remove_folder_everywhere(&fid).await?;
        self.st().store.write(|cfg| {
            if let Some(i) = cfg.instances.iter_mut().find(|i| i.id == id) {
                i.shared = None;
            }
            Ok(())
        })?;
        self.rt(|r| {
            r.handoffs.remove(id);
        });
        self.stop_if_unused().await;
        Ok(())
    }

    /// Quita la carpeta de Syncthing. Debe ocurrir ANTES de borrar ficheros, o el borrado se propagaría.
    pub async fn remove_folder_everywhere(&self, folder_id: &str) -> Res<()> {
        let c = self.ensure_running().await?;
        let my_id = self.my_id().await?;
        ops::remove_folder(&c, folder_id, &my_id).await
    }

    pub async fn after_instance_removed(&self) {
        self.stop_if_unused().await;
    }

    pub async fn accept_peer(&self, instance_id: &str, device_id: &str) -> Res<()> {
        let inst = self.shared_instance(instance_id)?;
        let sh = inst.shared.as_ref().unwrap();
        if sh.role != SharedRole::Owner {
            return Err("Solo quien creó el grupo puede aceptar amigos".into());
        }
        let c = self.ensure_running().await?;
        let name = c
            .pending_devices()
            .await?
            .get(device_id)
            .map(|p| p.name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| device_id.chars().take(7).collect());
        ops::accept_device(&c, device_id, &name, &sh.folder_id).await?;
        self.tick().await;
        Ok(())
    }

    pub async fn reject_peer(&self, device_id: &str) -> Res<()> {
        let c = self.ensure_running().await?;
        c.dismiss_pending_device(device_id).await?;
        self.tick().await;
        Ok(())
    }

    /// Nos aseguramos de que Syncthing esté listo y devolvemos el estado.
    pub async fn refresh(&self) -> Snapshot {
        self.tick().await;
        self.snapshot()
    }
}
