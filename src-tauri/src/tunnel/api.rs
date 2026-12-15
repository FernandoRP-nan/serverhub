//! Cliente mínimo de la API HTTP de playit.gg (la misma que usa el agente oficial).
//! Todas las llamadas son `POST` con cuerpo JSON y respuesta `{"status": "success|fail|error", "data": ...}`.
//! La autenticación es `Authorization: Agent-Key <secreto>`. Ver `docs/playit-notes.md`.

use serde_json::{json, Value};
use std::time::Duration;

const BASE: &str = "https://api.playit.gg";
pub const AGENT_VERSION: &str = concat!("serverhub ", env!("CARGO_PKG_VERSION"));

/// Resultado de interpretar la envoltura de la API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiErr {
    /// `status: fail`: error propio del endpoint (p. ej. `CodeExpired`, `RequiresPlayitPremium`).
    Fail(String),
    /// `status: error`: error genérico (validación, autenticación…).
    Error(String),
    /// Red, HTTP o JSON ilegible.
    Transport(String),
}

impl std::fmt::Display for ApiErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiErr::Fail(m) => write!(f, "playit.gg respondió: {m}"),
            ApiErr::Error(m) => write!(f, "playit.gg devolvió un error: {m}"),
            ApiErr::Transport(m) => write!(f, "No se pudo hablar con playit.gg: {m}"),
        }
    }
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Interpreta `{"status":..., "data":...}` y devuelve `data` si fue un éxito.
pub fn parse_envelope(text: &str) -> Result<Value, ApiErr> {
    let v: Value = serde_json::from_str(text).map_err(|e| ApiErr::Transport(format!("respuesta no válida ({e})")))?;
    let data = v.get("data").cloned().unwrap_or(Value::Null);
    match v.get("status").and_then(Value::as_str) {
        Some("success") => Ok(data),
        Some("fail") => Err(ApiErr::Fail(value_text(&data))),
        Some("error") => {
            let kind = data.get("type").and_then(Value::as_str).unwrap_or("");
            let msg = data.get("message").map(value_text).unwrap_or_default();
            Err(ApiErr::Error(if kind.is_empty() { msg } else { format!("{kind}: {msg}") }))
        }
        _ => Err(ApiErr::Transport("respuesta sin estado".into())),
    }
}

pub struct PlayitApi {
    http: reqwest::Client,
    secret: Option<String>,
}

impl PlayitApi {
    pub fn new(secret: Option<String>) -> Self {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().unwrap_or_default();
        PlayitApi { http, secret }
    }

    async fn call(&self, path: &str, body: Value) -> Result<Value, ApiErr> {
        let mut req = self.http.post(format!("{BASE}{path}")).json(&body);
        if let Some(s) = &self.secret {
            req = req.header("Authorization", format!("Agent-Key {}", s.trim()));
        }
        let resp = req.send().await.map_err(|e| ApiErr::Transport(e.without_url().to_string()))?;
        if resp.status().as_u16() == 429 {
            return Err(ApiErr::Transport("demasiadas peticiones; espera un momento".into()));
        }
        let text = resp.text().await.map_err(|e| ApiErr::Transport(e.without_url().to_string()))?;
        parse_envelope(&text)
    }

    /// Registra el código de vinculación. Devuelve el estado: `WaitingForUserVisit | WaitingForUser | UserAccepted | UserRejected`.
    pub async fn claim_setup(&self, code: &str) -> Result<String, ApiErr> {
        let d = self.call("/claim/setup", json!({"code": code, "agent_type": "self-managed", "version": AGENT_VERSION})).await?;
        Ok(value_text(&d))
    }

    /// Cambia un código aprobado por el secreto del agente.
    pub async fn claim_exchange(&self, code: &str) -> Result<String, ApiErr> {
        let d = self.call("/claim/exchange", json!({"code": code})).await?;
        parse_secret(&d).ok_or_else(|| ApiErr::Transport("la respuesta no trae la clave del agente".into()))
    }

    pub async fn agent_id(&self) -> Result<String, ApiErr> {
        let d = self.call("/v1/agents/rundata", json!({})).await?;
        d.get("agent_id").and_then(Value::as_str).map(str::to_string).ok_or_else(|| ApiErr::Transport("sin agent_id".into()))
    }

    pub async fn list_tunnels(&self) -> Result<Vec<TunnelSummary>, ApiErr> {
        let d = self.call("/v1/tunnels/list", json!({})).await?;
        Ok(parse_tunnels(&d))
    }

