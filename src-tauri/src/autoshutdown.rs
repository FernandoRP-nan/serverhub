//! Apagado del servidor (y opcionalmente de la PC): por inactividad, manual y pedido por otros miembros.
//!
//! - **Inactividad**: si no hay jugadores durante N minutos, se avisa (60 s para cancelar) y se apaga.
//! - **Manual**: «Apagar ahora» desde la propia app.
//! - **Remoto**: el anfitrión activa un interruptor de consentimiento; los demás miembros del grupo
//!   de la nube pueden pedir el apagado escribiendo un fichero `control/requests/…` en el bucket.

use crate::cloud::s3::CloudStore;
use crate::commands::AppState;
use crate::process::ServerStatus;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

type Res<T> = Result<T, String>;

pub const MIN_IDLE_MINUTES: u32 = 5;
pub const MAX_IDLE_MINUTES: u32 = 720;
const TICK: Duration = Duration::from_secs(30);
const COUNT_EVERY: Duration = Duration::from_secs(60);
/// Un recuento de jugadores más viejo que esto se considera desconocido.
const COUNT_MAX_AGE: Duration = Duration::from_secs(150);
const IDLE_WARNING: Duration = Duration::from_secs(60);
const MANUAL_DELAY: Duration = Duration::from_secs(10);
const REMOTE_DELAY: Duration = Duration::from_secs(30);
const REQUEST_MAX_AGE_SECS: i64 = 600;
const POLICY_KEY: &str = "control/remote-shutdown.json";
const REQUESTS_PREFIX: &str = "control/requests/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShutdownAction {
    /// Solo detener el servidor (guarda y sube el mundo).
    #[default]
    Server,
    /// Detener el servidor, esperar a que el mundo esté a salvo y apagar la PC.
    Pc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShutdownPolicy {
    pub idle_enabled: bool,
    pub idle_minutes: u32,
    pub idle_action: ShutdownAction,
    /// Interruptor de consentimiento: otros miembros pueden apagar el servidor y la PC.
    pub remote_allowed: bool,
}

impl Default for ShutdownPolicy {
    fn default() -> Self {
        ShutdownPolicy { idle_enabled: false, idle_minutes: 30, idle_action: ShutdownAction::Server, remote_allowed: false }
    }
}

impl ShutdownPolicy {
    pub fn sanitized(mut self) -> Self {
        self.idle_minutes = self.idle_minutes.clamp(MIN_IDLE_MINUTES, MAX_IDLE_MINUTES);
        self
    }
}

// ---------- lógica pura ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idle {
    /// Hay jugadores (o no se sabe): no se cuenta.
    Busy,
    /// Vacío desde hace un rato; faltan `left` para apagar.
    Waiting { left: Duration },
    Expired,
}

/// Cuenta cuánto lleva vacío el servidor. El tiempo lo inyecta quien llama (reloj monótono).
#[derive(Debug, Default)]
pub struct IdleTracker {
    empty_since: Option<Duration>,
}

impl IdleTracker {
    pub fn observe(&mut self, now: Duration, players: Option<u32>, limit: Duration) -> Idle {
        match players {
            Some(0) => {
                let since = *self.empty_since.get_or_insert(now);
                let idle = now.saturating_sub(since);
                if idle >= limit {
                    Idle::Expired
                } else {
                    Idle::Waiting { left: limit - idle }
                }
            }
            _ => {
                self.empty_since = None;
                Idle::Busy
            }
        }
    }
    pub fn reset(&mut self) {
        self.empty_since = None;
    }
}

/// ¿Se acepta una petición remota?
pub fn accept_request(allowed: bool, running: bool, requested_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    allowed && running && (now - requested_at).num_seconds() <= REQUEST_MAX_AGE_SECS && requested_at <= now + chrono::Duration::seconds(60)
}

// ---------- ficheros de control en la nube ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePolicyFile {
    pub allowed: bool,
    pub host_device_id: String,
    pub host_name: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteRequestFile {
    pub from_device_id: String,
    pub from_name: String,
    pub action: ShutdownAction,
    pub requested_at: DateTime<Utc>,
}

