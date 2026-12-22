//! Datos para que otros jugadores se unan al servidor que hospedas: IP pública, IPs de la red local,
//! puertos y si hay contraseña. La contraseña en sí nunca se publica en la nube.

use crate::models::ServerInstance;
use crate::providers::GameProvider;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInfo {
    #[serde(default)]
    pub host_name: String,
    #[serde(default)]
    pub public_ip: Option<String>,
    #[serde(default)]
    pub lan_ips: Vec<String>,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub udp_port: u16,
    #[serde(default)]
    pub server_password_required: bool,
    #[serde(default)]
    pub public_name: String,
    /// `Some(false)` = el servidor tiene UPnP desactivado (los de fuera quizá no puedan entrar).
    #[serde(default)]
    pub upnp_enabled: Option<bool>,
    #[serde(default)]
    pub steam_hint: String,
    /// Juego del servidor (id del proveedor) y protocolo del puerto principal.
    #[serde(default)]
    pub game: String,
    #[serde(default)]
    pub protocol: String,
    /// El servidor ya mostró su línea de "listo" (se puede entrar).
    #[serde(default)]
    pub ready: bool,
    /// Estado del router según el propio log del juego: "ok" | "failed" | "disabled" | "unknown" | "checking".
    #[serde(default)]
    pub upnp_status: Option<String>,
    /// IP externa que declara el router.
    #[serde(default)]
    pub gateway_external_ip: Option<String>,
    /// CGNAT: la IP externa del router es privada o de operador (100.64/10).
    #[serde(default)]
    pub cgnat_suspected: bool,
    /// Posible doble router: la IP externa del router difiere de la pública.
    #[serde(default)]
    pub double_router_suspected: bool,
    /// Firewall del anfitrión: "allowed" | "blocked" | "unknown".
    #[serde(default)]
    pub firewall_status: Option<String>,
    /// Dirección del túnel de playit (`ip:puerto`) si el anfitrión conecta por túnel.
    #[serde(default)]
    pub tunnel_address: Option<String>,
    #[serde(default)]
    pub tunnel_ready: bool,
    #[serde(default)]
    pub tunnel_error: Option<String>,
}

pub const STEAM_HINT: &str = "También puedes invitar desde Steam: Shift+Tab → amigos → Invitar a la partida.";

/// Interfaz con su IPv4 (entrada de la selección; separada de `if_addrs` para poder probarla).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfAddr {
    pub name: String,
    pub ip: Ipv4Addr,
}

/// ¿Nombre de adaptador virtual (Hyper-V, WSL, Docker, VPN, VM…)?
pub fn is_virtual_name(name: &str) -> bool {
    let n = name.to_lowercase();
    const PARTS: [&str; 14] = [
        "vethernet", "hyper-v", "wsl", "docker", "br-", "veth", "virbr", "virtualbox", "vmware", "tailscale", "zerotier", "loopback",
        "tap-", "tunnel",
    ];
    PARTS.iter().any(|p| n.contains(p)) || n.starts_with("tun") || n.starts_with("tap") || n.contains("wintun")
}

/// IP local de la interfaz de la ruta por defecto (no se envía ningún paquete).
pub fn primary_ip() -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:53").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v) if !v.is_unspecified() && !v.is_loopback() => Some(v),
        _ => None,
    }
}

fn lan_range(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 10 || (o[0] == 192 && o[1] == 168)
}

/// Elige las IPs "Misma red / casa": primero la de la ruta por defecto; luego otras físicas
/// en 192.168/16 o 10/8. Sin virtuales ni rangos 172.16-31 (Docker / Hyper-V) salvo la primaria.
pub fn select_lan_ips(ifaces: &[IfAddr], primary: Option<Ipv4Addr>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(p) = primary {
        out.push(p.to_string());
    }
    let mut rest: Vec<String> = ifaces
        .iter()
        .filter(|i| !i.ip.is_loopback() && !i.ip.is_link_local() && !i.ip.is_unspecified())
        .filter(|i| !is_virtual_name(&i.name) && lan_range(i.ip) && Some(i.ip) != primary)
        .map(|i| i.ip.to_string())
        .collect();
    rest.sort();
    rest.dedup();
    out.extend(rest);
    out
}

pub fn local_lan_ips() -> Vec<String> {
    let ifaces: Vec<IfAddr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            IpAddr::V4(v) => Some(IfAddr { name: i.name, ip: v }),
            _ => None,
        })
        .collect();
    select_lan_ips(&ifaces, primary_ip())
}

static IP_CACHE: Mutex<Option<(String, Instant)>> = Mutex::new(None);
const IP_TTL: Duration = Duration::from_secs(600);

