//! UPnP desde la propia app (igd-next): abre los puertos UDP del servidor en el router mientras corre,
//! y detecta CGNAT comparando la IP externa del router con la IP pública que ve Internet.

use crate::commands::AppState;
use crate::process::ServerStatus;
use igd_next::aio::tokio::{search_gateway, Tokio};
use igd_next::aio::Gateway;
use igd_next::{PortMappingProtocol, SearchOptions};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};

const LEASE_SECS: u32 = 3600;
const RENEW_EVERY_SECS: u32 = 30 * 60;
const DISCOVER_TIMEOUT: Duration = Duration::from_secs(3);
const ADD_PORT_TIMEOUT: Duration = Duration::from_secs(5);
const EXT_IP_TIMEOUT: Duration = Duration::from_secs(5);
const PUBLIC_IP_TIMEOUT: Duration = Duration::from_secs(6);
const REMOVE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpnpState {
    /// "checking" | "ok" | "failed" | "unavailable"
    pub status: String,
    pub gateway_external_ip: Option<String>,
    pub public_ip: Option<String>,
    pub cgnat_suspected: bool,
    pub error: Option<String>,
    /// "allowed" | "blocked" | "unknown" (`None` = aún sin comprobar)
    pub firewall: Option<String>,
}

static STATE: Mutex<Option<HashMap<String, UpnpState>>> = Mutex::new(None);
static SESSIONS: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static RECHECK: Mutex<Option<HashSet<String>>> = Mutex::new(None);

pub fn get(id: &str) -> Option<UpnpState> {
    STATE.lock().unwrap().as_ref().and_then(|m| m.get(id).cloned())
}
fn set(id: &str, st: Option<UpnpState>) {
    let mut g = STATE.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    match st {
        Some(s) => {
            m.insert(id.to_string(), s);
        }
        None => {
            m.remove(id);
        }
    }
}
fn modify(id: &str, f: impl FnOnce(&mut UpnpState)) {
    let mut g = STATE.lock().unwrap();
    f(g.get_or_insert_with(HashMap::new).entry(id.to_string()).or_default());
}

/// Estado inicial al empezar a comprobar (conserva lo del firewall si ya se sabía).
pub fn checking(firewall: Option<String>) -> UpnpState {
    UpnpState { status: "checking".into(), firewall, ..Default::default() }
}

/// Ejecuta `fut` con un límite de tiempo; el error es texto listo para mostrar.
pub async fn bounded<T, E: std::fmt::Display>(d: Duration, fut: impl std::future::Future<Output = Result<T, E>>) -> Result<T, String> {
    match tokio::time::timeout(d, fut).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(format!("tiempo agotado ({} s)", d.as_secs())),
    }
}

/// Privada (RFC 1918) o de espacio compartido de operador (100.64.0.0/10).
pub fn is_private_or_shared(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private() || (o[0] == 100 && (64..=127).contains(&o[1]))
}

/// CGNAT / doble NAT: la IP externa del router es privada o no coincide con la pública real.
pub fn cgnat_suspected(gateway_external: Option<IpAddr>, public_ip: Option<&str>) -> bool {
    let Some(IpAddr::V4(g)) = gateway_external else { return false };
    if is_private_or_shared(g) {
        return true;
    }
    match public_ip.and_then(|p| p.parse::<IpAddr>().ok()) {
        Some(p) => p != IpAddr::V4(g),
        None => false,
    }
}

async fn local_ip_towards(gw: SocketAddr) -> Option<Ipv4Addr> {
    let s = tokio::net::UdpSocket::bind("0.0.0.0:0").await.ok()?;
    s.connect(gw).await.ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v) => Some(v),
        _ => None,
    }
}

/// Resultado final de un intento a partir de lo que se pudo averiguar.
pub fn build_state(add: Result<(), String>, ext: Option<IpAddr>, public: Option<String>, firewall: Option<String>) -> UpnpState {
    let (status, error) = match add {
        Ok(()) => ("ok", None),
        Err(e) => ("failed", Some(e)),
    };
    UpnpState {
        status: status.into(),
        gateway_external_ip: ext.map(|i| i.to_string()),
        cgnat_suspected: cgnat_suspected(ext, public.as_deref()),
        public_ip: public,
        error,
        firewall,
    }
}

