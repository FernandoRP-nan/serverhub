//! Historial de sesiones de cada servidor: quién lo encendió, cuánto duró, por qué terminó y cuántos
//! jugadores hubo. Se guarda en `<datos de ServerHub>/history/<id>.json` y, en servidores de la nube,
//! cada sesión se publica también en el bucket del grupo (`history/<sesión>.json`) para que todos los
//! miembros vean también las sesiones que hospedaron los demás.

use crate::commands::AppState;
use crate::process::ServerStatus;
use crate::util::serverhub_root;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

type Res<T> = Result<T, String>;

const MAX_SESSIONS: usize = 300;
const MAX_NAMES: usize = 200;
const TICK: Duration = Duration::from_secs(60);
/// Cada cuánto se publica a la nube una sesión en curso.
const PUSH_EVERY_TICKS: u32 = 5;
/// Una sesión ajena sin señales de vida durante este tiempo se da por cortada.
const STALE_SECS: i64 = 600;
const CLOUD_PREFIX: &str = "history/";
const MAX_CLOUD_FETCH: usize = 60;

pub const END_MANUAL_REASON: &str = "Detenido manualmente";
const REMOTE_SUFFIX: &str = " pidió apagarlo";
const IDLE_PREFIX: &str = "Nadie conectado";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EndKind {
    /// Alguien lo detuvo desde ServerHub.
    Manual,
    /// Apagado por inactividad.
    Idle,
    /// Otro miembro pidió el apagado.
    Remote,
    /// Falló o terminó solo.
    Crashed,
    /// La app o la PC se cerró sin avisar.
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub id: String,
    /// Nombre de la PC (o del miembro) que lo hospedó.
    pub host: String,
    pub started_at: DateTime<Utc>,
    /// Última señal de vida (para detectar sesiones cortadas).
    pub last_seen: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub end_kind: Option<EndKind>,
    pub end_reason: Option<String>,
    /// Quién pidió o hizo el apagado, si se sabe.
    pub end_by: Option<String>,
    /// También se apagó la PC.
    pub pc_off: bool,
    /// Máximo de jugadores a la vez.
    pub peak_players: u32,
    /// Jugadores conectados ahora (solo mientras dura).
    pub players_now: Option<u32>,
    /// Nombres distintos vistos durante la sesión.
    pub players: Vec<String>,
}

impl Default for Session {
    fn default() -> Self {
        let now = Utc::now();
        Session {
            id: String::new(),
            host: String::new(),
            started_at: now,
            last_seen: now,
            ended_at: None,
            end_kind: None,
            end_reason: None,
            end_by: None,
            pc_off: false,
            peak_players: 0,
            players_now: None,
            players: Vec::new(),
        }
    }
}

