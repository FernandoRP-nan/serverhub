//! Botones rápidos (guardar, hora, clima) y tareas programadas (anuncios y comandos cada cierto tiempo
//! o a una hora fija). Las tareas se guardan por servidor en esta PC y solo corren mientras el servidor
//! está encendido aquí.

use crate::commands::AppState;
use crate::process::ServerStatus;
use crate::util::serverhub_root;
use chrono::{Local, NaiveDate, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Manager, State};

type Res<T> = Result<T, String>;

const MAX_TASKS: usize = 40;
const MAX_TEXT: usize = 200;
const TICK: Duration = Duration::from_secs(15);

// ---------- botones rápidos por juego ----------

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Quick {
    pub id: &'static str,
    pub label: &'static str,
    pub command: &'static str,
}

const fn q(id: &'static str, label: &'static str, command: &'static str) -> Quick {
    Quick { id, label, command }
}

pub fn quick_actions(game: &str) -> Vec<Quick> {
    match game {
        "minecraft" => vec![
            q("save", "Guardar el mundo", "save-all"),
            q("day", "Hacer de día", "time set day"),
            q("noon", "Mediodía", "time set noon"),
            q("night", "Hacer de noche", "time set night"),
            q("clear", "Clima despejado", "weather clear"),
            q("rain", "Lluvia", "weather rain"),
            q("thunder", "Tormenta", "weather thunder"),
        ],
        "bedrock" => vec![
            q("day", "Hacer de día", "time set day"),
            q("noon", "Mediodía", "time set noon"),
            q("night", "Hacer de noche", "time set night"),
            q("clear", "Clima despejado", "weather clear"),
            q("rain", "Lluvia", "weather rain"),
            q("thunder", "Tormenta", "weather thunder"),
        ],
        "terraria" => vec![
            q("save", "Guardar el mundo", "save"),
            q("dawn", "Amanecer", "dawn"),
            q("noon", "Mediodía", "noon"),
            q("dusk", "Atardecer", "dusk"),
            q("midnight", "Medianoche", "midnight"),
        ],
        "zomboid" => vec![
            q("save", "Guardar el mundo", "save"),
            q("rain", "Empezar a llover", "startrain"),
            q("stoprain", "Parar la lluvia", "stoprain"),
            q("chopper", "Helicóptero", "chopper"),
        ],
        _ => vec![],
    }
}

pub fn quick_command(game: &str, id: &str) -> Res<&'static str> {
    quick_actions(game).into_iter().find(|x| x.id == id).map(|x| x.command).ok_or_else(|| "Este juego no tiene esa acción.".to_string())
}

// ---------- tareas ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// `announce` (mensaje a todos), `quick` (un botón rápido) o `command` (comando de consola).
    pub kind: String,
    /// El mensaje, el id del botón rápido o el comando, según `kind`.
    pub text: String,
    /// `every` (cada N minutos) o `daily` (cada día a una hora).
    pub mode: String,
    #[serde(default = "ten")]
    pub every_min: u32,
    /// «HH:MM» (hora de esta PC) cuando `mode` es `daily`.
    #[serde(default = "midnight_text")]
    pub at: String,
}

fn yes() -> bool {
    true
}
fn ten() -> u32 {
    10
}
fn midnight_text() -> String {
    "00:00".into()
}

fn one_line(s: &str) -> String {
    let t: String = s.chars().filter(|c| !c.is_control()).collect();
    t.trim().chars().take(MAX_TEXT).collect()
}

pub fn parse_hhmm(s: &str) -> Option<NaiveTime> {
    let (h, m) = s.trim().split_once(':')?;
    NaiveTime::from_hms_opt(h.parse().ok()?, m.parse().ok()?, 0)
}

