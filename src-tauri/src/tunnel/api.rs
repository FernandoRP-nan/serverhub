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

impl ApiErr {
    /// La clave del agente no existe o fue revocada (HTTP 401, `type: auth`).
    pub fn is_auth(&self) -> bool {
        matches!(self, ApiErr::Error(m) if m.contains("HTTP 401") || m.contains("auth:") || m.contains("InvalidAgentKey"))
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

/// Destino de las líneas de diagnóstico (endpoint, estado HTTP y error; nunca la clave).
pub type LogFn = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

pub struct PlayitApi {
    http: reqwest::Client,
    secret: Option<String>,
    log: LogFn,
}

impl PlayitApi {
    pub fn new(secret: Option<String>, log: LogFn) -> Self {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().unwrap_or_default();
        PlayitApi { http, secret, log }
    }

    fn say(&self, line: &str) {
        eprintln!("{line}");
        (self.log)(line);
    }

    async fn call(&self, path: &str, body: Value) -> Result<Value, ApiErr> {
        let mut req = self.http.post(format!("{BASE}{path}")).json(&body);
        if let Some(s) = &self.secret {
            req = req.header("Authorization", format!("Agent-Key {}", s.trim()));
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                let m = e.without_url().to_string();
                self.say(&format!("[ServerHub] playit {path}: sin respuesta ({m})"));
                return Err(ApiErr::Transport(format!("{path}: {m}")));
            }
        };
        let code = resp.status().as_u16();
        if code == 429 {
            self.say(&format!("[ServerHub] playit {path}: HTTP 429"));
            return Err(ApiErr::Transport("demasiadas peticiones; espera un momento".into()));
        }
        let text = resp.text().await.map_err(|e| ApiErr::Transport(format!("{path}: {}", e.without_url())))?;
        let res = parse_envelope(&text).map_err(|e| match e {
            ApiErr::Error(m) => ApiErr::Error(format!("{path} (HTTP {code}): {m}")),
            ApiErr::Transport(m) => ApiErr::Transport(format!("{path} (HTTP {code}): {m}")),
            f => f,
        });
        match &res {
            // El cuerpo de un éxito puede llevar la clave del agente: no se registra.
            Ok(_) => self.say(&format!("[ServerHub] playit {path}: HTTP {code} ok")),
            Err(e) => {
                let body: String = text.chars().take(300).collect();
                self.say(&format!("[ServerHub] playit {path}: HTTP {code} error: {e} | {body}"));
            }
        }
        res
    }

    /// Registra el código de vinculación. Devuelve el estado: `WaitingForUserVisit | WaitingForUser | UserAccepted | UserRejected`.
    pub async fn claim_setup(&self, code: &str) -> Result<String, ApiErr> {
        let d = self.call("/claim/setup", claim_setup_body(code)).await?;
        Ok(value_text(&d))
    }

    /// Cambia un código aprobado por el secreto del agente.
    pub async fn claim_exchange(&self, code: &str) -> Result<String, ApiErr> {
        let d = self.call("/claim/exchange", claim_exchange_body(code)).await?;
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

    pub async fn create_tunnel(&self, agent_id: &str, name: &str, proto: &str, count: u16) -> Result<String, ApiErr> {
        created_id(&self.call("/tunnels/create", create_body(agent_id, name, proto, count)).await?)
    }

    /// Apunta el origen del túnel a `agent_id` (`ReqTunnelsUpdate` de playit-agent).
    pub async fn update_tunnel_origin(&self, tunnel_id: &str, agent_id: &str) -> Result<(), ApiErr> {
        self.call("/tunnels/update", update_body(tunnel_id, agent_id)).await.map(|_| ())
    }

    pub async fn delete_tunnel(&self, tunnel_id: &str) -> Result<(), ApiErr> {
        self.call("/tunnels/delete", json!({"tunnel_id": tunnel_id})).await.map(|_| ())
    }
}

/// Cuerpo de `POST /tunnels/update`: mismo agente con otra identidad, misma IP local, puerto local por defecto.
pub fn update_body(tunnel_id: &str, agent_id: &str) -> Value {
    json!({"tunnel_id": tunnel_id, "local_ip": "127.0.0.1", "local_port": null, "agent_id": agent_id, "enabled": true})
}

/// `ReqClaimSetup { code, agent_type: ClaimAgentType::SelfManaged ("self-managed"), version }` de playit-agent.
pub fn claim_setup_body(code: &str) -> Value {
    json!({"code": code, "agent_type": "self-managed", "version": AGENT_VERSION})
}

/// `ReqClaimExchange { code }` de playit-agent.
pub fn claim_exchange_body(code: &str) -> Value {
    json!({"code": code})
}

fn created_id(d: &Value) -> Result<String, ApiErr> {
    d.get("id").and_then(Value::as_str).map(str::to_string).ok_or_else(|| ApiErr::Transport("la creación no devolvió el id del túnel".into()))
}

pub fn parse_secret(d: &Value) -> Option<String> {
    d.get("secret_key").and_then(Value::as_str).map(str::to_string).filter(|s| !s.is_empty())
}

/// Cuerpo de `POST /tunnels/create` (`ReqTunnelsCreate` de playit-agent más `tunnel_description`, que la API
/// actual exige para túneles sin tipo; comprobado contra la API real). `/v1/tunnels/create` rechaza el cuerpo
/// con «failed to parse body». Dos puertos UDP consecutivos hacia 127.0.0.1 del PC con el agente; sin
/// `local_port`, el agente reenvía a la misma cifra del puerto público (y +1 para el segundo).
pub fn create_body(agent_id: &str, name: &str, proto: &str, count: u16) -> Value {
    json!({
        "name": name,
        "tunnel_type": null,
        "tunnel_description": "ServerHub",
        "port_type": proto,
        "port_count": count,
        "origin": {"type": "agent", "data": {"agent_id": agent_id, "local_ip": "127.0.0.1", "local_port": null}},
        "enabled": true,
        "alloc": null,
        "firewall_id": null,
        "proxy_protocol": null,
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
    /// Agente al que está atado el origen del túnel (si el origen es un agente).
    pub origin_agent_id: Option<String>,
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
        origin_agent_id: t
            .get("origin")
            .and_then(|o| o.get("details").or_else(|| o.get("data")))
            .and_then(|d| d.get("agent_id"))
            .and_then(Value::as_str)
            .map(str::to_string),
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

    // Cuerpos derivados a mano de los `#[derive(Serialize)]` de playit-agent 2.1.0
    // (packages/api_client/src/api.rs): ReqClaimSetup, ReqClaimExchange y ReqTunnelsCreate
    // (origin AssignedAgentCreate, tag="type", content="data").
    #[test]
    fn bodies_match_playit_agent_serde_structs() {
        let setup: Value = serde_json::from_str(&format!(r#"{{"code":"0a1b2c3d4e","agent_type":"self-managed","version":"{AGENT_VERSION}"}}"#)).unwrap();
        assert_eq!(claim_setup_body("0a1b2c3d4e"), setup);
        assert_eq!(claim_exchange_body("0a1b2c3d4e"), json!({"code": "0a1b2c3d4e"}));
        let create: Value = serde_json::from_str(
            r#"{"name":"serverhub-g1","tunnel_type":null,"tunnel_description":"ServerHub","port_type":"udp","port_count":2,
                "origin":{"type":"agent","data":{"agent_id":"6f1d1c0e-0000-4000-8000-000000000001","local_ip":"127.0.0.1","local_port":null}},
                "enabled":true,"alloc":null,"firewall_id":null,"proxy_protocol":null}"#,
        )
        .unwrap();
        assert_eq!(create_body("6f1d1c0e-0000-4000-8000-000000000001", "serverhub-g1", "udp", 2), create);
        let tcp = create_body("a", "n", "tcp", 1);
        assert_eq!((tcp["port_type"].as_str(), tcp["port_count"].as_u64()), (Some("tcp"), Some(1)));
        assert_eq!(json!({}), serde_json::from_str::<Value>("{}").unwrap()); // ReqAgentsRundataV1 / ReqTunnelsListV1 son structs vacíos
    }

    #[test]
    fn create_body_shape() {
        let b = create_body("agent-1", "serverhub-g1", "udp", 2);
        assert_eq!((b["port_type"].as_str(), b["port_count"].as_u64()), (Some("udp"), Some(2)));
        assert_eq!(b["origin"]["type"], "agent");
        assert_eq!(b["origin"]["data"]["agent_id"], "agent-1");
        assert_eq!(b["origin"]["data"]["local_ip"], "127.0.0.1");
        assert_eq!(b["name"], "serverhub-g1");
        assert!(b["tunnel_type"].is_null() && b["tunnel_description"].is_string());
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
    fn origin_agent_from_details() {
        let t = parse_tunnel(&json!({"id":"x","origin":{"type":"agent","details":{"agent_id":"a-1","name":"from-key"}}})).unwrap();
        assert_eq!(t.origin_agent_id.as_deref(), Some("a-1"));
        assert_eq!(parse_tunnel(&json!({"id":"x"})).unwrap().origin_agent_id, None);
        assert_eq!(update_body("t", "a")["agent_id"], "a");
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
