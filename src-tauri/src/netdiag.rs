//! Diagnóstico de red del anfitrión. En Project Zomboid el estado del router sale de su propio log
//! (él abre los puertos por UPnP). En el resto de juegos (Minecraft, Terraria…) los puertos los abre
//! ServerHub por UPnP (igd-next) y los renueva mientras el servidor corre. En ambos casos se consulta
//! al router (por la interfaz de la ruta por defecto) la IP externa para detectar CGNAT / doble router.

use crate::commands::AppState;
use crate::process::ServerStatus;
use igd_next::aio::tokio::search_gateway;
use igd_next::{PortMappingProtocol, SearchOptions};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};

const DISCOVER_TIMEOUT: Duration = Duration::from_secs(3);
const EXT_IP_TIMEOUT: Duration = Duration::from_secs(5);
const PUBLIC_IP_TIMEOUT: Duration = Duration::from_secs(6);
/// Tiempo máximo que se espera a que el juego diga cómo le fue con el router.
const LOG_GRACE_SECS: u32 = 15;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpnpState {
    /// "checking" | "unknown" (el juego no dijo nada del router). ok/failed/disabled se calculan al leer.
    pub status: String,
    pub gateway_external_ip: Option<String>,
    pub public_ip: Option<String>,
    pub cgnat_suspected: bool,
    pub double_router_suspected: bool,
    pub error: Option<String>,
    /// "allowed" | "blocked" | "unknown" (`None` = aún sin comprobar)
    pub firewall: Option<String>,
}

static STATE: Mutex<Option<HashMap<String, UpnpState>>> = Mutex::new(None);
static SESSIONS: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static RECHECK: Mutex<Option<HashSet<String>>> = Mutex::new(None);
/// Resultado de la apertura de puertos hecha por ServerHub (juegos que no son Project Zomboid).
/// Servidores cuyos puertos gestiona ServerHub (no Project Zomboid) con sesión activa.
static OWNERS: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static OWN: Mutex<Option<HashMap<String, OwnUpnp>>> = Mutex::new(None);
static UPNP_LOG: Mutex<Option<HashMap<String, UpnpLog>>> = Mutex::new(None);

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnUpnp {
    Ok,
    Failed(String),
}

fn own_of(id: &str) -> Option<OwnUpnp> {
    OWN.lock().unwrap().as_ref().and_then(|m| m.get(id).cloned())
}
fn set_own(id: &str, v: Option<OwnUpnp>) {
    let mut g = OWN.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    match v {
        Some(v) => {
            m.insert(id.to_string(), v);
        }
        None => {
            m.remove(id);
        }
    }
}

/// Estado del router cuando ServerHub abre los puertos él mismo.
pub fn own_router_status(disabled: bool, own: Option<&OwnUpnp>, session: Option<&str>) -> String {
    if disabled {
        return "disabled".into();
    }
    match own {
        Some(OwnUpnp::Ok) => "ok".into(),
        Some(OwnUpnp::Failed(_)) => "failed".into(),
        None => match session {
            Some("unknown") => "unknown".into(),
            _ => "checking".into(),
        },
    }
}

/// Puertos (número, es TCP) que ServerHub abre en el router para este servidor.
pub fn mapping_ports(proto_tcp: bool, port: u16, udp_port: u16) -> Vec<(u16, bool)> {
    let mut v = Vec::new();
    if port != 0 {
        v.push((port, proto_tcp));
    }
    if udp_port != 0 && !(udp_port == port && !proto_tcp) {
        v.push((udp_port, false));
    }
    v
}

const LEASE_SECS: u32 = 3600;
const RENEW_EVERY: Duration = Duration::from_secs(1200);

async fn gateway_for_mapping() -> Result<igd_next::aio::Gateway<igd_next::aio::tokio::Tokio>, String> {
    let mut opts = SearchOptions::default();
    if let Some(b) = crate::hostinfo::primary_ip() {
        opts.bind_addr = SocketAddr::new(IpAddr::V4(b), 0);
    }
    opts.timeout = Some(DISCOVER_TIMEOUT);
    opts.single_search_timeout = Some(DISCOVER_TIMEOUT);
    match tokio::time::timeout(DISCOVER_TIMEOUT + Duration::from_millis(500), search_gateway(opts)).await {
        Ok(Ok(g)) => Ok(g),
        _ => Err("el router no respondió a UPnP (¿está desactivado en el router?)".into()),
    }
}

