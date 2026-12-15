//! Datos para que otros jugadores se unan al servidor que hospedas: IP pública, IPs de la red local,
//! puertos y si hay contraseña. La contraseña en sí nunca se publica en la nube.

use crate::models::ServerInstance;
use crate::providers::GameProvider;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// El servidor ya mostró su línea de "listo" (se puede entrar).
    #[serde(default)]
    pub ready: bool,
    /// Resultado del UPnP de ServerHub: "ok" | "failed" | "unavailable" (`None` = aún no se intentó).
    #[serde(default)]
    pub upnp_status: Option<String>,
    /// IP externa que declara el router.
    #[serde(default)]
    pub gateway_external_ip: Option<String>,
    /// Posible CGNAT / doble NAT: los amigos no podrán conectarse directamente.
    #[serde(default)]
    pub cgnat_suspected: bool,
    /// Firewall del anfitrión: "allowed" | "blocked" | "unknown".
    #[serde(default)]
    pub firewall_status: Option<String>,
}

pub const STEAM_HINT: &str = "También puedes invitar desde Steam: Shift+Tab → amigos → Invitar a la partida.";

/// Direcciones IPv4 útiles de la red local: sin loopback, sin link-local, sin 0.0.0.0.
pub fn lan_ipv4(addrs: impl IntoIterator<Item = IpAddr>) -> Vec<String> {
    let mut out: Vec<String> = addrs
        .into_iter()
        .filter_map(|a| match a {
            IpAddr::V4(v) if !v.is_loopback() && !v.is_link_local() && !v.is_unspecified() && !v.is_broadcast() => Some(v.to_string()),
            _ => None,
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn local_lan_ips() -> Vec<String> {
    lan_ipv4(if_addrs::get_if_addrs().unwrap_or_default().into_iter().filter(|i| !i.is_loopback()).map(|i| i.ip()))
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
    let public_ip = if with_public_ip { public_ip().await } else { None };
    let up = crate::netdiag::get(&inst.id);
    Some(HostInfo {
        host_name: host_name.to_string(),
        public_ip,
        lan_ips: local_lan_ips(),
        port: c.port,
        udp_port: c.udp_port,
        server_password_required: !c.password.is_empty(),
        public_name: c.public_name,
        upnp_enabled: c.upnp,
        steam_hint: STEAM_HINT.to_string(),
        ready,
        upnp_status: up.as_ref().map(|u| u.status.clone()),
        gateway_external_ip: up.as_ref().and_then(|u| u.gateway_external_ip.clone()),
        firewall_status: up.as_ref().and_then(|u| u.firewall.clone()),
        cgnat_suspected: up.map(|u| u.cgnat_suspected).unwrap_or(false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_filter_drops_loopback_and_linklocal() {
        let ips: Vec<IpAddr> = ["127.0.0.1", "192.168.1.20", "169.254.3.4", "10.0.0.5", "0.0.0.0", "::1", "fe80::1", "192.168.1.20"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        assert_eq!(lan_ipv4(ips), vec!["10.0.0.5", "192.168.1.20"]);
    }

    #[test]
    fn host_info_tolerates_missing_fields() {
        let h: HostInfo = serde_json::from_str(r#"{"port":16261}"#).unwrap();
        assert_eq!(h.port, 16261);
        assert!(h.public_ip.is_none() && h.lan_ips.is_empty() && !h.server_password_required);
    }
}
