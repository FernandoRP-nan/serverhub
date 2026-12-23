//! Rendimiento de cada servidor en marcha: CPU, RAM y jugadores cada pocos segundos (última hora),
//! y una alerta cuando el equipo va justo (CPU o RAM al límite de forma sostenida).

use crate::commands::AppState;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tauri::{AppHandle, Emitter, Manager};

pub const TICK: Duration = Duration::from_secs(5);
/// Muestras que se conservan por servidor (1 hora a una muestra cada 5 s).
pub const KEEP: usize = 720;
/// Umbral de CPU (% del equipo) y de RAM (% de la RAM del equipo).
pub const CPU_LIMIT: f32 = 90.0;
pub const RAM_LIMIT: f32 = 92.0;
/// Muestras seguidas por encima del umbral para avisar (60 s) y por debajo para dar por resuelto (30 s).
pub const RAISE_AFTER: u32 = 12;
pub const CLEAR_AFTER: u32 = 6;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    /// Milisegundos desde 1970.
    pub t: i64,
    /// CPU del servidor (con sus procesos hijos) como % de todo el equipo.
    pub cpu: f32,
    /// RAM del servidor en MB.
    pub ram_mb: u32,
    /// Jugadores conectados, si se sabe.
    pub players: Option<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    /// "cpu" | "ram"
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MetricsView {
    pub samples: Vec<Sample>,
    pub alert: Option<Alert>,
    /// RAM total del equipo en MB.
    pub total_ram_mb: u32,
    pub cpu_threads: u32,
    pub interval_secs: u32,
}

/// Cuenta rachas por encima/por debajo de un umbral (con histéresis) para una sola señal.
#[derive(Debug, Default, Clone)]
pub struct Streak {
    over: u32,
    under: u32,
    pub active: bool,
}

impl Streak {
    /// Devuelve `Some(true)` al activarse, `Some(false)` al resolverse, `None` si no cambia.
    pub fn observe(&mut self, is_over: bool) -> Option<bool> {
        if is_over {
            self.over += 1;
            self.under = 0;
            if !self.active && self.over >= RAISE_AFTER {
                self.active = true;
                return Some(true);
            }
        } else {
            self.under += 1;
            self.over = 0;
            if self.active && self.under >= CLEAR_AFTER {
                self.active = false;
                return Some(false);
            }
        }
        None
    }
}

#[derive(Default)]
struct Series {
    samples: VecDeque<Sample>,
    cpu: Streak,
    ram: Streak,
}

fn store() -> &'static Mutex<HashMap<String, Series>> {
    static S: OnceLock<Mutex<HashMap<String, Series>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

/// PIDs de `root` y de todos sus descendientes.
pub fn tree_pids(root: u32, parents: &[(u32, Option<u32>)]) -> HashSet<u32> {
    let mut set = HashSet::from([root]);
    loop {
        let before = set.len();
        for (pid, parent) in parents {
            if let Some(p) = parent {
                if set.contains(p) {
                    set.insert(*pid);
                }
            }
        }
        if set.len() == before {
            return set;
        }
    }
}

fn alert_message(kind: &str) -> &'static str {
    if kind == "cpu" {
        "El procesador está al límite: el servidor puede ir con lag. Cierra otros programas o baja la distancia de visión."
    } else {
        "La memoria del equipo está casi llena: el servidor puede ir lento o cerrarse. Cierra otros programas o baja la RAM del servidor."
    }
}

pub fn get(id: &str) -> MetricsView {
    let g = store().lock().unwrap();
    let s = g.get(id);
    let total = crate::memory::total_bytes();
    MetricsView {
        samples: s.map(|s| s.samples.iter().cloned().collect()).unwrap_or_default(),
        alert: s.and_then(|s| {
            let kind = if s.cpu.active { "cpu" } else if s.ram.active { "ram" } else { return None };
            Some(Alert { kind: kind.into(), message: alert_message(kind).into() })
        }),
        total_ram_mb: (total / (1024 * 1024)) as u32,
        cpu_threads: std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1),
        interval_secs: TICK.as_secs() as u32,
    }
}