impl Session {
    pub fn secs(&self, now: DateTime<Utc>) -> i64 {
        (self.ended_at.unwrap_or(now) - self.started_at).num_seconds().max(0)
    }
    fn note_player(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() || self.players.iter().any(|p| p == name) || self.players.len() >= MAX_NAMES {
            return;
        }
        self.players.push(name.to_string());
    }
    fn note_count(&mut self, n: u32) {
        self.players_now = Some(n);
        self.peak_players = self.peak_players.max(n);
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryView {
    /// Más reciente primero.
    pub sessions: Vec<Session>,
    pub total_secs: i64,
    pub count: usize,
    pub peak_players: u32,
    pub unique_players: usize,
    /// Id de la sesión que está en marcha en esta PC.
    pub active: Option<String>,
    /// La parte de la nube no se pudo leer (se muestra lo local).
    pub cloud_error: Option<String>,
}

// ---------- lógica pura ----------

/// Lee las respuestas del comando `players` y las líneas de conexión de la consola.
#[derive(Debug, Default)]
pub struct PlayerScan {
    expect: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    Count(u32),
    Name(String),
    Nothing,
}

impl PlayerScan {
    /// «Players connected (2):» abre una lista; las dos líneas siguientes que empiezan con «-» son nombres.
    pub fn feed(&mut self, line: &str) -> Seen {
        let l = strip_stamp(line).trim();
        if let Some(n) = parse_count(l) {
            self.expect = n;
            return Seen::Count(n);
        }
        if self.expect > 0 {
            if let Some(name) = l.strip_prefix('-') {
                self.expect -= 1;
                let name = name.trim();
                if !name.is_empty() {
                    return Seen::Name(name.to_string());
                }
            } else {
                self.expect = 0;
            }
        }
        if let Some(name) = parse_connected(l) {
            return Seen::Name(name);
        }
        Seen::Nothing
    }
}

/// Quita un prefijo «[22-12-26 10:00:00.000]».
fn strip_stamp(l: &str) -> &str {
    let t = l.trim_start();
    if t.starts_with('[') {
        if let Some(i) = t.find(']') {
            return t[i + 1..].trim_start();
        }
    }
    t
}

fn parse_count(l: &str) -> Option<u32> {
    let low = l.to_lowercase();
    let i = low.find("players connected (")? + "players connected (".len();
    let digits: String = low[i..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// `... "Nombre" fully connected ...` → Nombre
fn parse_connected(l: &str) -> Option<String> {
    let i = l.find("fully connected")?;
    let before = l[..i].trim_end();
    let before = before.strip_suffix('"')?;
    let start = before.rfind('"')?;
    let name = before[start + 1..].trim();
    (!name.is_empty() && name.len() <= 64).then(|| name.to_string())
}

/// Clasifica el motivo de un apagado pedido por ServerHub y extrae quién lo pidió.
pub fn classify_reason(reason: &str, local_name: &str) -> (EndKind, Option<String>) {
    if let Some(who) = reason.strip_suffix(REMOTE_SUFFIX) {
        (EndKind::Remote, Some(who.to_string()))
    } else if reason.starts_with(IDLE_PREFIX) {
        (EndKind::Idle, None)
    } else {
        (EndKind::Manual, Some(local_name.to_string()))
    }
}

/// Une las sesiones conocidas: por cada id gana la que se vio más tarde (una terminada gana a una abierta).
pub fn merge(local: Vec<Session>, remote: Vec<Session>) -> Vec<Session> {
    let mut map: HashMap<String, Session> = HashMap::new();
    for s in local.into_iter().chain(remote) {
        match map.get(&s.id) {
            Some(cur) if rank(cur) >= rank(&s) => {}
            _ => {
                map.insert(s.id.clone(), s);
            }
        }
    }
    let mut v: Vec<Session> = map.into_values().collect();
    v.sort_by_key(|s| std::cmp::Reverse(s.started_at));
    v.truncate(MAX_SESSIONS);
    v
}

fn rank(s: &Session) -> (bool, DateTime<Utc>) {
    (s.ended_at.is_some(), s.last_seen)
}

/// Cierra las sesiones abiertas que nadie sigue alimentando.
pub fn close_stale(sessions: &mut [Session], now: DateTime<Utc>, live: &[String]) {
    for s in sessions.iter_mut() {
        if s.ended_at.is_none() && !live.contains(&s.id) && (now - s.last_seen).num_seconds() > STALE_SECS {
            s.ended_at = Some(s.last_seen);
            s.end_kind = Some(EndKind::Interrupted);
            s.end_reason = Some("Se cerró sin avisar (la app o la PC se apagó)".into());
        }
    }
}

pub fn summarize(sessions: Vec<Session>, now: DateTime<Utc>, active: Option<String>, cloud_error: Option<String>) -> HistoryView {
    let mut names: Vec<&str> = sessions.iter().flat_map(|s| s.players.iter().map(|p| p.as_str())).collect();
    names.sort_unstable();
    names.dedup();
    HistoryView {
        total_secs: sessions.iter().map(|s| s.secs(now)).sum(),
        count: sessions.len(),
        peak_players: sessions.iter().map(|s| s.peak_players).max().unwrap_or(0),
        unique_players: names.len(),
        sessions,
        active,
        cloud_error,
    }
}

// ---------- estado y disco ----------

#[derive(Default)]
struct Live {
    /// Sesión en marcha por instancia.
    active: HashMap<String, Session>,
    scans: HashMap<String, PlayerScan>,
    /// Motivo de apagado fijado por ServerHub antes de parar: (motivo, apagar PC).
    intents: HashMap<String, (String, bool)>,
    ticks: u32,
}

fn live() -> &'static Mutex<Live> {
    static L: OnceLock<Mutex<Live>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(Live::default()))
}

fn file_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

fn path_for(id: &str) -> PathBuf {
    let safe: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    serverhub_root().join("history").join(format!("{safe}.json"))
}

fn load_from(path: &PathBuf) -> Vec<Session> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_to(path: &PathBuf, sessions: &[Session]) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(sessions) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

/// Inserta o actualiza una sesión en el fichero local de la instancia.
fn upsert(id: &str, s: &Session) {
    let _g = file_lock().lock().unwrap();
    let p = path_for(id);
    let cur = load_from(&p);
    save_to(&p, &merge(cur, vec![s.clone()]));
}

fn local_name(app: &AppHandle) -> String {
    app.state::<AppState>().sync.device_name()
}

fn changed(app: &AppHandle, id: &str) {
    let _ = app.emit("history-update", id);
}

// ---------- ganchos del gestor de procesos ----------

/// Se llama al lanzar el servidor: abre una sesión nueva.
pub fn on_start(app: &AppHandle, id: &str) {
    let now = Utc::now();
    let s = Session {
        id: uuid::Uuid::new_v4().to_string(),
        host: local_name(app),
        started_at: now,
        last_seen: now,
        ..Default::default()
    };
    {
        let mut l = live().lock().unwrap();
        l.active.insert(id.to_string(), s.clone());
        l.scans.insert(id.to_string(), PlayerScan::default());
        l.intents.remove(id);
    }
    upsert(id, &s);
    publish(app, id, s);
    changed(app, id);
}

/// Servidor recuperado tras reiniciar ServerHub: retoma la sesión abierta o crea una.
pub fn adopt(app: &AppHandle, id: &str) {
    let existing = {
        let _g = file_lock().lock().unwrap();
        load_from(&path_for(id)).into_iter().find(|s| s.ended_at.is_none() && s.host == local_name(app))
    };
    match existing {
        Some(mut s) => {
            s.last_seen = Utc::now();
            let mut l = live().lock().unwrap();
            l.scans.insert(id.to_string(), PlayerScan::default());
            l.active.insert(id.to_string(), s);
        }
        None => on_start(app, id),
    }
}

/// ServerHub fija el motivo de un apagado que está a punto de ejecutar.
pub fn note_end(id: &str, reason: &str, pc_off: bool) {
    live().lock().unwrap().intents.insert(id.to_string(), (reason.to_string(), pc_off));
}

/// Se llama cuando el servidor pasa a Stopped / Crashed / UpdateFailed.
pub fn on_end(app: &AppHandle, id: &str, st: ServerStatus, fail: Option<String>) {
    let name = local_name(app);
    let done = {
        let mut l = live().lock().unwrap();
        l.scans.remove(id);
        let intent = l.intents.remove(id);
        let Some(mut s) = l.active.remove(id) else { return };
        let now = Utc::now();
        s.ended_at = Some(now);
        s.last_seen = now;
        s.players_now = None;
        match st {
            ServerStatus::Stopped => {
                let (reason, pc) = intent.unwrap_or_else(|| (END_MANUAL_REASON.to_string(), false));
                let (kind, by) = classify_reason(&reason, &name);
                s.end_kind = Some(kind);
                s.end_reason = Some(reason);
                s.end_by = by;
                s.pc_off = pc;
            }
            _ => {
                s.end_kind = Some(EndKind::Crashed);
                s.end_reason = Some(fail.unwrap_or_else(|| "El servidor falló".into()));
            }
        }
        s
    };
    upsert(id, &done);
    publish(app, id, done);
    changed(app, id);
}

/// Cada línea de la consola: cuenta jugadores y nombres.
pub fn observe_line(id: &str, line: &str) {
    let mut l = live().lock().unwrap();
    let Live { active, scans, .. } = &mut *l;
    let (Some(s), Some(scan)) = (active.get_mut(id), scans.get_mut(id)) else { return };
    match scan.feed(line) {
        Seen::Count(n) => s.note_count(n),
        Seen::Name(n) => s.note_player(&n),
        Seen::Nothing => {}
    }
}

// ---------- nube ----------

fn publish(app: &AppHandle, id: &str, s: Session) {
    let app = app.clone();
    let id = id.to_string();
    tauri::async_runtime::spawn(async move {
        let st = app.state::<AppState>();
        let Ok((store, _, _)) = st.cloud.control_access(&id) else { return };
        if let Ok(bytes) = serde_json::to_vec(&s) {
            let _ = store.put(&format!("{CLOUD_PREFIX}{}.json", s.id), bytes).await;
        }
    });
}

async fn fetch_remote(app: &AppHandle, id: &str, known: &[Session]) -> Res<Vec<Session>> {
    let st = app.state::<AppState>();
    let (store, _, _) = st.cloud.control_access(id)?;
    let mut objs = store.list(CLOUD_PREFIX).await.map_err(|e| e.to_string())?;
    objs.sort_by(|a, b| b.key.cmp(&a.key));
    let mut out = Vec::new();
    let mut fetched = 0;
    for o in objs {
        let sid = o.key.trim_start_matches(CLOUD_PREFIX).trim_end_matches(".json").to_string();
        // Las sesiones terminadas que ya conocemos no se vuelven a descargar.
        if known.iter().any(|k| k.id == sid && k.ended_at.is_some()) {
            continue;
        }
        if fetched >= MAX_CLOUD_FETCH {
            break;
        }
        fetched += 1;
        if let Ok(got) = store.get(&o.key, None).await {
            if let Ok(s) = serde_json::from_slice::<Session>(&got.bytes) {
                out.push(s);
            }
        }
    }
    Ok(out)
}

pub async fn view(app: &AppHandle, id: &str) -> Res<HistoryView> {
    let (local, active_ids): (Vec<Session>, HashMap<String, Session>) = {
        let _g = file_lock().lock().unwrap();
        (load_from(&path_for(id)), live().lock().unwrap().active.clone())
    };
    let mut cloud_error = None;
    let is_cloud = app.state::<AppState>().store.read(|c| c.instance(id).map(crate::cloud::manager::is_cloud).unwrap_or(false));
    let remote = if is_cloud {
        match fetch_remote(app, id, &local).await {
            Ok(r) => r,
            Err(e) => {
                cloud_error = Some(e);
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    let mut all = merge(local, remote);
    if let Some(a) = active_ids.get(id) {
        all = merge(vec![a.clone()], all);
    }
    let live_ids: Vec<String> = active_ids.values().map(|s| s.id.clone()).collect();
    let now = Utc::now();
    close_stale(&mut all, now, &live_ids);
    {
        let _g = file_lock().lock().unwrap();
        save_to(&path_for(id), &all);
    }
    Ok(summarize(all, now, active_ids.get(id).map(|s| s.id.clone()), cloud_error))
}

// ---------- bucle ----------

pub fn spawn_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(20)).await;
        loop {
            tick(&app).await;
            tokio::time::sleep(TICK).await;
        }
    });
}

async fn tick(app: &AppHandle) {
    let st = app.state::<AppState>();
    let (snap, push) = {
        let mut l = live().lock().unwrap();
        l.ticks += 1;
        let now = Utc::now();
        for s in l.active.values_mut() {
            s.last_seen = now;
        }
        (l.active.clone(), l.ticks.is_multiple_of(PUSH_EVERY_TICKS))
    };
    for (id, s) in snap {
        upsert(&id, &s);
        if push {
            publish(app, &id, s.clone());
        }
        // Si nadie ha pedido el recuento hace poco, se pide aquí (también sin apagado automático).
        if st.procs.status(&id) == ServerStatus::Running && st.procs.players(&id, Duration::from_secs(90)).is_none() {
            let cmd = st.store.read(|c| {
                c.instance(&id).ok().and_then(|i| st.registry.get(&i.provider).ok().and_then(|p| p.player_count_command()))
            });
            if let Some(cmd) = cmd {
                let _ = st.procs.send_command(&id, cmd).await;
            }
        }
        changed(app, &id);
    }
}

// ---------- comandos ----------

#[tauri::command]
pub async fn get_history(app: AppHandle, id: String) -> Res<HistoryView> {
    view(&app, &id).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(m: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(1_700_000_000 + m * 60, 0).unwrap()
    }
    fn sess(id: &str, start: i64, end: Option<i64>) -> Session {
        Session { id: id.into(), started_at: t(start), last_seen: t(end.unwrap_or(start)), ended_at: end.map(t), ..Default::default() }
    }

    #[test]
    fn reads_the_players_answer() {
        let mut sc = PlayerScan::default();
        assert_eq!(sc.feed("[22-12-26 10:00:00.000] Players connected (2):"), Seen::Count(2));
        assert_eq!(sc.feed("-Ana"), Seen::Name("Ana".into()));
        assert_eq!(sc.feed("-Beto"), Seen::Name("Beto".into()));
        // Pasada la lista, un guion suelto ya no cuenta.
        assert_eq!(sc.feed("-Cualquiera"), Seen::Nothing);
    }

    #[test]
    fn empty_list_and_other_lines_are_ignored() {
        let mut sc = PlayerScan::default();
        assert_eq!(sc.feed("Players connected (0):"), Seen::Count(0));
        assert_eq!(sc.feed("-algo"), Seen::Nothing);
        assert_eq!(sc.feed("LOG  : General  f:0, t:1> hola"), Seen::Nothing);
    }

    #[test]
    fn list_is_cut_by_a_non_name_line() {
        let mut sc = PlayerScan::default();
        sc.feed("Players connected (3):");
        sc.feed("-Ana");
        assert_eq!(sc.feed("otra cosa"), Seen::Nothing);
        assert_eq!(sc.feed("-Intruso"), Seen::Nothing);
    }

    #[test]
    fn reads_connection_lines() {
        let mut sc = PlayerScan::default();
        assert_eq!(
            sc.feed(r#"[22-12-26 10:00:00.000] 7656119 "Luis Perez" fully connected (1200,3400,0)."#),
            Seen::Name("Luis Perez".into())
        );
        assert_eq!(sc.feed("server fully connected"), Seen::Nothing);
    }

    #[test]
    fn reasons_are_classified() {
        assert_eq!(classify_reason("Nadie conectado durante 30 min", "PC-A"), (EndKind::Idle, None));
        assert_eq!(classify_reason("Marta pidió apagarlo", "PC-A"), (EndKind::Remote, Some("Marta".into())));
        assert_eq!(classify_reason("Apagado manual", "PC-A"), (EndKind::Manual, Some("PC-A".into())));
    }

    #[test]
    fn merge_prefers_ended_and_sorts_newest_first() {
        let open = sess("a", 0, None);
        let done = sess("a", 0, Some(30));
        let other = sess("b", 100, Some(120));
        let m = merge(vec![open], vec![other, done]);
        assert_eq!(m.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["b", "a"]);
        assert!(m[1].ended_at.is_some());
    }

    #[test]
    fn stale_open_sessions_are_closed_at_last_seen() {
        let mut v = vec![sess("a", 0, None), sess("b", 0, None)];
        v[0].last_seen = t(5);
        v[1].last_seen = t(25);
        close_stale(&mut v, t(30), &["b".to_string()]);
        assert_eq!(v[0].ended_at, Some(t(5)));
        assert_eq!(v[0].end_kind, Some(EndKind::Interrupted));
        assert!(v[1].ended_at.is_none(), "la sesión viva no se cierra");
    }

    #[test]
    fn summary_adds_time_and_counts_distinct_players() {
        let mut a = sess("a", 0, Some(60));
        a.players = vec!["Ana".into(), "Beto".into()];
        a.peak_players = 2;
        let mut b = sess("b", 100, Some(130));
        b.players = vec!["Ana".into(), "Cris".into()];
        b.peak_players = 3;
        let v = summarize(vec![a, b], t(200), None, None);
        assert_eq!(v.total_secs, 90 * 60);
        assert_eq!(v.count, 2);
        assert_eq!(v.peak_players, 3);
        assert_eq!(v.unique_players, 3);
    }

    #[test]
    fn open_session_counts_until_now() {
        let s = sess("a", 0, None);
        assert_eq!(s.secs(t(10)), 600);
    }
}