impl Task {
    /// Deja la tarea en un estado válido o explica qué falta.
    fn sanitized(mut self, game: &str) -> Res<Task> {
        self.name = one_line(&self.name).chars().take(60).collect();
        self.text = one_line(&self.text);
        if self.id.trim().is_empty() {
            self.id = uuid::Uuid::new_v4().to_string();
        }
        if !matches!(self.kind.as_str(), "announce" | "quick" | "command") {
            return Err("Tipo de tarea no válido.".into());
        }
        if !matches!(self.mode.as_str(), "every" | "daily") {
            return Err("Frecuencia no válida.".into());
        }
        if self.text.is_empty() {
            return Err(match self.kind.as_str() {
                "announce" => "Escribe el mensaje del anuncio.",
                "quick" => "Elige la acción.",
                _ => "Escribe el comando.",
            }
            .into());
        }
        if self.kind == "quick" {
            quick_command(game, &self.text)?;
        }
        if self.name.is_empty() {
            self.name = match self.kind.as_str() {
                "announce" => "Anuncio".into(),
                "quick" => quick_actions(game).iter().find(|x| x.id == self.text).map(|x| x.label.to_string()).unwrap_or_else(|| "Acción".into()),
                _ => "Comando".into(),
            };
        }
        self.every_min = self.every_min.clamp(1, 1440);
        match parse_hhmm(&self.at) {
            Some(t) => self.at = format!("{:02}:{:02}", t.hour(), t.minute()),
            None => self.at = "00:00".into(),
        }
        Ok(self)
    }
}

/// El comando de consola de una tarea.
pub fn resolve(game: &str, t: &Task, broadcast: Option<String>) -> Res<String> {
    match t.kind.as_str() {
        "announce" => broadcast.ok_or_else(|| "Este juego no permite anuncios.".to_string()),
        "quick" => quick_command(game, &t.text).map(|c| c.to_string()),
        "command" => {
            let c = one_line(&t.text);
            let c = c.trim_start_matches('/').trim().to_string();
            if c.is_empty() { Err("Comando vacío.".into()) } else { Ok(c) }
        }
        _ => Err("Tipo de tarea no válido.".into()),
    }
}

// ---------- almacenamiento ----------

fn path_for(id: &str) -> PathBuf {
    let safe: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    serverhub_root().join("schedules").join(format!("{safe}.json"))
}

fn file_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

pub fn load(id: &str) -> Vec<Task> {
    let _g = file_lock().lock().unwrap();
    std::fs::read(path_for(id)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(id: &str, tasks: &[Task]) -> Res<()> {
    let _g = file_lock().lock().unwrap();
    let p = path_for(id);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(tasks).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

// ---------- cuándo toca ----------

#[derive(Debug, Default)]
pub struct Fire {
    started: bool,
    /// Segundos (reloj monótono) de la próxima ejecución, para «cada N minutos».
    next: u64,
    /// Último día en que ya se atendió la hora fija.
    day: Option<NaiveDate>,
}

/// ¿Toca ejecutar la tarea ahora? `mono` son segundos de un reloj monótono; `today`/`time`, la hora local.
pub fn due(t: &Task, f: &mut Fire, mono: u64, today: NaiveDate, time: NaiveTime) -> bool {
    match t.mode.as_str() {
        "every" => {
            let step = t.every_min.max(1) as u64 * 60;
            if !f.started {
                f.started = true;
                f.next = mono + step;
                return false;
            }
            if mono >= f.next {
                f.next = mono + step;
                return true;
            }
            false
        }
        "daily" => {
            let Some(at) = parse_hhmm(&t.at) else { return false };
            if !f.started {
                f.started = true;
                // Si el servidor se enciende después de la hora, hoy ya no se ejecuta.
                if time >= at {
                    f.day = Some(today);
                }
                return false;
            }
            if f.day != Some(today) && time >= at {
                f.day = Some(today);
                return true;
            }
            false
        }
        _ => false,
    }
}

fn fires() -> &'static Mutex<HashMap<(String, String), Fire>> {
    static F: OnceLock<Mutex<HashMap<(String, String), Fire>>> = OnceLock::new();
    F.get_or_init(|| Mutex::new(HashMap::new()))
}

fn mono_secs() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs()
}

async fn run_task(app: &AppHandle, inst_id: &str, game: &str, t: &Task) -> Res<()> {
    let s = app.state::<AppState>();
    let broadcast = s.registry.get(game).ok().and_then(|p| p.broadcast_command(&t.text));
    let cmd = resolve(game, t, broadcast)?;
    let procs = s.procs.clone();
    procs.log(inst_id, &format!("[ServerHub] Tarea programada «{}».", t.name));
    procs.send_command(inst_id, &cmd).await
}

async fn tick(app: &AppHandle) {
    let s = app.state::<AppState>();
    let running: Vec<(String, String)> = s.store.read(|c| {
        c.instances
            .iter()
            .filter(|i| s.procs.status(&i.id) == ServerStatus::Running)
            .map(|i| (i.id.clone(), i.provider.clone()))
            .collect()
    });
    // Al detenerse un servidor se olvidan sus relojes: la próxima vez empiezan de cero.
    fires().lock().unwrap().retain(|(inst, _), _| running.iter().any(|(id, _)| id == inst));
    let now = Local::now();
    let mono = mono_secs();
    for (id, game) in running {
        let tasks = load(&id);
        let mut to_run = Vec::new();
        {
            let mut g = fires().lock().unwrap();
            g.retain(|(inst, tid), _| inst != &id || tasks.iter().any(|t| &t.id == tid && t.enabled));
            for t in tasks.iter().filter(|t| t.enabled) {
                let f = g.entry((id.clone(), t.id.clone())).or_default();
                if due(t, f, mono, now.date_naive(), now.time()) {
                    to_run.push(t.clone());
                }
            }
        }
        for t in to_run {
            if let Err(e) = run_task(app, &id, &game, &t).await {
                s.procs.log(&id, &format!("[ServerHub] La tarea programada «{}» falló: {e}", t.name));
            }
        }
    }
}

pub fn spawn_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(TICK).await;
            tick(&app).await;
        }
    });
}