#[tauri::command]
pub fn get_metrics(id: String) -> MetricsView {
    get(&id)
}

pub fn spawn_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut sys = System::new();
        loop {
            tokio::time::sleep(TICK).await;
            tick(&app, &mut sys);
        }
    });
}

fn tick(app: &AppHandle, sys: &mut System) {
    let st = app.state::<AppState>();
    let active = st.procs.active_ids();
    {
        // Lo que ya no corre se olvida.
        let mut g = store().lock().unwrap();
        g.retain(|k, _| active.contains(k));
    }
    if active.is_empty() {
        return;
    }
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu().with_memory());
    sys.refresh_memory();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f32;
    let total = sys.total_memory().max(1);
    let used_pct = sys.used_memory() as f32 * 100.0 / total as f32;
    let parents: Vec<(u32, Option<u32>)> = sys.processes().iter().map(|(p, pr)| (p.as_u32(), pr.parent().map(|x| x.as_u32()))).collect();

    for id in active {
        let Some(pid) = st.procs.pid(&id) else { continue };
        let tree = tree_pids(pid as u32, &parents);
        let (mut cpu, mut mem) = (0f32, 0u64);
        for p in &tree {
            if let Some(pr) = sys.process(Pid::from_u32(*p)) {
                cpu += pr.cpu_usage();
                mem += pr.memory();
            }
        }
        let sample = Sample {
            t: chrono::Utc::now().timestamp_millis(),
            cpu: (cpu / threads).clamp(0.0, 100.0),
            ram_mb: (mem / (1024 * 1024)) as u32,
            players: st.procs.players(&id, Duration::from_secs(120)),
        };
        let (cpu_ev, ram_ev) = {
            let mut g = store().lock().unwrap();
            let s = g.entry(id.clone()).or_default();
            s.samples.push_back(sample.clone());
            while s.samples.len() > KEEP {
                s.samples.pop_front();
            }
            (s.cpu.observe(sample.cpu >= CPU_LIMIT), s.ram.observe(used_pct >= RAM_LIMIT))
        };
        for (kind, ev) in [("cpu", cpu_ev), ("ram", ram_ev)] {
            if let Some(raised) = ev {
                if raised {
                    notify(app, &id, kind);
                }
                let _ = app.emit("metrics-alert", &id);
            }
        }
    }
}

fn notify(app: &AppHandle, id: &str, kind: &str) {
    use tauri_plugin_notification::NotificationExt;
    let name = app
        .state::<AppState>()
        .store
        .read(|c| c.instance(id).map(|i| i.name.clone()).unwrap_or_default());
    let _ = app
        .notification()
        .builder()
        .title(format!("{name}: el servidor va lento"))
        .body(alert_message(kind))
        .show();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streak_raises_after_sustained_and_clears_with_hysteresis() {
        let mut s = Streak::default();
        for _ in 0..RAISE_AFTER - 1 {
            assert_eq!(s.observe(true), None);
        }
        assert_eq!(s.observe(true), Some(true));
        assert_eq!(s.observe(true), None);
        // Un valor bajo suelto no la quita.
        assert_eq!(s.observe(false), None);
        assert_eq!(s.observe(true), None);
        for _ in 0..CLEAR_AFTER - 1 {
            assert_eq!(s.observe(false), None);
        }
        assert_eq!(s.observe(false), Some(false));
    }

    #[test]
    fn short_spike_does_not_alert() {
        let mut s = Streak::default();
        for _ in 0..5 {
            s.observe(true);
        }
        s.observe(false);
        for _ in 0..RAISE_AFTER - 1 {
            assert_eq!(s.observe(true), None);
        }
    }

    #[test]
    fn tree_includes_descendants_only() {
        let procs = [(1, None), (10, Some(1)), (11, Some(10)), (12, Some(11)), (20, Some(1)), (30, None)];
        let t = tree_pids(10, &procs);
        assert_eq!(t, HashSet::from([10, 11, 12]));
    }
}
