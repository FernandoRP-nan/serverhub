//! Reinicio automático: si el servidor se cae estando en marcha, vuelve a iniciarse con un límite de intentos.
//!
//! - Solo se reinicia una caída de un servidor que ya había llegado a estar listo (un fallo al arrancar
//!   suele ser de configuración y repetirlo no lo arregla).
//! - Las paradas pedidas (manual, apagado programado, cerrar la app) nunca se reinician.
//! - Espera 15 s, 30 s, 60 s… entre intentos y deja que termine la copia de seguridad de la caída.
//! - El contador se reinicia cuando el servidor aguanta 10 minutos encendido, o si lo inicias tú.

use crate::commands::AppState;
use crate::process::ServerStatus;
use crate::safety::{self, RestartPolicy};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

const TICK: Duration = Duration::from_secs(3);
const STABLE: Duration = Duration::from_secs(600);
const BASE_DELAY: Duration = Duration::from_secs(15);
const MAX_DELAY: Duration = Duration::from_secs(120);

/// Espera antes del intento número `attempt` (0 = el primero).
pub fn delay_for(attempt: u32) -> Duration {
    (BASE_DELAY * 2u32.saturating_pow(attempt.min(6))).min(MAX_DELAY)
}

/// Qué hacer al detectar una caída.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Restart { attempt: u32, delay: Duration },
    GiveUp,
    Skip,
}

pub fn decide(policy: &RestartPolicy, used: u32, reached_running: bool) -> Decision {
    if !policy.enabled || !reached_running {
        Decision::Skip
    } else if used >= policy.max_attempts {
        Decision::GiveUp
    } else {
        Decision::Restart { attempt: used + 1, delay: delay_for(used) }
    }
}

#[derive(Default)]
struct State {
    status: Option<ServerStatus>,
    used: u32,
    running_since: Option<Instant>,
    pending: Option<(Instant, u32)>,
    /// Hemos pedido nosotros el inicio y aún no se ha visto.
    expecting: bool,
    last_event: Option<String>,
    gave_up: bool,
}

fn states() -> &'static Mutex<HashMap<String, State>> {
    static S: OnceLock<Mutex<HashMap<String, State>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestartView {
    pub policy: RestartPolicy,
    /// Intentos usados desde la última vez que el servidor aguantó encendido.
    pub used: u32,
    /// Segundos hasta el próximo reinicio, si hay uno programado.
    pub pending_secs: Option<u64>,
    pub gave_up: bool,
    pub last_event: Option<String>,
}

#[tauri::command]
pub fn get_restart(id: String) -> RestartView {
    let g = states().lock().unwrap();
    let s = g.get(&id);
    RestartView {
        policy: safety::get(&id).restart,
        used: s.map(|s| s.used).unwrap_or(0),
        pending_secs: s.and_then(|s| s.pending).map(|(t, _)| t.saturating_duration_since(Instant::now()).as_secs()),
        gave_up: s.map(|s| s.gave_up).unwrap_or(false),
        last_event: s.and_then(|s| s.last_event.clone()),
    }
}

#[tauri::command]
pub fn set_restart_policy(s: tauri::State<'_, AppState>, id: String, policy: RestartPolicy) -> Result<(), String> {
    s.store.read(|c| c.instance(&id).map(|_| ()))?;
    let policy = policy.sanitized();
    safety::update(&id, |p| p.restart = policy.clone())?;
    if !policy.enabled {
        if let Some(st) = states().lock().unwrap().get_mut(&id) {
            st.pending = None;
        }
    }
    Ok(())
}

#[tauri::command]
pub fn cancel_restart(id: String) {
    if let Some(st) = states().lock().unwrap().get_mut(&id) {
        st.pending = None;
        st.last_event = Some("Reinicio automático cancelado".into());
    }
}

pub fn spawn_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            tick(&app).await;
            tokio::time::sleep(TICK).await;
        }
    });
}

async fn tick(app: &AppHandle) {
    let st = app.state::<AppState>();
    let ids: Vec<String> = st.store.read(|c| c.instances.iter().map(|i| i.id.clone()).collect());
    for id in ids {
        let status = st.procs.status(&id);
        let reached = st.procs.reached_running(&id);
        let policy = safety::get(&id).restart;
        let go = {
            let mut g = states().lock().unwrap();
            let s = g.entry(id.clone()).or_default();
            let prev = s.status.replace(status);
            observe(&id, s, prev, status, reached, &policy, &st)
        };
        if let Some(attempt) = go {
            restart(app, &id, attempt).await;
        }
    }
}