// ---------- comandos para la interfaz ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleView {
    pub game: String,
    pub running: bool,
    pub quick: Vec<Quick>,
    pub can_announce: bool,
    pub tasks: Vec<Task>,
}

fn game_of(s: &AppState, id: &str) -> Res<String> {
    s.store.read(|c| c.instance(id).map(|i| i.provider.clone()))
}

#[tauri::command]
pub fn get_schedule(s: State<'_, AppState>, id: String) -> Res<ScheduleView> {
    let game = game_of(&s, &id)?;
    Ok(ScheduleView {
        running: s.procs.status(&id) == ServerStatus::Running,
        quick: quick_actions(&game),
        can_announce: s.registry.get(&game)?.broadcast_command("x").is_some(),
        tasks: load(&id),
        game,
    })
}

#[tauri::command]
pub fn set_schedule(s: State<'_, AppState>, id: String, tasks: Vec<Task>) -> Res<Vec<Task>> {
    let game = game_of(&s, &id)?;
    if tasks.len() > MAX_TASKS {
        return Err(format!("Hay un máximo de {MAX_TASKS} tareas por servidor."));
    }
    let clean = tasks.into_iter().map(|t| t.sanitized(&game)).collect::<Res<Vec<_>>>()?;
    save(&id, &clean)?;
    // Lo editado empieza de cero: se olvidan sus relojes.
    fires().lock().unwrap().retain(|(inst, _), _| inst != &id);
    Ok(clean)
}

async fn send(s: &AppState, id: &str, cmd: &str) -> Res<()> {
    if s.procs.status(id) != ServerStatus::Running {
        return Err("Enciende el servidor primero.".into());
    }
    let procs = s.procs.clone();
    procs.send_command(id, cmd).await
}

#[tauri::command]
pub async fn run_quick(s: State<'_, AppState>, id: String, quick: String) -> Res<()> {
    let game = game_of(&s, &id)?;
    let cmd = quick_command(&game, &quick)?;
    send(&s, &id, cmd).await
}

#[tauri::command]
pub async fn send_announcement(s: State<'_, AppState>, id: String, text: String) -> Res<()> {
    let game = game_of(&s, &id)?;
    let text = one_line(&text);
    if text.is_empty() {
        return Err("Escribe el mensaje.".into());
    }
    let cmd = s.registry.get(&game)?.broadcast_command(&text).ok_or("Este juego no permite anuncios.")?;
    send(&s, &id, &cmd).await
}