// ---------- vistas para la interfaz ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingShutdown {
    pub id: String,
    pub action: ShutdownAction,
    pub reason: String,
    /// Instante (ms desde 1970) en que se ejecuta.
    pub at_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShutdownView {
    pub policy: ShutdownPolicy,
    /// El juego permite contar jugadores (sin eso el apagado por inactividad no puede funcionar).
    pub can_count_players: bool,
    pub players: Option<u32>,
    /// Segundos que faltan para el apagado por inactividad (si está contando).
    pub idle_left_secs: Option<u64>,
    /// El servidor está compartido en la nube (se puede pedir/permitir apagado remoto).
    pub cloud: bool,
    pub pending: Option<PendingShutdown>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteView {
    /// El anfitrión permite que otros lo apaguen.
    pub allowed: bool,
    pub host_name: String,
}

#[derive(Default)]
struct Live {
    tracker: IdleTracker,
    last_count_cmd: Option<std::time::Instant>,
    left: Option<Duration>,
}

struct Inner {
    live: Mutex<HashMap<String, Live>>,
    pending: Mutex<Option<(PendingShutdown, u64)>>,
    seq: Mutex<u64>,
}

#[derive(Clone)]
pub struct AutoShutdown {
    app: AppHandle,
    inner: Arc<Inner>,
}

impl AutoShutdown {
    pub fn new(app: AppHandle) -> Self {
        AutoShutdown { app, inner: Arc::new(Inner { live: Mutex::new(HashMap::new()), pending: Mutex::new(None), seq: Mutex::new(0) }) }
    }

    fn st(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }

    fn policy(&self, id: &str) -> ShutdownPolicy {
        self.st().store.read(|c| c.shutdown.get(id).cloned().unwrap_or_default())
    }

    pub fn set_policy(&self, id: &str, policy: ShutdownPolicy) -> Res<()> {
        let policy = policy.sanitized();
        self.st().store.write(|c| {
            c.instance(id)?;
            c.shutdown.insert(id.to_string(), policy);
            Ok(())
        })?;
        self.inner.live.lock().unwrap().remove(id);
        Ok(())
    }

    pub fn view(&self, id: &str) -> Res<ShutdownView> {
        let s = self.st();
        let (inst, can) = s.store.read(|c| {
            let i = c.instance(id)?.clone();
            let can = s.registry.get(&i.provider).map(|p| p.player_count_parser().is_some()).unwrap_or(false);
            Ok::<_, String>((i, can))
        })?;
        let left = self.inner.live.lock().unwrap().get(id).and_then(|l| l.left);
        Ok(ShutdownView {
            policy: self.policy(id),
            can_count_players: can,
            players: s.procs.players(id, COUNT_MAX_AGE),
            idle_left_secs: left.map(|d| d.as_secs()),
            cloud: crate::cloud::manager::is_cloud(&inst),
            pending: self.inner.pending.lock().unwrap().as_ref().map(|(p, _)| p.clone()),
        })
    }

    // ---------- cuenta atrás ----------

    /// Anuncia un apagado y lo ejecuta cuando acabe la cuenta atrás, salvo que se cancele.
    pub fn schedule(&self, id: &str, action: ShutdownAction, reason: String, delay: Duration) {
        let at = Utc::now() + chrono::Duration::from_std(delay).unwrap_or_default();
        let p = PendingShutdown { id: id.to_string(), action, reason, at_ms: at.timestamp_millis() };
        let token = {
            let mut seq = self.inner.seq.lock().unwrap();
            *seq += 1;
            *seq
        };
        {
            let mut g = self.inner.pending.lock().unwrap();
            if g.is_some() {
                return; // ya hay un apagado en marcha
            }
            *g = Some((p.clone(), token));
        }
        let _ = self.app.emit("shutdown-pending", &p);
        let me = self.clone();
        let id = id.to_string();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(delay).await;
            let still = {
                let mut g = me.inner.pending.lock().unwrap();
                match g.as_ref() {
                    Some((_, t)) if *t == token => {
                        *g = None;
                        true
                    }
                    _ => false,
                }
            };
            if still {
                me.execute(&id, action).await;
            }
        });
    }

    pub fn cancel(&self) {
        if self.inner.pending.lock().unwrap().take().is_some() {
            let _ = self.app.emit("shutdown-cancelled", ());
        }
    }

    async fn execute(&self, id: &str, action: ShutdownAction) {
        let s = self.st();
        let procs = s.procs.clone();
        let _ = procs.stop(id);
        for _ in 0..180 {
            if !procs.status(id).is_active() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let _ = self.app.emit("shutdown-done", id);
        if action == ShutdownAction::Server {
            return;
        }
        // Apagar la PC: solo cuando el mundo ya está a salvo (misma secuencia que «Detener todos y salir»).
        procs.stop_all_and_wait().await;
        s.sync.finalize_pending().await;
        s.sync.wait_handoffs(Duration::from_secs(30)).await;
        s.cloud.finalize_pending().await;
        if let Err(e) = s.cloud.wait_pushes().await {
            let _ = self.app.emit(
                "shutdown-failed",
                format!("No se apagó la PC porque el mundo no terminó de subirse: {e}"),
            );
            return;
        }
        if let Err(e) = power_off() {
            let _ = self.app.emit("shutdown-failed", format!("No se pudo apagar la PC: {e}"));
        }
    }

    // ---------- bucles ----------

    pub fn spawn_loops(&self) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let base = std::time::Instant::now();
            loop {
                me.idle_tick(base.elapsed()).await;
                tokio::time::sleep(TICK).await;
            }
        });
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(15)).await;
            loop {
                me.remote_tick().await;
                tokio::time::sleep(Duration::from_secs(20)).await;
            }
        });
    }

    async fn idle_tick(&self, now: Duration) {
        let s = self.st();
        let ids: Vec<(String, Option<&'static str>)> = s.store.read(|c| {
            c.instances
                .iter()
                .map(|i| (i.id.clone(), s.registry.get(&i.provider).ok().and_then(|p| p.player_count_command())))
                .collect()
        });
        let live_ids: Vec<String> = ids.iter().map(|(i, _)| i.clone()).collect();
        self.inner.live.lock().unwrap().retain(|k, _| live_ids.contains(k));
        for (id, cmd) in ids {
            let policy = self.policy(&id);
            if !policy.idle_enabled || cmd.is_none() || s.procs.status(&id) != ServerStatus::Running {
                if let Some(l) = self.inner.live.lock().unwrap().get_mut(&id) {
                    l.tracker.reset();
                    l.left = None;
                }
                continue;
            }
            // Pide el recuento (la respuesta la lee el gestor de procesos de la consola).
            let due = {
                let mut g = self.inner.live.lock().unwrap();
                let l = g.entry(id.clone()).or_default();
                let due = l.last_count_cmd.map(|t| t.elapsed() >= COUNT_EVERY).unwrap_or(true);
                if due {
                    l.last_count_cmd = Some(std::time::Instant::now());
                }
                due
            };
            if due {
                let _ = s.procs.send_command(&id, cmd.unwrap()).await;
                continue; // el recuento llega en el siguiente ciclo
            }
            let players = s.procs.players(&id, COUNT_MAX_AGE);
            let limit = Duration::from_secs(policy.idle_minutes as u64 * 60);
            let verdict = {
                let mut g = self.inner.live.lock().unwrap();
                let l = g.entry(id.clone()).or_default();
                let v = l.tracker.observe(now, players, limit);
                l.left = match v {
                    Idle::Waiting { left } => Some(left),
                    _ => None,
                };
                v
            };
            if verdict == Idle::Expired {
                if let Some(l) = self.inner.live.lock().unwrap().get_mut(&id) {
                    l.tracker.reset();
                }
                self.schedule(&id, policy.idle_action, format!("Nadie conectado durante {} min", policy.idle_minutes), IDLE_WARNING);
            }
        }
    }

    /// Un jugador que vuelve cancela el apagado por inactividad que esté en cuenta atrás.
    pub fn cancel_if_idle_pending_and_busy(&self, id: &str) {
        let is_idle = self.inner.pending.lock().unwrap().as_ref().map(|(p, _)| p.id == id && p.reason.starts_with("Nadie")).unwrap_or(false);
        if is_idle && self.st().procs.players(id, COUNT_MAX_AGE).map(|n| n > 0).unwrap_or(false) {
            self.cancel();
        }
    }

    // ---------- apagado remoto (nube) ----------

    async fn remote_tick(&self) {
        let s = self.st();
        let cloud_ids: Vec<String> = s.store.read(|c| c.instances.iter().filter(|i| crate::cloud::manager::is_cloud(i)).map(|i| i.id.clone()).collect());
        for id in cloud_ids {
            self.cancel_if_idle_pending_and_busy(&id);
            let running = s.procs.status(&id) == ServerStatus::Running;
            let Ok((store, dev, name)) = s.cloud.control_access(&id) else { continue };
            let allowed = self.policy(&id).remote_allowed;
            if running {
                self.publish_policy(&*store, &dev, &name, allowed).await;
                self.read_requests(&id, &*store, allowed, running).await;
            } else {
                self.retract_policy(&*store, &dev).await;
            }
        }
    }

    async fn publish_policy(&self, store: &dyn CloudStore, dev: &str, name: &str, allowed: bool) {
        if let Ok(o) = store.get(POLICY_KEY, None).await {
            if let Ok(cur) = serde_json::from_slice::<RemotePolicyFile>(&o.bytes) {
                if cur.allowed == allowed && cur.host_device_id == dev && cur.host_name == name {
                    return;
                }
            }
        }
        let f = RemotePolicyFile { allowed, host_device_id: dev.to_string(), host_name: name.to_string(), updated_at: Utc::now() };
        let _ = store.put(POLICY_KEY, serde_json::to_vec(&f).expect("serializable")).await;
    }

    /// Al parar el servidor se retira el consentimiento publicado (solo si era nuestro).
    async fn retract_policy(&self, store: &dyn CloudStore, dev: &str) {
        if let Ok(o) = store.get(POLICY_KEY, None).await {
            if let Ok(cur) = serde_json::from_slice::<RemotePolicyFile>(&o.bytes) {
                if cur.host_device_id == dev {
                    let _ = store.delete(POLICY_KEY).await;
                }
            }
        }
    }

    async fn read_requests(&self, id: &str, store: &dyn CloudStore, allowed: bool, running: bool) {
        let Ok(objs) = store.list(REQUESTS_PREFIX).await else { return };
        for o in objs {
            let Ok(got) = store.get(&o.key, None).await else { continue };
            let _ = store.delete(&o.key).await; // cada petición se atiende una sola vez
            let Ok(req) = serde_json::from_slice::<RemoteRequestFile>(&got.bytes) else { continue };
            if accept_request(allowed, running, req.requested_at, Utc::now()) {
                self.schedule(id, req.action, format!("{} pidió apagarlo", req.from_name), REMOTE_DELAY);
            }
        }
    }

    /// ¿El anfitrión actual deja que lo apaguen? (lo consulta un miembro)
    pub async fn remote_view(&self, id: &str) -> Res<Option<RemoteView>> {
        let (store, _, _) = self.st().cloud.control_access(id)?;
        let Ok(o) = store.get(POLICY_KEY, None).await else { return Ok(None) };
        let f: RemotePolicyFile = serde_json::from_slice(&o.bytes).map_err(|e| e.to_string())?;
        Ok(Some(RemoteView { allowed: f.allowed, host_name: f.host_name }))
    }

    /// Un miembro pide apagar el servidor del anfitrión (solo si dio su consentimiento).
    pub async fn request_remote(&self, id: &str, action: ShutdownAction) -> Res<()> {
        let (store, dev, name) = self.st().cloud.control_access(id)?;
        match self.remote_view(id).await? {
            Some(v) if v.allowed => {}
            Some(_) => return Err("El anfitrión no permite que otros apaguen el servidor".into()),
            None => return Err("No hay un anfitrión con el servidor encendido".into()),
        }
        let req = RemoteRequestFile { from_device_id: dev.clone(), from_name: name, action, requested_at: Utc::now() };
        let key = format!("{REQUESTS_PREFIX}{dev}-{}.json", uuid::Uuid::new_v4());
        store.put(&key, serde_json::to_vec(&req).expect("serializable")).await.map_err(|e| e.to_string())?;
        Ok(())
    }
}

