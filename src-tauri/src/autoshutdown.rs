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
    /// Detener el servidor y volver a iniciarlo.
    Restart,
    /// Detener el servidor, esperar a que el mundo esté a salvo y apagar la PC.
    Pc,
    /// Igual, pero suspendiendo la PC.
    Suspend,
    /// Igual, pero hibernando la PC.
    Hibernate,
}

impl ShutdownAction {
    /// ¿Afecta a la PC entera (y no solo al servidor)?
    pub fn touches_pc(self) -> bool {
        matches!(self, ShutdownAction::Pc | ShutdownAction::Suspend | ShutdownAction::Hibernate)
    }
    fn label(self) -> &'static str {
        match self {
            ShutdownAction::Server => "Se detendrá el servidor",
            ShutdownAction::Restart => "Se reiniciará el servidor",
            ShutdownAction::Pc => "Se apagarán el servidor y la PC",
            ShutdownAction::Suspend => "Se detendrá el servidor y se suspenderá la PC",
            ShutdownAction::Hibernate => "Se detendrá el servidor y se hibernará la PC",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShutdownPolicy {
    pub idle_enabled: bool,
    pub idle_minutes: u32,
    pub idle_action: ShutdownAction,
    /// Consentimiento: otros miembros pueden detener o reiniciar el servidor.
    pub remote_server: bool,
    /// Consentimiento: otros miembros pueden apagar, suspender o hibernar la PC.
    pub remote_pc: bool,
    /// Apagado diario a una hora fija (`HH:MM`, hora de esta PC).
    pub schedule_enabled: bool,
    pub schedule_time: String,
    pub schedule_action: ShutdownAction,
    /// Franja en la que NO se apaga por inactividad (`HH:MM`; puede cruzar la medianoche).
    pub protect_enabled: bool,
    pub protect_from: String,
    pub protect_to: String,
    /// Tiempo máximo encendido seguido, en horas (0 = sin límite).
    pub max_hours: u32,
    pub max_hours_action: ShutdownAction,
    /// MAC de la PC a despertar con Wake-on-LAN (opcional).
    pub wol_mac: String,
}

impl Default for ShutdownPolicy {
    fn default() -> Self {
        ShutdownPolicy {
            idle_enabled: false,
            idle_minutes: 30,
            idle_action: ShutdownAction::Server,
            remote_server: false,
            remote_pc: false,
            schedule_enabled: false,
            schedule_time: "04:00".into(),
            schedule_action: ShutdownAction::Server,
            protect_enabled: false,
            protect_from: "20:00".into(),
            protect_to: "23:59".into(),
            max_hours: 0,
            max_hours_action: ShutdownAction::Restart,
            wol_mac: String::new(),
        }
    }
}

impl ShutdownPolicy {
    pub fn sanitized(mut self) -> Self {
        let d = ShutdownPolicy::default();
        self.idle_minutes = self.idle_minutes.clamp(MIN_IDLE_MINUTES, MAX_IDLE_MINUTES);
        self.max_hours = self.max_hours.min(240);
        if parse_hhmm(&self.schedule_time).is_none() {
            self.schedule_time = d.schedule_time;
        }
        if parse_hhmm(&self.protect_from).is_none() {
            self.protect_from = d.protect_from;
        }
        if parse_hhmm(&self.protect_to).is_none() {
            self.protect_to = d.protect_to;
        }
        self.wol_mac = self.wol_mac.trim().to_string();
        self
    }

    /// ¿Se permite pedir esta acción a otro miembro?
    pub fn allows_remote(&self, action: ShutdownAction) -> bool {
        if action.touches_pc() {
            self.remote_pc
        } else {
            self.remote_server
        }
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
    first_zero: Option<Duration>,
    empty_since: Option<Duration>,
}

/// Un recuento a 0 debe repetirse durante este tiempo antes de empezar a contar
/// (evita apagar por una reconexión o un reinicio del cliente).
pub const EMPTY_CONFIRM: Duration = Duration::from_secs(60);

impl IdleTracker {
    pub fn observe(&mut self, now: Duration, players: Option<u32>, limit: Duration) -> Idle {
        match players {
            Some(0) => {
                let first = *self.first_zero.get_or_insert(now);
                if now.saturating_sub(first) < EMPTY_CONFIRM {
                    return Idle::Busy; // aún no se confirma que esté vacío
                }
                let since = *self.empty_since.get_or_insert(now);
                let idle = now.saturating_sub(since);
                if idle >= limit {
                    Idle::Expired
                } else {
                    Idle::Waiting { left: limit - idle }
                }
            }
            _ => {
                self.reset();
                Idle::Busy
            }
        }
    }
    pub fn reset(&mut self) {
        self.first_zero = None;
        self.empty_since = None;
    }
}

/// `HH:MM` → minutos desde las 00:00.
pub fn parse_hhmm(t: &str) -> Option<u32> {
    let (h, m) = t.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// ¿`now` (minutos del día) cae en la franja `[from, to]`? Admite franjas que cruzan la medianoche.
pub fn in_window(now: u32, from: u32, to: u32) -> bool {
    if from <= to {
        now >= from && now <= to
    } else {
        now >= from || now <= to
    }
}

/// ¿Toca el apagado programado? Vale durante los 10 minutos siguientes a la hora, una vez al día.
pub fn schedule_due(now_min: u32, sched_min: u32, last_fired_day: Option<u32>, today: u32) -> bool {
    let since = (now_min + 1440 - sched_min) % 1440;
    since < 10 && last_fired_day != Some(today)
}

/// Paquete mágico de Wake-on-LAN para una MAC (`AA:BB:CC:DD:EE:FF` o con `-`).
pub fn magic_packet(mac: &str) -> Result<Vec<u8>, String> {
    let bytes: Vec<u8> = mac
        .split(|c| c == ':' || c == '-')
        .map(|p| u8::from_str_radix(p.trim(), 16).map_err(|_| format!("MAC no válida: {mac}")))
        .collect::<Result<_, _>>()?;
    if bytes.len() != 6 {
        return Err(format!("MAC no válida: {mac} (deben ser 6 pares, como AA:BB:CC:DD:EE:FF)"));
    }
    let mut p = vec![0xFFu8; 6];
    for _ in 0..16 {
        p.extend_from_slice(&bytes);
    }
    Ok(p)
}

/// ¿Se acepta una petición remota?
pub fn accept_request(allowed: bool, running: bool, requested_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    allowed && running && (now - requested_at).num_seconds() <= REQUEST_MAX_AGE_SECS && requested_at <= now + chrono::Duration::seconds(60)
}

// ---------- ficheros de control en la nube ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePolicyFile {
    pub allow_server: bool,
    pub allow_pc: bool,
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
    /// El anfitrión permite que otros detengan/reinicien el servidor.
    pub allow_server: bool,
    /// El anfitrión permite que otros apaguen/suspendan/hibernen su PC.
    pub allow_pc: bool,
    pub host_name: String,
}

#[derive(Default)]
struct Live {
    tracker: IdleTracker,
    last_count_cmd: Option<std::time::Instant>,
    left: Option<Duration>,
    running_since: Option<std::time::Instant>,
    last_sched_day: Option<u32>,
    max_fired: bool,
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
        self.announce(&p, delay);
        let me = self.clone();
        let id = id.to_string();
        let reason = p.reason.clone();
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
                crate::history::note_end(&id, &reason, !matches!(action, ShutdownAction::Server | ShutdownAction::Restart));
                me.execute(&id, action).await;
            }
        });
    }

    /// Avisa por notificación del sistema y dentro del juego (a los jugadores conectados).
    fn announce(&self, p: &PendingShutdown, delay: Duration) {
        let secs = delay.as_secs();
        let when = if secs >= 60 { format!("{} min", secs.div_ceil(60)) } else { format!("{secs} s") };
        let text = format!("{} en {when}. {}.", p.action.label(), p.reason);
        {
            use tauri_plugin_notification::NotificationExt;
            let _ = self.app.notification().builder().title("ServerHub").body(&text).show();
        }
        let msg = match p.action {
            ShutdownAction::Restart => format!("El servidor se reiniciara en {when}. Guarda tu progreso."),
            _ => format!("El servidor se apagara en {when}. Guarda tu progreso."),
        };
        let s = self.st();
        let cmd = s.store.read(|c| c.instance(&p.id).ok().and_then(|i| s.registry.get(&i.provider).ok().and_then(|pr| pr.broadcast_command(&msg))));
        if let Some(cmd) = cmd {
            let procs = s.procs.clone();
            let id = p.id.clone();
            tauri::async_runtime::spawn(async move {
                let _ = procs.send_command(&id, &cmd).await;
            });
        }
    }

    pub fn cancel(&self) {
        if let Some((p, _)) = self.inner.pending.lock().unwrap().take() {
            let _ = self.app.emit("shutdown-cancelled", ());
            let s = self.st();
            let cmd = s.store.read(|c| c.instance(&p.id).ok().and_then(|i| s.registry.get(&i.provider).ok().and_then(|pr| pr.broadcast_command("Apagado cancelado."))));
            if let Some(cmd) = cmd {
                let procs = s.procs.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = procs.send_command(&p.id, &cmd).await;
                });
            }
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
        if action == ShutdownAction::Restart {
            // Espera a que el mundo se suba y vuelve a iniciar (start_instance vuelve a reservar el turno).
            if let Err(e) = s.cloud.wait_pushes().await {
                let _ = self.app.emit("shutdown-failed", format!("No se reinició: el mundo no terminó de subirse: {e}"));
                return;
            }
            let app = self.app.clone();
            let st = app.state::<AppState>();
            if let Err(e) = crate::commands::start_instance(app.clone(), st, id.to_string(), Some(true)).await {
                let _ = self.app.emit("shutdown-failed", format!("No se pudo reiniciar el servidor: {e}"));
            }
            return;
        }
        // Apagar/suspender/hibernar la PC: solo cuando el mundo ya está a salvo (como «Detener todos y salir»).
        procs.stop_all_and_wait().await;
        s.sync.finalize_pending().await;
        s.sync.wait_handoffs(Duration::from_secs(30)).await;
        s.cloud.finalize_pending().await;
        if let Err(e) = s.cloud.wait_pushes().await {
            let _ = self.app.emit("shutdown-failed", format!("No se tocó la PC porque el mundo no terminó de subirse: {e}"));
            return;
        }
        if let Err(e) = power(action) {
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
                me.tick(base.elapsed()).await;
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

    async fn tick(&self, now: Duration) {
        use chrono::Timelike;
        let s = self.st();
        let ids: Vec<(String, Option<&'static str>)> = s.store.read(|c| {
            c.instances
                .iter()
                .map(|i| (i.id.clone(), s.registry.get(&i.provider).ok().and_then(|p| p.player_count_command())))
                .collect()
        });
        let live_ids: Vec<String> = ids.iter().map(|(i, _)| i.clone()).collect();
        self.inner.live.lock().unwrap().retain(|k, _| live_ids.contains(k));
        let local = chrono::Local::now();
        let now_min = local.hour() * 60 + local.minute();
        let today = chrono::Datelike::num_days_from_ce(&local.date_naive()) as u32;
        for (id, cmd) in ids {
            let policy = self.policy(&id);
            if s.procs.status(&id) != ServerStatus::Running {
                self.inner.live.lock().unwrap().remove(&id);
                continue;
            }
            // Horario fijo y tiempo máximo encendido: no dependen de contar jugadores.
            let (sched_hit, max_hit) = {
                let mut g = self.inner.live.lock().unwrap();
                let l = g.entry(id.clone()).or_default();
                let since = *l.running_since.get_or_insert_with(std::time::Instant::now);
                let sched = policy.schedule_enabled
                    && parse_hhmm(&policy.schedule_time).map(|m| schedule_due(now_min, m, l.last_sched_day, today)).unwrap_or(false);
                if sched {
                    l.last_sched_day = Some(today);
                }
                let max = policy.max_hours > 0 && !l.max_fired && since.elapsed() >= Duration::from_secs(policy.max_hours as u64 * 3600);
                if max {
                    l.max_fired = true;
                }
                (sched, max)
            };
            if sched_hit {
                self.schedule(&id, policy.schedule_action, format!("Apagado programado de las {}", policy.schedule_time), IDLE_WARNING);
            } else if max_hit {
                self.schedule(&id, policy.max_hours_action, format!("Lleva {} h encendido", policy.max_hours), IDLE_WARNING);
            }
            if !policy.idle_enabled || cmd.is_none() {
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
            // Franja protegida: no se cuenta inactividad.
            let protected = policy.protect_enabled
                && match (parse_hhmm(&policy.protect_from), parse_hhmm(&policy.protect_to)) {
                    (Some(f), Some(t)) => in_window(now_min, f, t),
                    _ => false,
                };
            let players = if protected { None } else { s.procs.players(&id, COUNT_MAX_AGE) };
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
            let policy = self.policy(&id);
            if running {
                self.publish_policy(&*store, &dev, &name, &policy).await;
                self.read_requests(&id, &*store, &policy, running).await;
            } else {
                self.retract_policy(&*store, &dev).await;
            }
        }
    }

    async fn publish_policy(&self, store: &dyn CloudStore, dev: &str, name: &str, policy: &ShutdownPolicy) {
        if let Ok(o) = store.get(POLICY_KEY, None).await {
            if let Ok(cur) = serde_json::from_slice::<RemotePolicyFile>(&o.bytes) {
                if cur.allow_server == policy.remote_server && cur.allow_pc == policy.remote_pc && cur.host_device_id == dev && cur.host_name == name {
                    return;
                }
            }
        }
        let f = RemotePolicyFile {
            allow_server: policy.remote_server,
            allow_pc: policy.remote_pc,
            host_device_id: dev.to_string(),
            host_name: name.to_string(),
            updated_at: Utc::now(),
        };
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

    async fn read_requests(&self, id: &str, store: &dyn CloudStore, policy: &ShutdownPolicy, running: bool) {
        let Ok(objs) = store.list(REQUESTS_PREFIX).await else { return };
        for o in objs {
            let Ok(got) = store.get(&o.key, None).await else { continue };
            let _ = store.delete(&o.key).await; // cada petición se atiende una sola vez
            let Ok(req) = serde_json::from_slice::<RemoteRequestFile>(&got.bytes) else { continue };
            if accept_request(policy.allows_remote(req.action), running, req.requested_at, Utc::now()) {
                self.schedule(id, req.action, format!("{} lo pidió", req.from_name), REMOTE_DELAY);
            }
        }
    }

    /// ¿Qué deja hacer el anfitrión actual? (lo consulta un miembro)
    pub async fn remote_view(&self, id: &str) -> Res<Option<RemoteView>> {
        let (store, _, _) = self.st().cloud.control_access(id)?;
        let Ok(o) = store.get(POLICY_KEY, None).await else { return Ok(None) };
        let f: RemotePolicyFile = serde_json::from_slice(&o.bytes).map_err(|e| e.to_string())?;
        Ok(Some(RemoteView { allow_server: f.allow_server, allow_pc: f.allow_pc, host_name: f.host_name }))
    }

    /// Un miembro pide una acción al anfitrión (solo si dio su consentimiento para ella).
    pub async fn request_remote(&self, id: &str, action: ShutdownAction) -> Res<()> {
        let (store, dev, name) = self.st().cloud.control_access(id)?;
        match self.remote_view(id).await? {
            Some(v) if (if action.touches_pc() { v.allow_pc } else { v.allow_server }) => {}
            Some(_) => return Err("El anfitrión no permite esta acción".into()),
            None => return Err("No hay un anfitrión con el servidor encendido".into()),
        }
        let req = RemoteRequestFile { from_device_id: dev.clone(), from_name: name, action, requested_at: Utc::now() };
        let key = format!("{REQUESTS_PREFIX}{dev}-{}.json", uuid::Uuid::new_v4());
        store.put(&key, serde_json::to_vec(&req).expect("serializable")).await.map_err(|e| e.to_string())?;
        Ok(())
    }
}

// ---------- apagar / suspender / hibernar la PC ----------

fn power(action: ShutdownAction) -> Res<()> {
    #[cfg(windows)]
    {
        let (prog, args): (&str, &[&str]) = match action {
            ShutdownAction::Suspend => ("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
            ShutdownAction::Hibernate => ("shutdown", &["/h"]),
            _ => ("shutdown", &["/s", "/t", "5"]),
        };
        std::process::Command::new(prog).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let verb = match action {
            ShutdownAction::Suspend => "suspend",
            ShutdownAction::Hibernate => "hibernate",
            _ => "poweroff",
        };
        if std::process::Command::new("systemctl").arg(verb).status().map(|s| s.success()).unwrap_or(false) {
            return Ok(());
        }
        if verb == "poweroff" {
            return std::process::Command::new("shutdown").args(["-h", "now"]).spawn().map(|_| ()).map_err(|e| e.to_string());
        }
        Err(format!("systemctl {verb} falló"))
    }
}

/// Envía un paquete mágico por difusión (la PC destino debe estar en tu misma red y tener WoL activado).
pub fn send_wol(mac: &str) -> Res<()> {
    let packet = magic_packet(mac)?;
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.set_broadcast(true).map_err(|e| e.to_string())?;
    sock.send_to(&packet, "255.255.255.255:9").map_err(|e| e.to_string())?;
    Ok(())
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
    if !s.procs.status(&id).is_active() && !action.touches_pc() {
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

#[tauri::command]
pub fn wake_pc(mac: String) -> Res<()> {
    send_wol(&mac)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIM: Duration = Duration::from_secs(30 * 60);
    fn m(n: u64) -> Duration {
        Duration::from_secs(n * 60)
    }

    #[test]
    fn counts_only_while_empty_after_confirmation() {
        let mut t = IdleTracker::default();
        // el primer minuto solo confirma que está vacío
        assert_eq!(t.observe(m(0), Some(0), LIM), Idle::Busy);
        assert_eq!(t.observe(m(1), Some(0), LIM), Idle::Waiting { left: LIM });
        assert_eq!(t.observe(m(11), Some(0), LIM), Idle::Waiting { left: m(20) });
        assert_eq!(t.observe(m(31), Some(0), LIM), Idle::Expired);
    }

    #[test]
    fn a_player_or_unknown_count_resets() {
        let mut t = IdleTracker::default();
        t.observe(m(0), Some(0), LIM);
        t.observe(m(2), Some(0), LIM);
        assert_eq!(t.observe(m(20), Some(2), LIM), Idle::Busy);
        // una vuelta a 0 vuelve a necesitar confirmación
        assert_eq!(t.observe(m(25), Some(0), LIM), Idle::Busy);
        assert_eq!(t.observe(m(26), Some(0), LIM), Idle::Waiting { left: LIM });
        // sin dato fiable nunca se apaga
        assert_eq!(t.observe(m(27), None, LIM), Idle::Busy);
        assert_eq!(t.observe(m(70), None, LIM), Idle::Busy);
    }

    #[test]
    fn policy_is_clamped_and_tolerates_missing_fields() {
        let p: ShutdownPolicy = serde_json::from_str("{}").unwrap();
        assert_eq!((p.idle_enabled, p.idle_minutes, p.remote_server, p.remote_pc), (false, 30, false, false));
        let p = ShutdownPolicy { idle_minutes: 1, schedule_time: "25:99".into(), max_hours: 9999, ..Default::default() }.sanitized();
        assert_eq!(p.idle_minutes, MIN_IDLE_MINUTES);
        assert_eq!(p.schedule_time, "04:00");
        assert_eq!(p.max_hours, 240);
        let p = ShutdownPolicy { idle_minutes: 99999, ..Default::default() }.sanitized();
        assert_eq!(p.idle_minutes, MAX_IDLE_MINUTES);
    }

    #[test]
    fn remote_permissions_are_separate() {
        let p = ShutdownPolicy { remote_server: true, ..Default::default() };
        assert!(p.allows_remote(ShutdownAction::Server));
        assert!(p.allows_remote(ShutdownAction::Restart));
        assert!(!p.allows_remote(ShutdownAction::Pc));
        assert!(!p.allows_remote(ShutdownAction::Suspend));
        let p = ShutdownPolicy { remote_pc: true, ..Default::default() };
        assert!(p.allows_remote(ShutdownAction::Hibernate));
        assert!(!p.allows_remote(ShutdownAction::Server));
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

    #[test]
    fn time_helpers() {
        assert_eq!(parse_hhmm("04:30"), Some(270));
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("abc"), None);
        let (f, t) = (parse_hhmm("22:00").unwrap(), parse_hhmm("02:00").unwrap());
        assert!(in_window(23 * 60, f, t) && in_window(60, f, t) && !in_window(12 * 60, f, t));
        assert!(in_window(600, 540, 720) && !in_window(800, 540, 720));
        // programado: 10 min de margen, una vez al día, también cruzando medianoche
        assert!(schedule_due(270, 270, None, 5));
        assert!(schedule_due(279, 270, None, 5));
        assert!(!schedule_due(280, 270, None, 5));
        assert!(!schedule_due(270, 270, Some(5), 5));
        assert!(schedule_due(2, 1435, None, 5));
    }

    #[test]
    fn wake_on_lan_packet() {
        let p = magic_packet("AA:bb:CC-dd:ee:01").unwrap();
        assert_eq!(p.len(), 102);
        assert_eq!(&p[..6], &[0xFF; 6]);
        assert_eq!(&p[6..12], &[0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x01]);
        assert_eq!(&p[96..], &[0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x01]);
        assert!(magic_packet("AA:BB").is_err());
        assert!(magic_packet("zz:bb:cc:dd:ee:ff").is_err());
    }

    #[tokio::test]
    async fn control_files_roundtrip_through_a_store() {
        use crate::cloud::s3::mem::MemStore;
        let s = MemStore::default();
        let f = RemotePolicyFile { allow_server: true, allow_pc: false, host_device_id: "a".into(), host_name: "A".into(), updated_at: Utc::now() };
        s.put(POLICY_KEY, serde_json::to_vec(&f).unwrap()).await.unwrap();
        let got: RemotePolicyFile = serde_json::from_slice(&s.get(POLICY_KEY, None).await.unwrap().bytes).unwrap();
        assert_eq!(got, f);
        let r = RemoteRequestFile { from_device_id: "b".into(), from_name: "B".into(), action: ShutdownAction::Pc, requested_at: Utc::now() };
        s.put(&format!("{REQUESTS_PREFIX}b-1.json"), serde_json::to_vec(&r).unwrap()).await.unwrap();
        assert_eq!(s.list(REQUESTS_PREFIX).await.unwrap().len(), 1);
    }
}
