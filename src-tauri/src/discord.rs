//! Avisos en Discord (webhook) cuando un servidor abre, cierra o se cae.
//!
//! Cada servidor guarda su propio webhook en `config.json` (permisos 0600). La interfaz nunca recibe
//! la dirección completa, solo si hay una y sus últimos caracteres.

use crate::commands::AppState;
use crate::process::ServerStatus;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tauri::{AppHandle, Manager};

type Res<T> = Result<T, String>;

const HOSTS: [&str; 4] = ["discord.com", "discordapp.com", "ptb.discord.com", "canary.discord.com"];
const COLOR_OPEN: u32 = 0x3BA55D;
const COLOR_CLOSE: u32 = 0x747F8D;
const COLOR_CRASH: u32 = 0xED4245;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DiscordConf {
    pub webhook: String,
    pub on_open: bool,
    pub on_close: bool,
    pub on_crash: bool,
}

impl Default for DiscordConf {
    fn default() -> Self {
        DiscordConf { webhook: String::new(), on_open: true, on_close: true, on_crash: true }
    }
}

/// Lo que ve la interfaz (sin la dirección completa del webhook).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordView {
    pub has_webhook: bool,
    /// Últimos caracteres del webhook, para reconocerlo.
    pub hint: String,
    pub on_open: bool,
    pub on_close: bool,
    pub on_crash: bool,
}

pub fn view(c: &DiscordConf) -> DiscordView {
    let n = c.webhook.chars().count();
    DiscordView {
        has_webhook: !c.webhook.is_empty(),
        hint: if n > 0 { c.webhook.chars().skip(n.saturating_sub(6)).collect() } else { String::new() },
        on_open: c.on_open,
        on_close: c.on_close,
        on_crash: c.on_crash,
    }
}

/// Valida la dirección de un webhook de Discord (solo https y los dominios de Discord).
pub fn validate_webhook(url: &str) -> Res<String> {
    let u = url.trim();
    let rest = u
        .strip_prefix("https://")
        .ok_or("La dirección del webhook debe empezar por https://")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let mut parts = path.trim_end_matches('/').split('/');
    let ok = HOSTS.contains(&host)
        && parts.next() == Some("api")
        && parts.next() == Some("webhooks")
        && parts.next().map(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())).unwrap_or(false)
        && parts.next().map(|s| !s.is_empty()).unwrap_or(false);
    if !ok {
        return Err("No parece un webhook de Discord (https://discord.com/api/webhooks/…)".into());
    }
    Ok(u.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Open,
    Close,
    Crash,
}

/// Cuerpo JSON del mensaje (un «embed» con el nombre del servidor y la dirección para entrar).
pub fn build_payload(kind: Kind, server: &str, game: &str, address: Option<&str>, detail: Option<&str>) -> serde_json::Value {
    let (title, color) = match kind {
        Kind::Open => (format!("🟢 {server} está abierto"), COLOR_OPEN),
        Kind::Close => (format!("⚪ {server} cerró"), COLOR_CLOSE),
        Kind::Crash => (format!("🔴 {server} se cayó"), COLOR_CRASH),
    };
    let mut fields = vec![serde_json::json!({ "name": "Juego", "value": game, "inline": true })];
    if kind == Kind::Open {
        let v = match address {
            Some(a) => format!("`{a}`"),
            None => "No se pudo averiguar la dirección; pídesela a quien aloja.".to_string(),
        };
        fields.push(serde_json::json!({ "name": "Dirección para entrar", "value": v, "inline": true }));
    }
    let mut embed = serde_json::json!({
        "title": title,
        "color": color,
        "fields": fields,
        "timestamp": chrono::Utc::now().to_rfc3339(),
        "footer": { "text": "ServerHub" },
    });
    if let Some(d) = detail.filter(|d| !d.is_empty()) {
        embed["description"] = serde_json::Value::String(d.chars().take(300).collect());
    }
    // Sin menciones: el mensaje nunca avisa a @everyone.
    serde_json::json!({ "username": "ServerHub", "allowed_mentions": { "parse": [] }, "embeds": [embed] })
}

async fn post(webhook: &str, body: &serde_json::Value) -> Res<()> {
    let c = reqwest::Client::builder().timeout(Duration::from_secs(10)).build().map_err(|e| e.to_string())?;
    let r = c.post(webhook).json(body).send().await.map_err(|e| format!("No se pudo contactar con Discord: {e}"))?;
    let st = r.status();
    if st.is_success() {
        return Ok(());
    }
    Err(match st.as_u16() {
        401 | 404 => "Discord no reconoce ese webhook (¿se borró?)".to_string(),
        429 => "Discord pidió esperar (demasiados avisos seguidos)".to_string(),
        c => format!("Discord respondió con el error {c}"),
    })
}