/// IP pública por HTTPS (con un servicio de respaldo). `None` si no se pudo averiguar.
pub async fn public_ip() -> Option<String> {
    if let Some((ip, t)) = IP_CACHE.lock().unwrap().clone() {
        if t.elapsed() < IP_TTL {
            return Some(ip);
        }
    }
    let client = reqwest::Client::builder().timeout(Duration::from_secs(5)).build().ok()?;
    for url in ["https://api.ipify.org", "https://ifconfig.me/ip"] {
        let Ok(r) = client.get(url).send().await else { continue };
        let Ok(t) = r.text().await else { continue };
        let t = t.trim().to_string();
        if t.parse::<IpAddr>().is_ok() {
            *IP_CACHE.lock().unwrap() = Some((t.clone(), Instant::now()));
            return Some(t);
        }
    }
    None
}

/// Compone la información de conexión (`None` si el juego no la ofrece).
pub async fn collect(p: &dyn GameProvider, inst: &ServerInstance, host_name: &str, with_public_ip: bool, ready: bool) -> Option<HostInfo> {
    let c = p.connection_info(inst)?;
    let tunnel = crate::tunnel::host_view(&inst.id);
    let public_ip = if with_public_ip && tunnel.is_none() { public_ip().await } else { None };
    let up = crate::netdiag::get(&inst.id);
    Some(HostInfo {
        host_name: host_name.to_string(),
        public_ip,
        lan_ips: local_lan_ips(),
        port: c.port,
        udp_port: c.udp_port,
        server_password_required: !c.password.is_empty(),
        public_name: c.public_name,
        upnp_enabled: if p.id() == "zomboid" { c.upnp } else { Some(!inst.upnp_off) },
        steam_hint: if p.join_hint().is_empty() { STEAM_HINT.to_string() } else { p.join_hint().to_string() },
        game: p.id().to_string(),
        protocol: p.protocol().as_str().to_string(),
        ready,
        upnp_status: Some(crate::netdiag::effective_router_status(&inst.id, if p.id() == "zomboid" { c.upnp } else { Some(!inst.upnp_off) })),
        gateway_external_ip: up.as_ref().and_then(|u| u.gateway_external_ip.clone()),
        firewall_status: up.as_ref().and_then(|u| u.firewall.clone()),
        double_router_suspected: up.as_ref().map(|u| u.double_router_suspected).unwrap_or(false),
        cgnat_suspected: up.map(|u| u.cgnat_suspected).unwrap_or(false),
        tunnel_ready: tunnel.as_ref().map(|t| t.1).unwrap_or(false),
        tunnel_error: tunnel.as_ref().and_then(|t| t.2.clone()),
        tunnel_address: tunnel.map(|t| t.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ifa(n: &str, ip: &str) -> IfAddr {
        IfAddr { name: n.into(), ip: ip.parse().unwrap() }
    }

    #[test]
    fn selects_default_route_ip_and_drops_virtual() {
        let l = [
            ifa("vEthernet (WSL)", "172.27.240.1"),
            ifa("Ethernet", "192.168.1.20"),
            ifa("docker0", "172.17.0.1"),
            ifa("VMware Network Adapter VMnet8", "192.168.56.1"),
            ifa("Wi-Fi", "10.0.0.7"),
            ifa("lo", "127.0.0.1"),
            ifa("Ethernet 2", "169.254.3.4"),
            ifa("Ethernet 3", "172.20.0.5"),
        ];
        assert_eq!(select_lan_ips(&l, Some("192.168.1.20".parse().unwrap())), vec!["192.168.1.20", "10.0.0.7"]);
        // Sin ruta por defecto: solo físicas en rangos domésticos.
        assert_eq!(select_lan_ips(&l, None), vec!["10.0.0.7", "192.168.1.20"]);
        // La primaria se muestra aunque esté en 172.x.
        assert_eq!(select_lan_ips(&[ifa("eth0", "172.20.0.5")], Some("172.20.0.5".parse().unwrap())), vec!["172.20.0.5"]);
        assert!(is_virtual_name("veth1234") && is_virtual_name("br-abcd") && is_virtual_name("virbr0") && is_virtual_name("tun0"));
        assert!(is_virtual_name("Tailscale") && is_virtual_name("ZeroTier One") && is_virtual_name("VirtualBox Host-Only"));
        assert!(!is_virtual_name("Ethernet") && !is_virtual_name("wlp3s0") && !is_virtual_name("enp5s0"));
    }

    #[test]
    fn host_info_tolerates_missing_fields() {
        let h: HostInfo = serde_json::from_str(r#"{"port":16261}"#).unwrap();
        assert_eq!(h.port, 16261);
        assert!(h.public_ip.is_none() && h.lan_ips.is_empty() && !h.server_password_required);
    }
}
