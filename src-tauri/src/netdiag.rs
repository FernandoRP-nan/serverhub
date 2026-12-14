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
const RENEW_EVERY: Duration = Duration::from_secs(30 * 60);
const DISCOVER_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpnpState {
    /// "ok" | "failed" | "unavailable"
    pub status: String,
    pub gateway_external_ip: Option<String>,
    pub cgnat_suspected: bool,
}

static STATE: Mutex<Option<HashMap<String, UpnpState>>> = Mutex::new(None);
static SESSIONS: Mutex<Option<HashSet<String>>> = Mutex::new(None);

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

struct Mapped {
    gw: Gateway<Tokio>,
    state: UpnpState,
}

async fn discover() -> Option<Gateway<Tokio>> {
    let mut opts = SearchOptions::default();
    opts.timeout = Some(DISCOVER_TIMEOUT);
    opts.single_search_timeout = Some(DISCOVER_TIMEOUT);
    tokio::time::timeout(DISCOVER_TIMEOUT + Duration::from_millis(500), search_gateway(opts)).await.ok()?.ok()
}

async fn add_ports(gw: &Gateway<Tokio>, ports: &[u16]) -> bool {
    let Some(lan) = local_ip_towards(gw.addr).await else { return false };
    let mut all = true;
    for &p in ports {
        let r = gw.add_port(PortMappingProtocol::UDP, p, SocketAddr::new(IpAddr::V4(lan), p), LEASE_SECS, "ServerHub").await;
        all &= r.is_ok();
    }
    all
}

async fn map_first(ports: &[u16]) -> Option<Mapped> {
    let gw = discover().await?;
    let ok = add_ports(&gw, ports).await;
    let ext = gw.get_external_ip().await.ok();
    let public = crate::hostinfo::public_ip().await;
    let state = UpnpState {
        status: if ok { "ok" } else { "failed" }.into(),
        gateway_external_ip: ext.map(|i| i.to_string()),
        cgnat_suspected: cgnat_suspected(ext, public.as_deref()),
    };
    Some(Mapped { gw, state })
}

/// Sigue al servidor `id`: abre los puertos cuando llega a "Running", los renueva y los quita al parar.
pub fn spawn_session(app: AppHandle, id: String) {
    if !SESSIONS.lock().unwrap().get_or_insert_with(HashSet::new).insert(id.clone()) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        session(&app, &id).await;
        set(&id, None);
        SESSIONS.lock().unwrap().get_or_insert_with(HashSet::new).remove(&id);
    });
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
    let mapped = map_first(&ports).await;
    let gw = match mapped {
        Some(m) => {
            set(id, Some(m.state));
            Some(m.gw)
        }
        None => {
            set(id, Some(UpnpState { status: "unavailable".into(), ..Default::default() }));
            None
        }
    };
    // Los demás ven el resultado en cuanto lo tenemos.
    {
        let s = app.state::<AppState>();
        if s.store.read(|c| c.instance(id).map(crate::cloud::manager::is_cloud).unwrap_or(false)) {
            let _ = s.cloud.publish_host_info(id).await;
        }
    }
    let Some(gw) = gw else { return };
    'outer: loop {
        let mut waited = Duration::ZERO;
        while waited < RENEW_EVERY {
            tokio::time::sleep(Duration::from_secs(5)).await;
            waited += Duration::from_secs(5);
            if !status().is_active() {
                break 'outer;
            }
        }
        add_ports(&gw, &ports).await;
    }
    for p in &ports {
        let _ = gw.remove_port(PortMappingProtocol::UDP, *p).await;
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
}