// ---------- apagar la PC ----------

fn power_off() -> Res<()> {
    #[cfg(windows)]
    {
        std::process::Command::new("shutdown").args(["/s", "/t", "5"]).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        if std::process::Command::new("systemctl").arg("poweroff").status().map(|s| s.success()).unwrap_or(false) {
            return Ok(());
        }
        std::process::Command::new("shutdown").args(["-h", "now"]).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}

// ---------- comandos ----------

#[tauri::command]
pub fn get_shutdown(s: tauri::State<'_, AppState>, id: String) -> Res<ShutdownView> {
    s.shutdown.view(&id)
}

#[tauri::command]
pub fn set_shutdown_policy(s: tauri::State<'_, AppState>, id: String, policy: ShutdownPolicy) -> Res<()> {
    s.shutdown.set_policy(&id, policy)
}

/// «Apagar ahora» desde esta PC (cuenta atrás corta con opción de cancelar).
#[tauri::command]
pub fn shutdown_now(s: tauri::State<'_, AppState>, id: String, action: ShutdownAction) -> Res<()> {
    if !s.procs.status(&id).is_active() && action == ShutdownAction::Server {
        return Err("El servidor no está en marcha".into());
    }
    s.shutdown.schedule(&id, action, "Apagado manual".into(), MANUAL_DELAY);
    Ok(())
}

#[tauri::command]
pub fn cancel_shutdown(s: tauri::State<'_, AppState>) {
    s.shutdown.cancel();
}

#[tauri::command]
pub async fn remote_shutdown_state(s: tauri::State<'_, AppState>, id: String) -> Res<Option<RemoteView>> {
    let sd = s.shutdown.clone();
    sd.remote_view(&id).await
}

#[tauri::command]
pub async fn remote_shutdown_request(s: tauri::State<'_, AppState>, id: String, action: ShutdownAction) -> Res<()> {
    let sd = s.shutdown.clone();
    sd.request_remote(&id, action).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIM: Duration = Duration::from_secs(30 * 60);
    fn m(n: u64) -> Duration {
        Duration::from_secs(n * 60)
    }

    #[test]
    fn counts_only_while_empty() {
        let mut t = IdleTracker::default();
        assert_eq!(t.observe(m(0), Some(0), LIM), Idle::Waiting { left: LIM });
        assert_eq!(t.observe(m(10), Some(0), LIM), Idle::Waiting { left: m(20) });
        assert_eq!(t.observe(m(29), Some(0), LIM), Idle::Waiting { left: m(1) });
        assert_eq!(t.observe(m(30), Some(0), LIM), Idle::Expired);
    }

    #[test]
    fn a_player_or_unknown_count_resets() {
        let mut t = IdleTracker::default();
        t.observe(m(0), Some(0), LIM);
        assert_eq!(t.observe(m(20), Some(2), LIM), Idle::Busy);
        assert_eq!(t.observe(m(25), Some(0), LIM), Idle::Waiting { left: LIM });
        // sin dato fiable nunca se apaga
        assert_eq!(t.observe(m(26), None, LIM), Idle::Busy);
        assert_eq!(t.observe(m(70), None, LIM), Idle::Busy);
    }

    #[test]
    fn policy_is_clamped_and_tolerates_missing_fields() {
        let p: ShutdownPolicy = serde_json::from_str("{}").unwrap();
        assert_eq!((p.idle_enabled, p.idle_minutes, p.remote_allowed), (false, 30, false));
        let p = ShutdownPolicy { idle_minutes: 1, ..Default::default() }.sanitized();
        assert_eq!(p.idle_minutes, MIN_IDLE_MINUTES);
        let p = ShutdownPolicy { idle_minutes: 99999, ..Default::default() }.sanitized();
        assert_eq!(p.idle_minutes, MAX_IDLE_MINUTES);
    }

    #[test]
    fn remote_requests_need_consent_and_freshness() {
        let now = Utc::now();
        let old = now - chrono::Duration::minutes(11);
        assert!(accept_request(true, true, now, now));
        assert!(!accept_request(false, true, now, now), "sin consentimiento");
        assert!(!accept_request(true, false, now, now), "servidor parado");
        assert!(!accept_request(true, true, old, now), "petición vieja");
        assert!(!accept_request(true, true, now + chrono::Duration::minutes(5), now), "fecha del futuro");
    }

    #[tokio::test]
    async fn control_files_roundtrip_through_a_store() {
        use crate::cloud::s3::mem::MemStore;
        let s = MemStore::default();
        let f = RemotePolicyFile { allowed: true, host_device_id: "a".into(), host_name: "A".into(), updated_at: Utc::now() };
        s.put(POLICY_KEY, serde_json::to_vec(&f).unwrap()).await.unwrap();
        let got: RemotePolicyFile = serde_json::from_slice(&s.get(POLICY_KEY, None).await.unwrap().bytes).unwrap();
        assert_eq!(got, f);
        let r = RemoteRequestFile { from_device_id: "b".into(), from_name: "B".into(), action: ShutdownAction::Pc, requested_at: Utc::now() };
        s.put(&format!("{REQUESTS_PREFIX}b-1.json"), serde_json::to_vec(&r).unwrap()).await.unwrap();
        assert_eq!(s.list(REQUESTS_PREFIX).await.unwrap().len(), 1);
    }
}