    pub async fn create_tunnel(&self, agent_id: &str, name: &str) -> Result<String, ApiErr> {
        // Primero solo `local_ip`; si el esquema exigiera el resto de campos, se reintenta con todos.
        match self.call("/v1/tunnels/create", create_body(agent_id, name, false)).await {
            Ok(d) => created_id(&d),
            Err(ApiErr::Fail(f)) if f.contains("InvalidTunnelConfig") => {
                created_id(&self.call("/v1/tunnels/create", create_body(agent_id, name, true)).await?)
            }
            Err(e) => Err(e),
        }
    }
}

fn created_id(d: &Value) -> Result<String, ApiErr> {
    d.get("id").and_then(Value::as_str).map(str::to_string).ok_or_else(|| ApiErr::Transport("la creación no devolvió el id del túnel".into()))
}

pub fn parse_secret(d: &Value) -> Option<String> {
    d.get("secret_key").and_then(Value::as_str).map(str::to_string).filter(|s| !s.is_empty())
}

/// Cuerpo de `POST /v1/tunnels/create`: dos puertos UDP consecutivos hacia 127.0.0.1 del PC con el agente.
/// Sin `local_port`, el agente reenvía a la misma cifra del puerto público (y +1 para el segundo).
pub fn create_body(agent_id: &str, name: &str, full_config: bool) -> Value {
    let mut fields = vec![json!({"name": "local_ip", "value": "127.0.0.1"})];
    if full_config {
        fields.push(json!({"name": "local_port", "value": ""}));
        fields.push(json!({"name": "proxy_protocol", "value": ""}));
    }
    json!({
        "ports": {"type": "custom-udp", "details": 2},
        "origin": {"type": "agent", "data": {"agent_id": agent_id, "config": {"fields": fields}}},
        "enabled": true,
        "alloc": null,
        "name": name,
        "firewall_id": null,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelSummary {
    pub id: String,
    pub name: String,
    pub port_type: String,
    pub port_count: u16,
    /// IPv4 numérica (preferida) o nombre de host del túnel; `None` mientras playit asigna el puerto.
    pub host: Option<String>,
    pub hostname: Option<String>,
    pub port: Option<u16>,
    pub offline: Vec<String>,
}

pub fn parse_tunnels(d: &Value) -> Vec<TunnelSummary> {
    d.get("tunnels").and_then(Value::as_array).map(|a| a.iter().filter_map(parse_tunnel).collect()).unwrap_or_default()
}

pub fn parse_tunnel(t: &Value) -> Option<TunnelSummary> {
    let id = t.get("id")?.as_str()?.to_string();
    let allocs = t.get("public_allocations").and_then(Value::as_array).cloned().unwrap_or_default();
    let alloc = allocs
        .iter()
        .find(|a| a.get("type").and_then(Value::as_str) == Some("PortAllocation"))
        .and_then(|a| a.get("details"));
    let port = alloc.and_then(|a| a.get("port")).and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok());
    let ip = alloc.and_then(|a| a.get("ip")).and_then(Value::as_str).filter(|s| s.parse::<std::net::Ipv4Addr>().is_ok());
    let hostname = alloc.and_then(|a| a.get("auto_domain")).and_then(Value::as_str).or_else(|| alloc.and_then(|a| a.get("ip_hostname")).and_then(Value::as_str));
    // `connect_addresses` (addr4 / ip4) es lo que playit enseña como dirección de conexión.
    let from_connect = t.get("connect_addresses").and_then(Value::as_array).and_then(|a| {
        a.iter().find_map(|c| match c.get("type").and_then(Value::as_str) {
            Some("addr4") => c.get("value").and_then(|v| v.get("address")).and_then(Value::as_str).and_then(|s| s.rsplit_once(':')).map(|(h, _)| h.to_string()),
            Some("ip4") => c.get("value").and_then(|v| v.get("address")).and_then(Value::as_str).map(str::to_string),
            _ => None,
        })
    });
    let host = ip.map(str::to_string).or(from_connect).or_else(|| hostname.map(str::to_string));
    Some(TunnelSummary {
        id,
        name: t.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
        port_type: t.get("port_type").and_then(Value::as_str).unwrap_or("").to_string(),
        port_count: t.get("port_count").and_then(Value::as_u64).unwrap_or(0) as u16,
        host,
        hostname: hostname.map(str::to_string),
        port,
        offline: t.get("offline_reasons").and_then(Value::as_array).map(|a| a.iter().map(value_text).collect()).unwrap_or_default(),
    })
}

/// Traduce un motivo `offline_reasons` o un `fail` de creación a un texto para el usuario.
pub fn explain(reason: &str) -> String {
    match reason.trim_matches('"') {
        "RequiresPlayitPremium" | "PublicPortRequiresPlayitPremium" | "RegionRequiresPlayitPremium" => "tu plan gratuito de playit no permite este túnel (requiere Premium)".into(),
        "RequiresVerifiedAccount" => "tu cuenta de playit debe verificar el correo antes de crear túneles".into(),
        "OverPortLimit" | "AccountPortLimitReached" => "tu cuenta de playit alcanzó el límite de puertos del plan".into(),
        "RanOutOfPorts" => "playit se quedó sin puertos libres en la región; inténtalo más tarde".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_success_fail_error() {
        assert_eq!(parse_envelope(r#"{"status":"success","data":"WaitingForUserVisit"}"#).unwrap(), json!("WaitingForUserVisit"));
        assert_eq!(parse_envelope(r#"{"status":"fail","data":"CodeNotFound"}"#), Err(ApiErr::Fail("CodeNotFound".into())));
        assert_eq!(
            parse_envelope(r#"{"status":"error","data":{"type":"auth","message":"AuthRequired"}}"#),
            Err(ApiErr::Error("auth: AuthRequired".into()))
        );
        assert!(matches!(parse_envelope("<html>"), Err(ApiErr::Transport(_))));
    }

    #[test]
    fn secret_from_exchange() {
        let d = parse_envelope(r#"{"status":"success","data":{"secret_key":"0123abcd"}}"#).unwrap();
        assert_eq!(parse_secret(&d).as_deref(), Some("0123abcd"));
        assert_eq!(parse_secret(&json!({})), None);
    }

    #[test]
    fn create_body_shape() {
        let b = create_body("agent-1", "serverhub-g1", false);
        assert_eq!(b["ports"], json!({"type": "custom-udp", "details": 2}));
        assert_eq!(b["origin"]["type"], "agent");
        assert_eq!(b["origin"]["data"]["agent_id"], "agent-1");
        assert_eq!(b["origin"]["data"]["config"]["fields"], json!([{"name": "local_ip", "value": "127.0.0.1"}]));
        assert_eq!(b["name"], "serverhub-g1");
        assert_eq!(create_body("a", "n", true)["origin"]["data"]["config"]["fields"].as_array().unwrap().len(), 3);
    }

    const LIST: &str = r#"{"status":"success","data":{"tunnels":[
      {"id":"11111111-1111-1111-1111-111111111111","name":"otro","port_type":"tcp","port_count":1,"public_allocations":[],"connect_addresses":[],"offline_reasons":["OriginNotSet"]},
      {"id":"22222222-2222-2222-2222-222222222222","name":"serverhub-g1","port_type":"udp","port_count":2,
       "public_allocations":[{"type":"PortAllocation","details":{"alloc_id":"33333333-3333-3333-3333-333333333333","ip_region":"global","ip_hostname":"ex-1.joinmc.link","auto_domain":"ex-1.gl.joinmc.link","ip":"203.0.113.9","port":10233,"port_count":2,"port_type":"udp"}}],
       "connect_addresses":[{"type":"addr4","value":{"address":"203.0.113.9:10233","source":{"resource":"port-allocation","id":"33333333-3333-3333-3333-333333333333"}}}],
       "offline_reasons":null}]}}"#;

    #[test]
    fn parses_tunnel_list() {
        let d = parse_envelope(LIST).unwrap();
        let t = parse_tunnels(&d);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].port, None);
        assert_eq!(t[0].offline, vec!["OriginNotSet"]);
        let m = &t[1];
        assert_eq!((m.name.as_str(), m.port_type.as_str(), m.port_count), ("serverhub-g1", "udp", 2));
        assert_eq!(m.host.as_deref(), Some("203.0.113.9"));
        assert_eq!(m.port, Some(10233));
        assert_eq!(m.hostname.as_deref(), Some("ex-1.gl.joinmc.link"));
        assert!(m.offline.is_empty());
    }

    #[test]
    fn host_falls_back_to_connect_address_and_hostname() {
        let t = parse_tunnel(&json!({"id":"x","connect_addresses":[{"type":"addr4","value":{"address":"198.51.100.4:2000"}}]})).unwrap();
        assert_eq!(t.host.as_deref(), Some("198.51.100.4"));
        let t = parse_tunnel(&json!({"id":"x","public_allocations":[{"type":"PortAllocation","details":{"ip":"2001:db8::1","port":5,"auto_domain":"h.example"}}]})).unwrap();
        assert_eq!((t.host.as_deref(), t.port), (Some("h.example"), Some(5)));
    }

    #[test]
    fn explains_known_reasons() {
        assert!(explain("RequiresPlayitPremium").contains("Premium"));
        assert_eq!(explain("Cosa"), "Cosa");
    }
}