/// Abre (o renueva) los puertos en el router. `Err` = texto listo para mostrar.
async fn map_ports(ports: &[(u16, bool)], desc: &str) -> Result<(), String> {
    let local = crate::hostinfo::primary_ip().ok_or("no se pudo saber tu IP local")?;
    let gw = gateway_for_mapping().await?;
    for (p, tcp) in ports {
        let proto = if *tcp { PortMappingProtocol::TCP } else { PortMappingProtocol::UDP };
        bounded(EXT_IP_TIMEOUT, gw.add_port(proto, *p, SocketAddr::new(IpAddr::V4(local), *p), LEASE_SECS, desc))
            .await
            .map_err(|e| format!("el router rechazó abrir el puerto {p}: {e}"))?;
    }
    Ok(())
}

async fn unmap_ports(ports: &[(u16, bool)]) {
    if let Ok(gw) = gateway_for_mapping().await {
        for (p, tcp) in ports {
            let proto = if *tcp { PortMappingProtocol::TCP } else { PortMappingProtocol::UDP };
            let _ = bounded(EXT_IP_TIMEOUT, gw.remove_port(proto, *p)).await;
        }
    }
}

/// (puertos a abrir, ¿desactivado por el usuario?, ¿lo abre ServerHub?, nombre)
fn own_plan(app: &AppHandle, id: &str) -> (Vec<(u16, bool)>, bool, bool, String) {
    let s = app.state::<AppState>();
    s.store
        .read(|c| {
            let inst = c.instance(id).ok()?;
            let p = s.registry.get(&inst.provider).ok()?;
            let ci = p.connection_info(inst)?;
            let tcp = p.protocol() == crate::providers::Protocol::Tcp;
            let mut maps = mapping_ports(tcp, ci.port, ci.udp_port);
            for (port, proto) in p.extra_ports(inst) {
                let t = proto == crate::providers::Protocol::Tcp;
                if port != 0 && !maps.contains(&(port, t)) {
                    maps.push((port, t));
                }
            }
            Some((maps, inst.upnp_off, inst.provider != "zomboid", format!("ServerHub {}", inst.name)))
        })
        .unwrap_or_default()
}

// ---------- el router según el log de Project Zomboid ----------

/// Lo que el juego ha contado de su UPnP.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpnpLog {
    pub default_ok: bool,
    pub udp_ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouterVerdict {
    Ok,
    Failed(String),
}

impl UpnpLog {
    /// Interpreta una línea del log del juego.
    pub fn feed(&mut self, line: &str) {
        let l = line.to_lowercase();
        if l.contains("has been mapped successfully") {
            if l.contains("udpport") {
                self.udp_ok = true;
            } else if l.contains("default port") || l.contains("defaultport") {
                self.default_ok = true;
            }
            return;
        }
        if l.contains("[serverhub]") {
            return;
        }
        let topic = l.contains("upnp") || l.contains("port forwarding") || l.contains("port mapping") || l.contains("igd") || l.contains("mapped");
        let bad = ["fail", "error", "not found", "no igd", "unable", "could not", "couldn't", "not been mapped", "exception"].iter().any(|w| l.contains(w));
        if topic && bad && self.error.is_none() {
            self.error = Some(line.trim().to_string());
        }
    }

    /// `None` mientras no haya nada concluyente.
    pub fn verdict(&self) -> Option<RouterVerdict> {
        if let Some(e) = &self.error {
            return Some(RouterVerdict::Failed(e.clone()));
        }
        (self.default_ok && self.udp_ok).then_some(RouterVerdict::Ok)
    }

    /// Veredicto cuando ya pasó el tiempo de espera: con un solo puerto confirmado y ningún fallo se da por bueno.
    pub fn final_verdict(&self) -> Option<RouterVerdict> {
        self.verdict().or_else(|| (self.default_ok || self.udp_ok).then_some(RouterVerdict::Ok))
    }
}

pub fn reset_upnp_log(id: &str) {
    UPNP_LOG.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.to_string(), UpnpLog::default());
}