/// Líneas para la consola de la instancia con el resultado del router.
pub fn router_log_lines(ports: &[u16], st: &UpnpState) -> Vec<String> {
    let list = crate::firewall::port_list(ports);
    let mut v = vec![match st.status.as_str() {
        "ok" => match &st.gateway_external_ip {
            Some(ip) => format!("[ServerHub] Router (UPnP): puertos {list} abiertos ✓ (IP externa {ip})"),
            None => format!("[ServerHub] Router (UPnP): puertos {list} abiertos ✓"),
        },
        "failed" => format!("[ServerHub] Router (UPnP): falló: {}", st.error.as_deref().unwrap_or("error desconocido")),
        _ => "[ServerHub] Router (UPnP): no disponible (UPnP desactivado o sin router compatible)".to_string(),
    }];
    if st.cgnat_suspected {
        v.push(format!(
            "[ServerHub] CGNAT sospechado: router {} vs pública {}",
            st.gateway_external_ip.as_deref().unwrap_or("?"),
            st.public_ip.as_deref().unwrap_or("desconocida")
        ));
    }
    v
}

async fn discover() -> Option<Gateway<Tokio>> {
    let mut opts = SearchOptions::default();
    opts.timeout = Some(DISCOVER_TIMEOUT);
    opts.single_search_timeout = Some(DISCOVER_TIMEOUT);
    tokio::time::timeout(DISCOVER_TIMEOUT + Duration::from_millis(500), search_gateway(opts)).await.ok()?.ok()
}

/// Abre (o renueva) cada puerto con su propio límite de tiempo; devuelve el primer error.
async fn add_ports(gw: &Gateway<Tokio>, ports: &[u16]) -> Result<(), String> {
    let Some(lan) = tokio::time::timeout(Duration::from_secs(2), local_ip_towards(gw.addr)).await.ok().flatten() else {
        return Err("no se encontró la IP local".into());
    };
    let mut first = None;
    for &p in ports {
        let r = bounded(
            ADD_PORT_TIMEOUT,
            gw.add_port(PortMappingProtocol::UDP, p, SocketAddr::new(IpAddr::V4(lan), p), LEASE_SECS, "ServerHub"),
        )
        .await;
        if let Err(e) = r {
            first.get_or_insert(format!("puerto {p}: {e}"));
        }
    }
    first.map_or(Ok(()), Err)
}

struct Attempt {
    gw: Option<Gateway<Tokio>>,
    state: UpnpState,
}

/// Un intento completo (≈ 20 s como máximo): router, IP externa e IP pública.
async fn attempt(ports: &[u16], firewall: Option<String>) -> Attempt {
    let Some(gw) = discover().await else {
        return Attempt { gw: None, state: UpnpState { status: "unavailable".into(), firewall, ..Default::default() } };
    };
    let add = add_ports(&gw, ports).await;
    let (ext, public) = tokio::join!(
        bounded(EXT_IP_TIMEOUT, gw.get_external_ip()),
        tokio::time::timeout(PUBLIC_IP_TIMEOUT, crate::hostinfo::public_ip())
    );
    let state = build_state(add, ext.ok(), public.ok().flatten(), firewall);
    Attempt { gw: Some(gw), state }
}

/// Sigue al servidor `id`: abre los puertos cuando llega a "Running", los renueva y los quita al parar.
/// Idempotente: si ya hay sesión para `id`, no hace nada.
pub fn spawn_session(app: AppHandle, id: String) {
    if !SESSIONS.lock().unwrap().get_or_insert_with(HashSet::new).insert(id.clone()) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        session(&app, &id).await;
        set(&id, None);
        RECHECK.lock().unwrap().get_or_insert_with(HashSet::new).remove(&id);
        SESSIONS.lock().unwrap().get_or_insert_with(HashSet::new).remove(&id);
    });
}