/// Dirección para entrar: la del túnel de playit o IP pública + puerto.
async fn address_for(app: &AppHandle, id: &str) -> Option<String> {
    let st = app.state::<AppState>();
    let inst = st.store.read(|c| c.instance(id).cloned()).ok()?;
    let p = st.registry.get(&inst.provider).ok()?;
    // El túnel puede tardar unos segundos en estar listo: se espera un poco.
    for _ in 0..6 {
        let info = crate::hostinfo::collect(p, &inst, "", true, true).await?;
        if let Some(t) = info.tunnel_address.clone().filter(|_| info.tunnel_ready) {
            return Some(t);
        }
        if info.tunnel_address.is_none() {
            return info.public_ip.map(|ip| format!("{ip}:{}", info.port));
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    None
}

fn conf_of(app: &AppHandle, id: &str) -> Option<DiscordConf> {
    let c = app.state::<AppState>().store.read(|c| c.discord.get(id).cloned())?;
    (!c.webhook.is_empty()).then_some(c)
}

/// Se llama cuando cambia el estado de un servidor de esta PC.
pub fn on_status(app: &AppHandle, id: &str, st: ServerStatus) {
    let Some(conf) = conf_of(app, id) else { return };
    let procs = app.state::<AppState>().procs.clone();
    let kind = match st {
        // Un servidor recuperado al reiniciar ServerHub ya estaba abierto: no se avisa otra vez.
        ServerStatus::Running if conf.on_open && !procs.is_reattached(id) => Kind::Open,
        ServerStatus::Stopped if conf.on_close && procs.reached_running(id) => Kind::Close,
        ServerStatus::Crashed if conf.on_crash => Kind::Crash,
        _ => return,
    };
    let detail = (kind == Kind::Crash).then(|| procs.failure(id).map(|f| f.message)).flatten();
    let (app, id) = (app.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let Some((name, game)) = state.store.read(|c| {
            let i = c.instance(&id).ok()?;
            let g = state.registry.get(&i.provider).map(|p| p.display_name().to_string()).unwrap_or_default();
            Some((i.name.clone(), g))
        }) else {
            return;
        };
        let address = if kind == Kind::Open { address_for(&app, &id).await } else { None };
        let body = build_payload(kind, &name, &game, address.as_deref(), detail.as_deref());
        if let Err(e) = post(&conf.webhook, &body).await {
            state.procs.log(&id, &format!("[ServerHub] Aviso de Discord no enviado: {e}"));
        }
    });
}

#[tauri::command]
pub fn get_discord(s: tauri::State<'_, AppState>, id: String) -> Res<DiscordView> {
    s.store.read(|c| c.instance(&id).map(|_| view(&c.discord.get(&id).cloned().unwrap_or_default())))
}

/// Guarda los ajustes. `webhook`: `None` conserva el actual; cadena vacía lo quita.
#[tauri::command]
pub fn set_discord(
    s: tauri::State<'_, AppState>,
    id: String,
    webhook: Option<String>,
    on_open: bool,
    on_close: bool,
    on_crash: bool,
) -> Res<DiscordView> {
    let new_hook = match webhook.as_deref().map(str::trim) {
        Some("") => Some(String::new()),
        Some(u) => Some(validate_webhook(u)?),
        None => None,
    };
    s.store.write(|c| {
        c.instance(&id)?;
        let e = c.discord.entry(id.clone()).or_default();
        if let Some(h) = new_hook {
            e.webhook = h;
        }
        e.on_open = on_open;
        e.on_close = on_close;
        e.on_crash = on_crash;
        let v = view(e);
        if e.webhook.is_empty() {
            c.discord.remove(&id);
        }
        Ok(v)
    })
}

/// Envía un mensaje de prueba. `webhook` vacío usa el guardado.
#[tauri::command]
pub async fn test_discord(s: tauri::State<'_, AppState>, id: String, webhook: Option<String>) -> Res<()> {
    let (name, game, saved) = s.store.read(|c| {
        let i = c.instance(&id)?;
        let g = s.registry.get(&i.provider).map(|p| p.display_name().to_string()).unwrap_or_default();
        Ok::<_, String>((i.name.clone(), g, c.discord.get(&id).map(|d| d.webhook.clone()).unwrap_or_default()))
    })?;
    let hook = match webhook.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
        Some(w) => validate_webhook(w)?,
        None if !saved.is_empty() => saved,
        None => return Err("Pega primero la dirección del webhook".into()),
    };
    let mut body = build_payload(Kind::Open, &name, &game, Some("ejemplo.playit.gg:25565"), Some("Mensaje de prueba de ServerHub."));
    body["embeds"][0]["title"] = serde_json::Value::String(format!("✅ Prueba: {name}"));
    post(&hook, &body).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_validation() {
        assert!(validate_webhook("https://discord.com/api/webhooks/123456/abcDEF-_x").is_ok());
        assert!(validate_webhook("  https://canary.discord.com/api/webhooks/1/a/ ").is_ok());
        assert!(validate_webhook("http://discord.com/api/webhooks/1/a").is_err());
        assert!(validate_webhook("https://evil.com/api/webhooks/1/a").is_err());
        assert!(validate_webhook("https://discord.com.evil.com/api/webhooks/1/a").is_err());
        assert!(validate_webhook("https://discord.com/api/webhooks/abc/a").is_err());
        assert!(validate_webhook("https://discord.com/api/webhooks/1").is_err());
        assert!(validate_webhook("").is_err());
    }

    #[test]
    fn payload_has_address_and_no_mentions() {
        let p = build_payload(Kind::Open, "Mi mundo", "Terraria", Some("1.2.3.4:7777"), None);
        let s = p.to_string();
        assert!(s.contains("1.2.3.4:7777") && s.contains("Mi mundo está abierto"));
        assert_eq!(p["allowed_mentions"]["parse"].as_array().unwrap().len(), 0);
        let c = build_payload(Kind::Crash, "X", "G", None, Some("motivo"));
        assert!(c["embeds"][0]["description"] == "motivo" && !c.to_string().contains("Dirección"));
    }

    #[test]
    fn view_hides_webhook() {
        let c = DiscordConf { webhook: "https://discord.com/api/webhooks/1/SECRETabcdef".into(), ..Default::default() };
        let v = view(&c);
        assert!(v.has_webhook && v.hint == "abcdef");
        assert!(!serde_json::to_string(&v).unwrap().contains("SECRET"));
    }
}