/// Cada línea que entra en la consola de la instancia pasa por aquí.
pub fn observe_log(id: &str, line: &str) {
    let l = line.to_lowercase();
    if !(l.contains("mapped") || l.contains("upnp") || l.contains("port forwarding") || l.contains("port mapping") || l.contains("igd")) {
        return;
    }
    UPNP_LOG.lock().unwrap().get_or_insert_with(HashMap::new).entry(id.to_string()).or_default().feed(line);
}

fn log_of(id: &str) -> UpnpLog {
    UPNP_LOG.lock().unwrap().as_ref().and_then(|m| m.get(id).cloned()).unwrap_or_default()
}

/// Estado del router para mostrar: "ok" | "failed" | "disabled" | "unknown" | "checking".
pub fn router_status(upnp_ini: Option<bool>, log: &UpnpLog, session: Option<&str>, settled: bool) -> String {
    if upnp_ini == Some(false) {
        return "disabled".into();
    }
    let v = if settled { log.final_verdict() } else { log.verdict() };
    match v {
        Some(RouterVerdict::Ok) => "ok".into(),
        Some(RouterVerdict::Failed(_)) => "failed".into(),
        None => match session {
            Some("unknown") => "unknown".into(),
            _ => "checking".into(),
        },
    }
}

/// Lo que ven la tarjeta y `host_info`.
pub fn effective_router_status(id: &str, upnp_ini: Option<bool>) -> String {
    let st = get(id);
    if let Some(own) = own_of(id) {
        return own_router_status(upnp_ini == Some(false), Some(&own), st.as_ref().map(|s| s.status.as_str()));
    }
    if st.is_some() && OWNERS.lock().unwrap().as_ref().map(|s| s.contains(id)).unwrap_or(false) {
        return own_router_status(upnp_ini == Some(false), None, st.as_ref().map(|s| s.status.as_str()));
    }
    let settled = st.as_ref().map(|s| s.status != "checking").unwrap_or(false);
    router_status(upnp_ini, &log_of(id), st.as_ref().map(|s| s.status.as_str()), settled)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nat {
    Direct,
    /// La IP externa del router es privada / de operador: CGNAT.
    Cgnat,
    /// La IP externa del router es pública pero distinta de la que ve Internet.
    DoubleRouter,
}

pub fn classify_nat(gateway_external: Option<IpAddr>, public_ip: Option<&str>) -> Nat {
    let Some(IpAddr::V4(g)) = gateway_external else { return Nat::Direct };
    if g.is_unspecified() {
        return Nat::Direct;
    }
    if is_private_or_shared(g) {
        return Nat::Cgnat;
    }
    match public_ip.and_then(|p| p.parse::<IpAddr>().ok()) {
        Some(p) if p != IpAddr::V4(g) => Nat::DoubleRouter,
        _ => Nat::Direct,
    }
}

/// Líneas para la consola de la instancia con el resultado del router.
pub fn router_log_lines(ports: &[u16], status: &str, error: Option<&str>, st: &UpnpState, game_does_it: bool) -> Vec<String> {
    let list = crate::firewall::port_list(ports);
    let mut v = vec![match status {
        "ok" if !game_does_it => format!("[ServerHub] Router (UPnP): ServerHub abrió los puertos {list} ✓"),
        "ok" => format!("[ServerHub] Router (UPnP): el juego abrió los puertos {list} ✓"),
        "disabled" if !game_does_it => "[ServerHub] Router (UPnP): desactivado para este servidor; abre los puertos a mano".to_string(),
        "unknown" if !game_does_it => "[ServerHub] Router (UPnP): sin respuesta del router (¿UPnP desactivado en el router?)".to_string(),
        "failed" => format!("[ServerHub] Router (UPnP): falló: {}", error.unwrap_or("error desconocido")),
        "disabled" => "[ServerHub] Router (UPnP): desactivado en el servidor (UPnP=false); abre los puertos a mano".to_string(),
        _ => "[ServerHub] Router (UPnP): sin información del juego (¿UPnP sin respuesta del router?)".to_string(),
    }];
    if st.cgnat_suspected {
        v.push(format!(
            "[ServerHub] CGNAT sospechado: el router declara {} (no es pública)",
            st.gateway_external_ip.as_deref().unwrap_or("?")
        ));
    } else if st.double_router_suspected {
        v.push(format!(
            "[ServerHub] Doble router posible: router {} vs pública {}",
            st.gateway_external_ip.as_deref().unwrap_or("?"),
            st.public_ip.as_deref().unwrap_or("desconocida")
        ));
    }
    v
}

/// IP externa que declara el router, buscándolo por la interfaz de la ruta por defecto.
async fn gateway_external_ip(bind: Option<Ipv4Addr>) -> Option<IpAddr> {
    let mut opts = SearchOptions::default();
    if let Some(b) = bind {
        opts.bind_addr = SocketAddr::new(IpAddr::V4(b), 0);
    }
    opts.timeout = Some(DISCOVER_TIMEOUT);
    opts.single_search_timeout = Some(DISCOVER_TIMEOUT);
    let gw = tokio::time::timeout(DISCOVER_TIMEOUT + Duration::from_millis(500), search_gateway(opts)).await.ok()?.ok()?;
    bounded(EXT_IP_TIMEOUT, gw.get_external_ip()).await.ok()
}

/// IP externa del router + IP pública y qué tipo de NAT parece.
async fn probe_nat(firewall: Option<String>) -> UpnpState {
    let (ext, public) = tokio::join!(
        gateway_external_ip(crate::hostinfo::primary_ip()),
        tokio::time::timeout(PUBLIC_IP_TIMEOUT, crate::hostinfo::public_ip())
    );
    let public = public.ok().flatten();
    let nat = classify_nat(ext, public.as_deref());
    UpnpState {
        status: "checking".into(),
        gateway_external_ip: ext.map(|i| i.to_string()),
        cgnat_suspected: nat == Nat::Cgnat,
        double_router_suspected: nat == Nat::DoubleRouter,
        public_ip: public,
        error: None,
        firewall,
    }
}

/// Sigue al servidor `id`: cuando llega a "Running" comprueba firewall, router (log del juego) y NAT.
/// Idempotente: si ya hay sesión para `id`, no hace nada.
pub fn spawn_session(app: AppHandle, id: String) {
    if !SESSIONS.lock().unwrap().get_or_insert_with(HashSet::new).insert(id.clone()) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        session(&app, &id).await;
        set(&id, None);
        set_own(&id, None);
        OWNERS.lock().unwrap().get_or_insert_with(HashSet::new).remove(&id);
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

fn ports_of(app: &AppHandle, id: &str) -> (Vec<u16>, Option<bool>) {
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
            Some((v, ci.upnp))
        })
        .unwrap_or_default()
}