/// Vuelve a comprobar router y firewall ahora mismo.
pub fn recheck(app: AppHandle, id: String) {
    let fw = get(&id).and_then(|s| s.firewall);
    set(&id, Some(checking(fw)));
    if SESSIONS.lock().unwrap().get_or_insert_with(HashSet::new).contains(&id) {
        RECHECK.lock().unwrap().get_or_insert_with(HashSet::new).insert(id);
    } else if app.state::<AppState>().procs.status(&id).is_active() {
        spawn_session(app, id);
    }
}

#[tauri::command]
pub fn recheck_network(app: AppHandle, id: String) -> Result<(), String> {
    recheck(app, id);
    Ok(())
}

fn ports_of(app: &AppHandle, id: &str) -> Vec<u16> {
    let s = app.state::<AppState>();
    s.store
        .read(|c| {
            let inst = c.instance(id).ok()?;
            let p = s.registry.get(&inst.provider).ok()?;
            let ci = p.connection_info(inst)?;
            let mut v = vec![ci.port, ci.udp_port];
            v.sort_unstable();
            v.dedup();
            v.retain(|p| *p != 0);
            Some(v)
        })
        .unwrap_or_default()
}

async fn publish(app: &AppHandle, id: &str) {
    let s = app.state::<AppState>();
    if s.store.read(|c| c.instance(id).map(crate::cloud::manager::is_cloud).unwrap_or(false)) {
        let _ = s.cloud.publish_host_info(id).await;
    }
}

/// Comprueba el firewall, lo anota en la consola y publica el resumen.
async fn firewall_task(app: AppHandle, id: String) {
    let target = {
        let s = app.state::<AppState>();
        crate::firewall::target(&s, &id)
    };
    let st = match target {
        Ok((ins, program, ports)) => crate::firewall::check(&ins, &program, &ports).await,
        Err(e) => crate::firewall::FirewallStatus {
            kind: "error".into(),
            allowed: false,
            blocked: false,
            ports: String::new(),
            message: Some(e),
        },
    };
    if let Some(l) = crate::firewall::log_line(&st) {
        app.state::<AppState>().procs.log(&id, &l);
    }
    let sum = crate::firewall::summary(&st).to_string();
    modify(&id, |s| s.firewall = Some(sum));
    publish(&app, &id).await;
}