#[tauri::command]
pub async fn run_task_now(s: State<'_, AppState>, id: String, task_id: String) -> Res<()> {
    let game = game_of(&s, &id)?;
    let t = load(&id).into_iter().find(|t| t.id == task_id).ok_or("La tarea ya no existe.")?;
    let broadcast = s.registry.get(&game)?.broadcast_command(&t.text);
    let cmd = resolve(&game, &t, broadcast)?;
    send(&s, &id, &cmd).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(kind: &str, text: &str, mode: &str) -> Task {
        Task { id: "t".into(), name: "n".into(), enabled: true, kind: kind.into(), text: text.into(), mode: mode.into(), every_min: 10, at: "08:30".into() }
    }
    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
    }
    fn hm(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn interval_waits_a_full_period_then_repeats() {
        let t = task("announce", "hola", "every");
        let mut f = Fire::default();
        assert!(!due(&t, &mut f, 1000, day(1), hm(9, 0)));
        assert!(!due(&t, &mut f, 1000 + 599, day(1), hm(9, 0)));
        assert!(due(&t, &mut f, 1000 + 600, day(1), hm(9, 0)));
        assert!(!due(&t, &mut f, 1000 + 601, day(1), hm(9, 0)));
        assert!(due(&t, &mut f, 1000 + 1200, day(1), hm(9, 0)));
    }

    #[test]
    fn daily_runs_once_a_day_and_skips_a_late_start() {
        let t = task("quick", "save", "daily");
        let mut f = Fire::default();
        assert!(!due(&t, &mut f, 0, day(1), hm(8, 0)));
        assert!(!due(&t, &mut f, 15, day(1), hm(8, 29)));
        assert!(due(&t, &mut f, 30, day(1), hm(8, 30)));
        assert!(!due(&t, &mut f, 45, day(1), hm(8, 31)));
        assert!(due(&t, &mut f, 60, day(2), hm(8, 30)));

        // Se enciende después de la hora: hoy no corre, mañana sí.
        let mut g = Fire::default();
        assert!(!due(&t, &mut g, 0, day(1), hm(12, 0)));
        assert!(!due(&t, &mut g, 15, day(1), hm(12, 1)));
        assert!(due(&t, &mut g, 30, day(2), hm(8, 30)));
    }

    #[test]
    fn validates_tasks() {
        assert!(task("announce", "  ", "every").sanitized("minecraft").is_err());
        assert!(task("quick", "inexistente", "every").sanitized("minecraft").is_err());
        assert!(task("quick", "save", "every").sanitized("bedrock").is_err());
        assert!(task("raro", "x", "every").sanitized("minecraft").is_err());
        assert!(task("announce", "x", "a veces").sanitized("minecraft").is_err());
        let mut t = task("command", "/say hola\nop Beto", "every");
        t.every_min = 99999;
        t.at = "25:99".into();
        t.name = "".into();
        let t = t.sanitized("minecraft").unwrap();
        assert_eq!(t.text, "/say holaop Beto");
        assert_eq!((t.every_min, t.at.as_str(), t.name.as_str()), (1440, "00:00", "Comando"));
        let mut n = task("announce", "x", "daily");
        n.id = "".into();
        n.at = "7:05".into();
        let n = n.sanitized("terraria").unwrap();
        assert!(!n.id.is_empty());
        assert_eq!(n.at, "07:05");
    }

    #[test]
    fn resolves_commands() {
        let bc = Some("say Hola".to_string());
        assert_eq!(resolve("minecraft", &task("announce", "Hola", "every"), bc).unwrap(), "say Hola");
        assert!(resolve("minecraft", &task("announce", "Hola", "every"), None).is_err());
        assert_eq!(resolve("minecraft", &task("quick", "day", "every"), None).unwrap(), "time set day");
        assert_eq!(resolve("minecraft", &task("command", "/weather clear", "every"), None).unwrap(), "weather clear");
        assert_eq!(resolve("zomboid", &task("quick", "save", "every"), None).unwrap(), "save");
    }

    #[test]
    fn every_game_has_a_save_or_time_button() {
        for g in ["minecraft", "bedrock", "terraria", "zomboid"] {
            assert!(!quick_actions(g).is_empty(), "{g}");
        }
        assert!(quick_actions("otro").is_empty());
    }
}