async fn publish(app: &AppHandle, id: &str) {
    let s = app.state::<AppState>();
    if s.store.read(|c| c.instance(id).map(crate::cloud::manager::is_cloud).unwrap_or(false)) {
        let _ = s.cloud.publish_host_info(id).await;
    }
}

/// Comprueba el firewall (misma función que la tarjeta), lo anota en la consola y publica el resumen.
async fn firewall_task(app: AppHandle, id: String) {
    let st = {
        let target = {
            let s = app.state::<AppState>();
            crate::firewall::target(&s, &id)
        };
        match target {
            Ok((ins, program, ports, tcp)) => crate::firewall::check(&ins, &program, &ports, &tcp).await,
            Err(e) => crate::firewall::error_status(e, String::new()),
        }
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
    if crate::tunnel::in_use(app, id) {
        app.state::<AppState>().procs.log(id, "[ServerHub] Conexión por túnel: no hace falta abrir puertos ni permitir el Firewall");
        return;
    }
    let (ports, upnp_ini) = ports_of(app, id);
    if ports.is_empty() {
        return;
    }
    // Solo Project Zomboid cuenta en su registro cómo le fue con UPnP; los demás juegos no.
    let reads_log = app.state::<AppState>().store.read(|c| c.instance(id).map(|i| i.provider == "zomboid").unwrap_or(false));
    let (map_list, upnp_disabled, _, desc) = own_plan(app, id);
    let mut mapped = false;
    if !reads_log {
        OWNERS.lock().unwrap().get_or_insert_with(HashSet::new).insert(id.to_string());
    }
    loop {
        let fw = get(id).and_then(|s| s.firewall);
        set(id, Some(checking(fw)));
        tauri::async_runtime::spawn(firewall_task(app.clone(), id.to_string()));
        // El juego cuenta cómo le fue con el router poco después de arrancar.
        let nat = probe_nat(get(id).and_then(|s| s.firewall)).await;
        if !reads_log && !upnp_disabled && !map_list.is_empty() {
            match map_ports(&map_list, &desc).await {
                Ok(()) => {
                    mapped = true;
                    set_own(id, Some(OwnUpnp::Ok));
                }
                Err(e) => set_own(id, Some(OwnUpnp::Failed(e))),
            }
        }
        let mut waited = 0;
        while reads_log && waited < LOG_GRACE_SECS && log_of(id).verdict().is_none() && upnp_ini != Some(false) && status().is_active() {
            tokio::time::sleep(Duration::from_secs(1)).await;
            waited += 1;
        }
        let log = log_of(id);
        let (rs, err) = if reads_log {
            let rs = router_status(upnp_ini, &log, None, true);
            let err = match log.final_verdict() {
                Some(RouterVerdict::Failed(e)) => Some(e),
                _ => None,
            };
            (rs, err)
        } else {
            let own = own_of(id);
            let err = match &own {
                Some(OwnUpnp::Failed(e)) => Some(e.clone()),
                _ => None,
            };
            (own_router_status(upnp_disabled, own.as_ref(), None).replace("checking", "unknown"), err)
        };
        let mut st = nat;
        st.status = if rs == "unknown" || rs == "checking" { "unknown".into() } else { "settled".into() };
        st.error = err.clone();
        for l in router_log_lines(&ports, &rs, err.as_deref(), &st, reads_log) {
            app.state::<AppState>().procs.log(id, &l);
        }
        // Conserva el firewall que haya llegado mientras tanto.
        modify(id, |s| {
            let fw = s.firewall.clone().or(st.firewall.clone());
            *s = st;
            s.firewall = fw;
        });
        publish(app, id).await;
        // Espera a "volver a comprobar" o a que el servidor se detenga.
        let mut last_map = std::time::Instant::now();
        let rechecked = loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if mapped && last_map.elapsed() >= RENEW_EVERY {
                last_map = std::time::Instant::now();
                if let Err(e) = map_ports(&map_list, &desc).await {
                    set_own(id, Some(OwnUpnp::Failed(e)));
                }
            }
            if !status().is_active() {
                if mapped {
                    unmap_ports(&map_list).await;
                }
                break false;
            }
            if RECHECK.lock().unwrap().get_or_insert_with(HashSet::new).remove(id) {
                break true;
            }
        };
        if !rechecked {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(lines: &[&str]) -> UpnpLog {
        let mut l = UpnpLog::default();
        for x in lines {
            l.feed(x);
        }
        l
    }

    #[test]
    fn nat_classification() {
        let ip = |s: &str| Some(s.parse::<IpAddr>().unwrap());
        assert_eq!(classify_nat(ip("10.1.2.3"), Some("203.0.113.5")), Nat::Cgnat);
        assert_eq!(classify_nat(ip("192.168.1.1"), None), Nat::Cgnat);
        assert_eq!(classify_nat(ip("100.64.0.1"), None), Nat::Cgnat);
        assert_eq!(classify_nat(ip("100.127.255.254"), None), Nat::Cgnat);
        assert_eq!(classify_nat(ip("100.128.0.1"), Some("100.128.0.1")), Nat::Direct);
        assert_eq!(classify_nat(ip("203.0.113.5"), Some("203.0.113.5")), Nat::Direct);
        assert_eq!(classify_nat(ip("203.0.113.5"), Some("198.51.100.7")), Nat::DoubleRouter);
        assert_eq!(classify_nat(ip("203.0.113.5"), None), Nat::Direct);
        assert_eq!(classify_nat(None, Some("203.0.113.5")), Nat::Direct);
    }

    #[test]
    fn parses_pz_upnp_success() {
        let mut l = log(&["LOG : Network f:0> Router detection/configuration starting.", "trying to setup port forwarding rules..."]);
        assert_eq!(l.verdict(), None);
        l.feed("LOG : Network f:0> Default port has been mapped successfully");
        assert_eq!(l.verdict(), None);
        assert_eq!(l.final_verdict(), Some(RouterVerdict::Ok));
        l.feed("LOG : Network f:0> AdditionUDPPort has been mapped successfully");
        assert_eq!(l.verdict(), Some(RouterVerdict::Ok));
    }

    #[test]
    fn parses_pz_upnp_failure() {
        let l = log(&["trying to setup port forwarding rules...", "WARN : Network> UPnP: No IGD found, port forwarding failed"]);
        assert!(matches!(l.verdict(), Some(RouterVerdict::Failed(e)) if e.contains("No IGD")));
        let l = log(&["ERROR: Default port could not be mapped"]);
        assert!(matches!(l.verdict(), Some(RouterVerdict::Failed(_))));
        // Líneas sin relación no cuentan.
        assert_eq!(log(&["LOG : General> error loading texture", "SERVER STARTED"]).verdict(), None);
    }

    #[test]
    fn router_status_rules() {
        let ok = log(&["Default port has been mapped successfully", "AdditionUDPPort has been mapped successfully"]);
        assert_eq!(router_status(Some(false), &ok, None, false), "disabled");
        assert_eq!(router_status(None, &ok, None, false), "ok");
        assert_eq!(router_status(None, &log(&["UPnP failed"]), None, false), "failed");
        assert_eq!(router_status(None, &UpnpLog::default(), Some("checking"), false), "checking");
        assert_eq!(router_status(None, &UpnpLog::default(), Some("unknown"), true), "unknown");
    }

    #[test]
    fn observe_and_reset() {
        reset_upnp_log("t-obs");
        observe_log("t-obs", "Default port has been mapped successfully");
        observe_log("t-obs", "AdditionUDPPort has been mapped successfully");
        assert_eq!(effective_router_status("t-obs", None), "ok");
        reset_upnp_log("t-obs");
        assert_eq!(effective_router_status("t-obs", None), "checking");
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
    fn own_upnp_status_and_ports() {
        assert_eq!(own_router_status(true, None, None), "disabled");
        assert_eq!(own_router_status(false, Some(&OwnUpnp::Ok), None), "ok");
        assert_eq!(own_router_status(false, Some(&OwnUpnp::Failed("x".into())), None), "failed");
        assert_eq!(own_router_status(false, None, Some("settled")), "checking");
        assert_eq!(own_router_status(false, None, Some("unknown")), "unknown");
        assert_eq!(mapping_ports(true, 25565, 0), vec![(25565, true)]);
        assert_eq!(mapping_ports(true, 25565, 19132), vec![(25565, true), (19132, false)]);
        assert_eq!(mapping_ports(false, 19132, 19132), vec![(19132, false)]);
        let st = UpnpState::default();
        assert_eq!(router_log_lines(&[25565], "ok", None, &st, false)[0], "[ServerHub] Router (UPnP): ServerHub abrió los puertos 25565 ✓");
    }

    #[test]
    fn log_lines() {
        let st = UpnpState::default();
        let ok = router_log_lines(&[16271, 16272], "ok", None, &st, true);
        assert_eq!(ok, vec!["[ServerHub] Router (UPnP): el juego abrió los puertos 16271-16272 ✓"]);
        assert_eq!(router_log_lines(&[1], "failed", Some("x"), &st, true), vec!["[ServerHub] Router (UPnP): falló: x"]);
        let cg = UpnpState { cgnat_suspected: true, gateway_external_ip: Some("10.0.0.1".into()), ..Default::default() };
        assert!(router_log_lines(&[1], "ok", None, &cg, true)[1].starts_with("[ServerHub] CGNAT sospechado"));
        let dr = UpnpState { double_router_suspected: true, gateway_external_ip: Some("1.1.1.1".into()), public_ip: Some("2.2.2.2".into()), ..Default::default() };
        assert_eq!(router_log_lines(&[1], "ok", None, &dr, true)[1], "[ServerHub] Doble router posible: router 1.1.1.1 vs pública 2.2.2.2");
    }
}