async fn session(app: &AppHandle, id: &str) {
    let status = || app.state::<AppState>().procs.status(id);
    // Espera a que esté listo (o a que se detenga).
    loop {
        match status() {
            ServerStatus::Running => break,
            s if !s.is_active() => return,
            _ => tokio::time::sleep(Duration::from_secs(2)).await,
        }
    }
    let ports = ports_of(app, id);
    if ports.is_empty() {
        return;
    }
    let mut gw: Option<Gateway<Tokio>>;
    loop {
        let fw = get(id).and_then(|s| s.firewall);
        set(id, Some(checking(fw)));
        tauri::async_runtime::spawn(firewall_task(app.clone(), id.to_string()));
        let at = attempt(&ports, get(id).and_then(|s| s.firewall)).await;
        gw = at.gw;
        for l in router_log_lines(&ports, &at.state) {
            app.state::<AppState>().procs.log(id, &l);
        }
        // Conserva el firewall que haya llegado mientras tanto.
        modify(id, |s| {
            let fw = s.firewall.clone().or(at.state.firewall.clone());
            *s = at.state;
            s.firewall = fw;
        });
        publish(app, id).await;
        // Espera: renueva cada 30 min, atiende "volver a comprobar" y termina al parar.
        let mut waited = 0u32;
        let rechecked = loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if !status().is_active() {
                break false;
            }
            if RECHECK.lock().unwrap().get_or_insert_with(HashSet::new).remove(id) {
                break true;
            }
            waited += 1;
            if waited >= RENEW_EVERY_SECS {
                waited = 0;
                if let Some(g) = &gw {
                    let _ = add_ports(g, &ports).await;
                }
            }
        };
        if let Some(g) = &gw {
            if !rechecked {
                for p in &ports {
                    let _ = bounded(REMOVE_TIMEOUT, g.remove_port(PortMappingProtocol::UDP, *p)).await;
                }
            }
        }
        if !rechecked {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cgnat_rules() {
        let ip = |s: &str| Some(s.parse::<IpAddr>().unwrap());
        assert!(cgnat_suspected(ip("10.1.2.3"), Some("203.0.113.5")));
        assert!(cgnat_suspected(ip("172.16.0.9"), None));
        assert!(cgnat_suspected(ip("172.31.255.1"), None));
        assert!(cgnat_suspected(ip("192.168.1.1"), None));
        assert!(cgnat_suspected(ip("100.64.0.1"), None));
        assert!(cgnat_suspected(ip("100.127.255.254"), None));
        assert!(!cgnat_suspected(ip("100.128.0.1"), Some("100.128.0.1")));
        assert!(!cgnat_suspected(ip("172.32.0.1"), Some("172.32.0.1")));
        assert!(!cgnat_suspected(ip("203.0.113.5"), Some("203.0.113.5")));
        assert!(cgnat_suspected(ip("203.0.113.5"), Some("198.51.100.7")));
        assert!(!cgnat_suspected(ip("203.0.113.5"), None));
        assert!(!cgnat_suspected(None, Some("203.0.113.5")));
    }

    #[test]
    fn bounded_times_out_and_passes_through() {
        tauri::async_runtime::block_on(async {
            let slow = bounded(Duration::from_millis(50), async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok::<_, String>(1)
            })
            .await;
            assert!(slow.unwrap_err().starts_with("tiempo agotado"));
            assert_eq!(bounded(Duration::from_secs(1), async { Ok::<_, String>(7) }).await, Ok(7));
            assert_eq!(bounded(Duration::from_secs(1), async { Err::<u8, _>("boom") }).await, Err("boom".to_string()));
        });
    }

    #[test]
    fn state_transitions() {
        let c = checking(Some("allowed".into()));
        assert_eq!(c.status, "checking");
        assert_eq!(c.firewall.as_deref(), Some("allowed"));
        let ext: Option<IpAddr> = "203.0.113.5".parse().ok();
        let ok = build_state(Ok(()), ext, Some("203.0.113.5".into()), None);
        assert_eq!(ok.status, "ok");
        assert!(!ok.cgnat_suspected && ok.error.is_none());
        let failed = build_state(Err("puerto 1: tiempo agotado (5 s)".into()), ext, None, None);
        assert_eq!(failed.status, "failed");
        assert!(failed.error.is_some());
        let cg = build_state(Ok(()), "10.0.0.1".parse().ok(), Some("1.2.3.4".into()), None);
        assert!(cg.cgnat_suspected);
        // set/get/modify
        set("t-id", Some(checking(None)));
        modify("t-id", |s| s.status = "ok".into());
        assert_eq!(get("t-id").unwrap().status, "ok");
        set("t-id", None);
        assert!(get("t-id").is_none());
    }

    #[test]
    fn log_lines() {
        let ext: Option<IpAddr> = "203.0.113.5".parse().ok();
        let ok = build_state(Ok(()), ext, Some("203.0.113.5".into()), None);
        assert_eq!(
            router_log_lines(&[16271, 16272], &ok),
            vec!["[ServerHub] Router (UPnP): puertos 16271-16272 abiertos ✓ (IP externa 203.0.113.5)"]
        );
        let un = UpnpState { status: "unavailable".into(), ..Default::default() };
        assert_eq!(
            router_log_lines(&[1], &un),
            vec!["[ServerHub] Router (UPnP): no disponible (UPnP desactivado o sin router compatible)"]
        );
        let f = build_state(Err("x".into()), None, None, None);
        assert_eq!(router_log_lines(&[1], &f), vec!["[ServerHub] Router (UPnP): falló: x"]);
        let cg = build_state(Ok(()), "10.0.0.1".parse().ok(), Some("1.2.3.4".into()), None);
        assert_eq!(router_log_lines(&[1], &cg)[1], "[ServerHub] CGNAT sospechado: router 10.0.0.1 vs pública 1.2.3.4");
    }
}
