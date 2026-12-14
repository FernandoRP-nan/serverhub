//! Decisión (pura) sobre si se puede arrancar un servidor compartido.

use super::lock::LockDecision;
use serde::Serialize;

#[derive(Debug, Clone)]
pub struct StartInputs {
    /// Syncthing responde y la carpeta existe en él.
    pub sync_ready: bool,
    /// Estado de la carpeta según Syncthing ("idle", "scanning", "syncing"...).
    pub folder_state: String,
    /// Elementos que faltan por descargar/borrar en local.
    pub need_items: u64,
    /// Completitud local (0..100) para el mensaje de progreso.
    pub local_percent: f64,
    pub peers_total: usize,
    pub peers_connected: usize,
    /// Existen ya los ficheros del servidor en local (el .ini).
    pub have_data: bool,
    pub lock: LockDecision,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StartEval {
    Go,
    /// Hay que esperar (sincronizando...).
    Wait { message: String },
    /// No se puede arrancar.
    Blocked { message: String },
    /// Se puede, pero el usuario debe confirmar los avisos.
    Confirm { messages: Vec<String> },
}

fn busy_state(s: &str) -> bool {
    matches!(s, "scanning" | "scan-waiting" | "sync-preparing" | "syncing" | "sync-waiting" | "cleaning" | "clean-waiting")
}

pub fn evaluate_start(i: &StartInputs) -> StartEval {
    if let LockDecision::HeldByOther { name, .. } = &i.lock {
        return StartEval::Blocked { message: format!("Lo tiene prendido {name}") };
    }
    if !i.sync_ready {
        return StartEval::Wait { message: "Iniciando la sincronización…".into() };
    }
    if !i.have_data {
        return if i.peers_connected > 0 {
            StartEval::Wait { message: "Recibiendo el mundo por primera vez…".into() }
        } else {
            StartEval::Blocked {
                message: "Aún no has recibido el mundo: espera a que un amigo que lo tenga esté conectado".into(),
            }
        };
    }
    if i.peers_connected > 0 && (i.need_items > 0 || busy_state(&i.folder_state)) {
        return StartEval::Wait { message: format!("Sincronizando… {:.0}%", i.local_percent.clamp(0.0, 100.0)) };
    }
    let mut messages = Vec::new();
    if let LockDecision::Stale { name, .. } = &i.lock {
        messages.push(format!(
            "Parece que {name} se desconectó sin apagar el servidor; si arrancas puedes perder su progreso no sincronizado."
        ));
    }
    if i.need_items > 0 {
        messages.push(format!(
            "Faltan {} archivos por recibir y no hay nadie conectado que los tenga: el mundo puede estar desactualizado.",
            i.need_items
        ));
    } else if i.peers_total > 0 && i.peers_connected == 0 {
        messages.push(
            "Ningún amigo está conectado: no se puede confirmar que tienes la última versión del mundo.".into(),
        );
    }
    if messages.is_empty() {
        StartEval::Go
    } else {
        StartEval::Confirm { messages }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn base() -> StartInputs {
        StartInputs {
            sync_ready: true,
            folder_state: "idle".into(),
            need_items: 0,
            local_percent: 100.0,
            peers_total: 2,
            peers_connected: 1,
            have_data: true,
            lock: LockDecision::Free,
        }
    }

    #[test]
    fn go_when_synced() {
        assert_eq!(evaluate_start(&base()), StartEval::Go);
        let mut i = base();
        i.lock = LockDecision::Ours;
        assert_eq!(evaluate_start(&i), StartEval::Go);
        // sin amigos en el grupo (recién creado) no hay nada que avisar
        let mut i = base();
        i.peers_total = 0;
        i.peers_connected = 0;
        assert_eq!(evaluate_start(&i), StartEval::Go);
    }

    #[test]
    fn blocked_by_fresh_holder() {
        let mut i = base();
        i.lock = LockDecision::HeldByOther { name: "Ana".into(), since: Utc::now() };
        assert_eq!(evaluate_start(&i), StartEval::Blocked { message: "Lo tiene prendido Ana".into() });
    }

    #[test]
    fn waits_while_syncing() {
        let mut i = base();
        i.need_items = 5;
        i.local_percent = 41.6;
        assert_eq!(evaluate_start(&i), StartEval::Wait { message: "Sincronizando… 42%".into() });
        let mut i = base();
        i.folder_state = "scanning".into();
        assert!(matches!(evaluate_start(&i), StartEval::Wait { .. }));
        let mut i = base();
        i.sync_ready = false;
        assert!(matches!(evaluate_start(&i), StartEval::Wait { .. }));
    }

    #[test]
    fn confirms_on_stale_or_no_peers() {
        let mut i = base();
        i.lock = LockDecision::Stale { name: "Ana".into(), last_seen: Utc::now() };
        match evaluate_start(&i) {
            StartEval::Confirm { messages } => assert!(messages[0].contains("Ana")),
            o => panic!("{o:?}"),
        }
        let mut i = base();
        i.peers_connected = 0;
        match evaluate_start(&i) {
            StartEval::Confirm { messages } => assert!(messages[0].contains("Ningún amigo")),
            o => panic!("{o:?}"),
        }
        let mut i = base();
        i.peers_connected = 0;
        i.need_items = 3;
        assert!(matches!(evaluate_start(&i), StartEval::Confirm { .. }));
    }

    #[test]
    fn first_join_without_data() {
        let mut i = base();
        i.have_data = false;
        assert!(matches!(evaluate_start(&i), StartEval::Wait { .. }));
        i.peers_connected = 0;
        assert!(matches!(evaluate_start(&i), StartEval::Blocked { .. }));
    }
}