/// Actualiza el estado con lo observado; devuelve Some(intento) si hay que reiniciar ya.
fn observe(id: &str, s: &mut State, prev: Option<ServerStatus>, status: ServerStatus, reached: bool, policy: &RestartPolicy, st: &AppState) -> Option<u32> {
    match status {
        ServerStatus::Running => {
            let since = *s.running_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= STABLE && s.used > 0 {
                s.used = 0;
                s.gave_up = false;
            }
        }
        _ => s.running_since = None,
    }
    if status != ServerStatus::Stopped && status != ServerStatus::Crashed && status != ServerStatus::UpdateFailed {
        // Inicio nuevo: si no lo pedimos nosotros, lo inició una persona y se empieza de cero.
        if !s.expecting && prev.is_some_and(|p| !p.is_active()) {
            s.used = 0;
            s.gave_up = false;
        }
        s.expecting = false;
        s.pending = None;
        return None;
    }
    if status == ServerStatus::Crashed && prev.is_some_and(|p| p.is_active()) {
        match decide(policy, s.used, reached) {
            Decision::Restart { attempt, delay } => {
                s.pending = Some((Instant::now() + delay, attempt));
                s.last_event = Some(format!("Se cayó: reinicio automático {attempt} de {} en {} s", policy.max_attempts, delay.as_secs()));
                st.procs.log(id, &format!("[ServerHub] El servidor se cayó. Reinicio automático {attempt} de {} en {} s.", policy.max_attempts, delay.as_secs()));
            }
            Decision::GiveUp => {
                s.gave_up = true;
                s.last_event = Some(format!("Se cayó otra vez: se agotaron los {} intentos de reinicio", policy.max_attempts));
                st.procs.log(id, &format!("[ServerHub] Se agotaron los {} reinicios automáticos. Revisa el error y vuelve a iniciarlo a mano.", policy.max_attempts));
            }
            Decision::Skip => {}
        }
    }
    let (at, attempt) = s.pending?;
    if status != ServerStatus::Crashed || !policy.enabled {
        s.pending = None;
        return None;
    }
    if Instant::now() >= at && !crate::backup::is_busy(id) {
        s.pending = None;
        s.expecting = true;
        s.used = attempt;
        return Some(attempt);
    }
    None
}

async fn restart(app: &AppHandle, id: &str, attempt: u32) {
    let st = app.state::<AppState>();
    st.procs.log(id, &format!("[ServerHub] Reiniciando el servidor (intento {attempt})..."));
    let res = crate::commands::start_instance(app.clone(), app.state::<AppState>(), id.to_string(), Some(true)).await;
    let msg = match res {
        Ok(crate::commands::StartOutcome::Started) => return,
        Ok(_) => "no se pudo reiniciar: hace falta que lo confirmes tú".to_string(),
        Err(e) => format!("no se pudo reiniciar: {e}"),
    };
    if let Some(s) = states().lock().unwrap().get_mut(id) {
        s.expecting = false;
        s.last_event = Some(format!("Reinicio automático: {msg}"));
    }
    st.procs.log(id, &format!("[ServerHub] Reinicio automático: {msg}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pol(max: u32) -> RestartPolicy {
        RestartPolicy { enabled: true, max_attempts: max }
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(delay_for(0), Duration::from_secs(15));
        assert_eq!(delay_for(1), Duration::from_secs(30));
        assert_eq!(delay_for(2), Duration::from_secs(60));
        assert_eq!(delay_for(3), MAX_DELAY);
        assert_eq!(delay_for(40), MAX_DELAY);
    }

    #[test]
    fn decisions() {
        assert_eq!(decide(&pol(3), 0, true), Decision::Restart { attempt: 1, delay: Duration::from_secs(15) });
        assert_eq!(decide(&pol(3), 2, true), Decision::Restart { attempt: 3, delay: Duration::from_secs(60) });
        assert_eq!(decide(&pol(3), 3, true), Decision::GiveUp);
        assert_eq!(decide(&pol(3), 0, false), Decision::Skip, "fallo al arrancar: no se repite");
        assert_eq!(decide(&RestartPolicy { enabled: false, max_attempts: 3 }, 0, true), Decision::Skip);
    }
}
