//! Panel de jugadores: quién está conectado, y expulsar, bloquear, dar permisos de administrador
//! y manejar la lista blanca sin escribir comandos. Cada juego traduce la acción a su comando.
//!
//! - Minecraft Java: `kick`, `ban`, `pardon`, `op`, `deop`, `whitelist …` (listas en los `.json` del servidor).
//! - Minecraft Bedrock: `kick`, `op`, `deop`, `allowlist …` (no tiene comando de bloqueo).
//! - Terraria: `kick` y `ban`; los bloqueos se quitan editando `banlist.txt` con el servidor detenido.
//! - Project Zomboid: `kickuser`, `banuser`, `unbanuser`, `setaccesslevel`, `addusertowhitelist`…
//!
//! Los conectados se siguen leyendo la consola (entradas y salidas) y se corrigen con el comando de lista.

use crate::commands::AppState;
use crate::models::ServerInstance;
use crate::process::ServerStatus;
use crate::providers::common::world_dir;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use tauri::State;

type Res<T> = Result<T, String>;

const MAX_NAME: usize = 48;
const MAX_REASON: usize = 120;
const MAX_ONLINE: usize = 500;

// ---------- qué admite cada juego ----------

#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Caps {
    pub kick: bool,
    pub ban: bool,
    pub unban: bool,
    pub op: bool,
    pub whitelist: bool,
    /// Se puede encender y apagar la lista blanca desde aquí.
    pub whitelist_toggle: bool,
}

pub fn caps(game: &str) -> Caps {
    match game {
        "minecraft" => Caps { kick: true, ban: true, unban: true, op: true, whitelist: true, whitelist_toggle: true },
        "bedrock" => Caps { kick: true, ban: false, unban: false, op: true, whitelist: true, whitelist_toggle: false },
        "terraria" => Caps { kick: true, ban: true, unban: true, op: false, whitelist: false, whitelist_toggle: false },
        "zomboid" => Caps { kick: true, ban: true, unban: true, op: true, whitelist: true, whitelist_toggle: false },
        _ => Caps::default(),
    }
}

fn note(game: &str) -> &'static str {
    match game {
        "minecraft" => "En Minecraft la lista blanca se activa con el interruptor de abajo. Un jugador sin permisos de administrador no puede usar comandos.",
        "bedrock" => "Bedrock no tiene comando para bloquear jugadores. La lista blanca (allowlist) solo actúa si «allow-list» está activo en los ajustes del servidor. Los administradores no se pueden listar desde aquí.",
        "terraria" => "Terraria no tiene lista blanca ni administradores por jugador (se usa la contraseña del servidor). Los bloqueos se quitan con el servidor detenido.",
        "zomboid" => "Project Zomboid guarda las listas en su base de datos: ServerHub aplica las acciones, pero no puede mostrar quién está en la lista blanca ni quién es administrador.",
        _ => "Este juego no admite la gestión de jugadores desde ServerHub.",
    }
}

// ---------- acciones ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Kick,
    Ban,
    Unban,
    Op,
    Deop,
    WlAdd,
    WlRemove,
    WlOn,
    WlOff,
}

impl Action {
    pub fn parse(s: &str) -> Res<Action> {
        Ok(match s {
            "kick" => Action::Kick,
            "ban" => Action::Ban,
            "unban" => Action::Unban,
            "op" => Action::Op,
            "deop" => Action::Deop,
            "wl_add" => Action::WlAdd,
            "wl_remove" => Action::WlRemove,
            "wl_on" => Action::WlOn,
            "wl_off" => Action::WlOff,
            _ => return Err(format!("Acción desconocida: {s}")),
        })
    }

    fn needs_name(self) -> bool {
        !matches!(self, Action::WlOn | Action::WlOff)
    }

    fn allowed(self, c: Caps) -> bool {
        match self {
            Action::Kick => c.kick,
            Action::Ban => c.ban,
            Action::Unban => c.unban,
            Action::Op | Action::Deop => c.op,
            Action::WlAdd | Action::WlRemove => c.whitelist,
            Action::WlOn | Action::WlOff => c.whitelist_toggle,
        }
    }
}

/// Nombre de un jugador: una línea, sin comillas ni barras (no se puede colar otro comando).
pub fn clean_name(name: &str) -> Res<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("Escribe el nombre del jugador.".into());
    }
    if n.chars().count() > MAX_NAME || n.chars().any(|c| c.is_control() || c == '"' || c == '\\' || c == '\'') {
        return Err(format!("Nombre de jugador no válido: {n}"));
    }
    Ok(n.to_string())
}

fn clean_reason(r: Option<&str>) -> String {
    let r: String = r.unwrap_or("").chars().filter(|c| !c.is_control() && *c != '"' && *c != '\\').collect();
    r.trim().chars().take(MAX_REASON).collect()
}

/// Comando de consola de una acción. Terraria no tiene uno para desbloquear (se edita `banlist.txt`).
pub fn command(game: &str, action: Action, name: &str, reason: Option<&str>) -> Res<String> {
    if !action.allowed(caps(game)) {
        return Err("Este juego no admite esa acción.".into());
    }
    let n = if action.needs_name() { clean_name(name)? } else { String::new() };
    let why = clean_reason(reason);
    let with_why = |base: String| if why.is_empty() { base } else { format!("{base} {why}") };
    let cmd = match game {
        "minecraft" => {
            if action.needs_name() && n.contains(' ') {
                return Err(format!("Los nombres de Minecraft: Java no llevan espacios: {n}"));
            }
            match action {
                Action::Kick => with_why(format!("kick {n}")),
                Action::Ban => with_why(format!("ban {n}")),
                Action::Unban => format!("pardon {n}"),
                Action::Op => format!("op {n}"),
                Action::Deop => format!("deop {n}"),
                Action::WlAdd => format!("whitelist add {n}"),
                Action::WlRemove => format!("whitelist remove {n}"),
                Action::WlOn => "whitelist on".into(),
                Action::WlOff => "whitelist off".into(),
            }
        }
        "bedrock" => match action {
            Action::Kick => with_why(format!("kick \"{n}\"")),
            Action::Op => format!("op \"{n}\""),
            Action::Deop => format!("deop \"{n}\""),
            Action::WlAdd => format!("allowlist add \"{n}\""),
            Action::WlRemove => format!("allowlist remove \"{n}\""),
            _ => return Err("Este juego no admite esa acción.".into()),
        },
        "terraria" => match action {
            Action::Kick => format!("kick {n}"),
            Action::Ban => format!("ban {n}"),
            _ => return Err("Para quitar un bloqueo, detén el servidor y bórralo de la lista.".into()),
        },
        "zomboid" => {
            let r = if why.is_empty() { String::new() } else { format!(" -r \"{why}\"") };
            match action {
                Action::Kick => format!("kickuser \"{n}\"{r}"),
                Action::Ban => format!("banuser \"{n}\"{r}"),
                Action::Unban => format!("unbanuser \"{n}\""),
                Action::Op => format!("setaccesslevel \"{n}\" \"admin\""),
                Action::Deop => format!("setaccesslevel \"{n}\" \"none\""),
                Action::WlAdd => format!("addusertowhitelist \"{n}\""),
                Action::WlRemove => format!("removeuserfromwhitelist \"{n}\""),
                _ => return Err("Este juego no admite esa acción.".into()),
            }
        }
        _ => return Err("Este juego no admite la gestión de jugadores.".into()),
    };
    Ok(cmd)
}

fn done_text(action: Action, name: &str) -> String {
    match action {
        Action::Kick => format!("{name} expulsado"),
        Action::Ban => format!("{name} bloqueado"),
        Action::Unban => format!("{name} desbloqueado"),
        Action::Op => format!("{name} ahora es administrador"),
        Action::Deop => format!("{name} ya no es administrador"),
        Action::WlAdd => format!("{name} añadido a la lista blanca"),
        Action::WlRemove => format!("{name} quitado de la lista blanca"),
        Action::WlOn => "Lista blanca activada".into(),
        Action::WlOff => "Lista blanca desactivada".into(),
    }
}

// ---------- listas guardadas en el servidor ----------

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Lists {
    /// `None` = ServerHub no puede consultarla en este juego.
    pub whitelist: Option<Vec<String>>,
    pub ops: Option<Vec<String>>,
    pub banned: Option<Vec<String>>,
}

/// Nombres de un `.json` de Minecraft: `[{"name": "Ana", …}, …]`.
pub fn json_names(text: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else { return vec![] };
    let mut out: Vec<String> = v
        .as_array()
        .map(|a| a.iter().filter_map(|e| e.get("name").and_then(|n| n.as_str()).map(|s| s.to_string())).collect())
        .unwrap_or_default();
    out.sort_by_key(|s| s.to_lowercase());
    out.dedup();
    out
}

/// Líneas de `banlist.txt` de Terraria (sin comentarios ni vacías).
pub fn ban_lines(text: &str) -> Vec<String> {
    text.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| l.to_string()).collect()
}

fn read_names(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path).map(|t| json_names(&t)).unwrap_or_default()
}

pub fn read_lists(game: &str, inst: &ServerInstance) -> Lists {
    let dir = world_dir(inst);
    match game {
        "minecraft" => Lists {
            whitelist: Some(read_names(&dir.join("whitelist.json"))),
            ops: Some(read_names(&dir.join("ops.json"))),
            banned: Some(read_names(&dir.join("banned-players.json"))),
        },
        "bedrock" => Lists { whitelist: Some(read_names(&dir.join("allowlist.json"))), ops: None, banned: None },
        "terraria" => Lists {
            whitelist: None,
            ops: None,
            banned: Some(std::fs::read_to_string(dir.join("banlist.txt")).map(|t| ban_lines(&t)).unwrap_or_default()),
        },
        _ => Lists::default(),
    }
}

/// Quita una línea de `banlist.txt` (Terraria), solo con el servidor detenido.
fn terraria_unban(inst: &ServerInstance, name: &str) -> Res<()> {
    let path = world_dir(inst).join("banlist.txt");
    let text = std::fs::read_to_string(&path).map_err(|_| "No hay lista de bloqueos todavía.".to_string())?;
    let kept: Vec<&str> = text.lines().filter(|l| l.trim() != name).collect();
    if kept.len() == text.lines().count() {
        return Err(format!("{name} no está en la lista de bloqueos."));
    }
    let mut out = kept.join("\n");
    out.push('\n');
    crate::providers::common::write_config_atomic(&path, &out)
}

// ---------- jugadores conectados ----------

#[derive(Default)]
struct Roster {
    names: Vec<String>,
    /// Bedrock: tras «There are N/M players online:» los nombres vienen en la línea siguiente.
    csv_next: bool,
    /// Zomboid: cuántos nombres «-Nombre» quedan por leer tras «Players connected (N):».
    zp_expect: u32,
    /// Terraria: los nombres que llegan como respuesta de `playing` (se aceptan al ver el recuento).
    collect: Option<Vec<String>>,
}

impl Roster {
    fn add(&mut self, name: &str) {
        let n = name.trim();
        if n.is_empty() || n.chars().count() > 64 || self.names.len() >= MAX_ONLINE || self.names.iter().any(|x| x == n) {
            return;
        }
        self.names.push(n.to_string());
    }

    fn remove(&mut self, name: &str) {
        let n = name.trim();
        self.names.retain(|x| x != n);
    }

    /// Lee una línea de consola.
    fn feed(&mut self, raw: &str) {
        let l = strip_stamp(raw).trim();
        // Zomboid: «Players connected (2):» y luego «-Ana», «-Beto».
        if let Some(n) = zomboid_count(l) {
            self.names.clear();
            self.csv_next = false;
            self.zp_expect = n;
            return;
        }
        if self.zp_expect > 0 {
            if let Some(name) = l.strip_prefix('-') {
                self.zp_expect -= 1;
                self.add(name);
                return;
            }
            self.zp_expect = 0;
        }
        if let Some(n) = quoted_before(l, "fully connected") {
            self.add(&n);
            return;
        }
        if let Some(n) = quoted_before(l, "disconnected player") {
            self.remove(&n);
            return;
        }
        let c = clean_prefix(l);
        // Minecraft: «There are 2 of a max of 20 players online: Ana, Beto» (Java) / «There are 2/20 players online:» (Bedrock).
        if let Some(n) = crate::providers::minecraft::parse_player_count(c) {
            self.names.clear();
            let names = crate::providers::minecraft::names_in_list(c);
            self.csv_next = names.is_empty() && n > 0;
            for x in names {
                self.add(&x);
            }
            return;
        }
        if std::mem::take(&mut self.csv_next) && !c.is_empty() && !c.contains(':') {
            for x in c.split(',') {
                self.add(x);
            }
            return;
        }
        // Terraria: «Ana (127.0.0.1:51000)» por jugador y luego «2 players connected.» / «No players connected.».
        if let Some(n) = crate::providers::terraria::parse_player_count(c) {
            match self.collect.take() {
                Some(list) => {
                    self.names.clear();
                    for x in list {
                        self.add(&x);
                    }
                }
                None if n == 0 => self.names.clear(),
                None => {}
            }
            return;
        }
        if self.collect.is_some() {
            if let Some(n) = terraria_list_line(c) {
                if let Some(col) = self.collect.as_mut() {
                    col.push(n);
                }
                return;
            }
        }
        if let Some((name, joined)) = join_leave(c) {
            if joined {
                self.add(&name);
            } else {
                self.remove(&name);
            }
        }
    }
}

fn strip_stamp(l: &str) -> &str {
    let t = l.trim_start();
    if t.starts_with('[') {
        if let Some(i) = t.find(']') {
            return t[i + 1..].trim_start();
        }
    }
    t
}

fn clean_prefix(l: &str) -> &str {
    let mut t = l.trim_start();
    while t.starts_with('[') {
        match t.find(']') {
            Some(i) => t = t[i + 1..].trim_start(),
            None => break,
        }
    }
    t.strip_prefix(':').unwrap_or(t).trim()
}

fn zomboid_count(l: &str) -> Option<u32> {
    let low = l.to_lowercase();
    let i = low.find("players connected (")? + "players connected (".len();
    let digits: String = low[i..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// `… "Nombre" <marca> …` → Nombre (Zomboid).
fn quoted_before(l: &str, mark: &str) -> Option<String> {
    let i = l.find(mark)?;
    let before = l[..i].trim_end().strip_suffix('"')?;
    let start = before.rfind('"')?;
    let name = before[start + 1..].trim();
    (!name.is_empty() && name.len() <= 64).then(|| name.to_string())
}

/// `Ana (127.0.0.1:51000)` → Ana.
fn terraria_list_line(c: &str) -> Option<String> {
    let body = c.strip_suffix(')')?;
    let i = body.rfind(" (")?;
    let (name, addr) = (body[..i].trim(), &body[i + 2..]);
    let port = addr.rsplit(':').next()?;
    (!name.is_empty() && addr.contains(':') && !port.is_empty() && port.chars().all(|d| d.is_ascii_digit())).then(|| name.to_string())
}

/// Entrada o salida: «Ana joined the game», «Player connected: Ana, xuid: 1», «Ana has joined.» (y sus contrarios).
fn join_leave(c: &str) -> Option<(String, bool)> {
    // Un mensaje de chat («<Ana> …») no es una conexión.
    if c.starts_with('<') || c.starts_with('[') {
        return None;
    }
    let ok = |n: &str| {
        let n = n.trim();
        (!n.is_empty() && n.chars().count() <= 32 && !n.contains(':')).then(|| n.to_string())
    };
    if let Some(r) = c.strip_prefix("Player connected:") {
        return ok(r.split(',').next().unwrap_or("")).map(|n| (n, true));
    }
    if let Some(r) = c.strip_prefix("Player disconnected:") {
        return ok(r.split(',').next().unwrap_or("")).map(|n| (n, false));
    }
    for (suffix, joined) in [(" joined the game", true), (" has joined.", true), (" left the game", false), (" has left.", false)] {
        if let Some(n) = c.strip_suffix(suffix) {
            return ok(n).map(|n| (n, joined));
        }
    }
    None
}

fn rosters() -> &'static Mutex<HashMap<String, Roster>> {
    static R: OnceLock<Mutex<HashMap<String, Roster>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Cada línea de la consola de una instancia (la llama el gestor de procesos).
pub fn observe_line(id: &str, line: &str) {
    rosters().lock().unwrap().entry(id.to_string()).or_default().feed(line);
}

fn online(id: &str, running: bool) -> Vec<String> {
    let mut g = rosters().lock().unwrap();
    if !running {
        g.remove(id);
        return vec![];
    }
    let mut v = g.get(id).map(|r| r.names.clone()).unwrap_or_default();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

// ---------- comandos para la interfaz ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayersView {
    pub game: String,
    pub running: bool,
    pub caps: Caps,
    pub online: Vec<String>,
    pub lists: Lists,
    pub note: String,
}

fn ctx(s: &AppState, id: &str) -> Res<ServerInstance> {
    s.store.read(|c| c.instance(id).cloned())
}

#[tauri::command]
pub fn get_players(s: State<'_, AppState>, id: String) -> Res<PlayersView> {
    let inst = ctx(&s, &id)?;
    let running = s.procs.status(&id) == ServerStatus::Running;
    Ok(PlayersView {
        game: inst.provider.clone(),
        running,
        caps: caps(&inst.provider),
        online: online(&id, running),
        lists: read_lists(&inst.provider, &inst),
        note: note(&inst.provider).to_string(),
    })
}

/// Pide al servidor la lista de conectados; la respuesta llega por la consola.
#[tauri::command]
pub async fn refresh_players(s: State<'_, AppState>, id: String) -> Res<()> {
    let inst = ctx(&s, &id)?;
    if s.procs.status(&id) != ServerStatus::Running {
        return Ok(());
    }
    let cmd = s.registry.get(&inst.provider)?.player_count_command();
    let Some(cmd) = cmd else { return Ok(()) };
    if inst.provider == "terraria" {
        rosters().lock().unwrap().entry(id.clone()).or_default().collect = Some(vec![]);
    }
    let procs = s.procs.clone();
    procs.send_command(&id, cmd).await
}

#[tauri::command]
pub async fn player_action(s: State<'_, AppState>, id: String, action: String, name: String, reason: Option<String>) -> Res<String> {
    let inst = ctx(&s, &id)?;
    let act = Action::parse(&action)?;
    let running = s.procs.status(&id) == ServerStatus::Running;
    let shown = if act.needs_name() { clean_name(&name)? } else { String::new() };
    if inst.provider == "terraria" && act == Action::Unban {
        if s.procs.status(&id).is_active() {
            return Err("Detén el servidor para quitar un bloqueo.".into());
        }
        terraria_unban(&inst, &shown)?;
        return Ok(done_text(act, &shown));
    }
    let cmd = command(&inst.provider, act, &name, reason.as_deref())?;
    if !running {
        return Err("Enciende el servidor para gestionar a los jugadores.".into());
    }
    let procs = s.procs.clone();
    procs.send_command(&id, &cmd).await?;
    // Un jugador expulsado o bloqueado deja de estar conectado sin esperar a la consola.
    if matches!(act, Action::Kick | Action::Ban) {
        if let Some(r) = rosters().lock().unwrap().get_mut(&id) {
            r.remove(&shown);
        }
    }
    Ok(done_text(act, &shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked() {
        assert_eq!(clean_name("  Ana_1 ").unwrap(), "Ana_1");
        assert!(clean_name("").is_err());
        assert!(clean_name("a\nop b").is_err());
        assert!(clean_name("a\"b").is_err());
        assert!(clean_name(&"x".repeat(60)).is_err());
    }

    #[test]
    fn java_commands() {
        let c = |a, n, r| command("minecraft", a, n, r).unwrap();
        assert_eq!(c(Action::Kick, "Ana", None), "kick Ana");
        assert_eq!(c(Action::Kick, "Ana", Some("  mala  conducta ")), "kick Ana mala  conducta");
        assert_eq!(c(Action::Ban, "Ana", Some("spam")), "ban Ana spam");
        assert_eq!(c(Action::Unban, "Ana", None), "pardon Ana");
        assert_eq!(c(Action::Op, "Ana", None), "op Ana");
        assert_eq!(c(Action::WlAdd, "Ana", None), "whitelist add Ana");
        assert_eq!(c(Action::WlOn, "", None), "whitelist on");
        assert!(command("minecraft", Action::Kick, "Ana Maria", None).is_err());
    }

    #[test]
    fn a_reason_cannot_inject_a_second_command() {
        let c = command("minecraft", Action::Kick, "Ana", Some("x\nop Beto")).unwrap();
        assert!(!c.contains('\n'));
        let z = command("zomboid", Action::Ban, "Ana", Some("x\" \"admin")).unwrap();
        assert_eq!(z, "banuser \"Ana\" -r \"x admin\"");
    }

    #[test]
    fn other_games_commands() {
        assert_eq!(command("bedrock", Action::Kick, "Ana Maria", None).unwrap(), "kick \"Ana Maria\"");
        assert_eq!(command("bedrock", Action::WlAdd, "Ana", None).unwrap(), "allowlist add \"Ana\"");
        assert!(command("bedrock", Action::Ban, "Ana", None).is_err());
        assert_eq!(command("terraria", Action::Ban, "Ana Maria", None).unwrap(), "ban Ana Maria");
        assert!(command("terraria", Action::Op, "Ana", None).is_err());
        assert!(command("terraria", Action::Unban, "Ana", None).is_err());
        assert_eq!(command("zomboid", Action::Op, "Ana", None).unwrap(), "setaccesslevel \"Ana\" \"admin\"");
        assert_eq!(command("zomboid", Action::Deop, "Ana", None).unwrap(), "setaccesslevel \"Ana\" \"none\"");
        assert_eq!(command("zomboid", Action::Kick, "Ana", Some("lag")).unwrap(), "kickuser \"Ana\" -r \"lag\"");
        assert_eq!(command("zomboid", Action::WlRemove, "Ana", None).unwrap(), "removeuserfromwhitelist \"Ana\"");
        assert!(command("zomboid", Action::WlOn, "", None).is_err());
        assert!(command("otro", Action::Kick, "Ana", None).is_err());
    }

    #[test]
    fn reads_json_and_ban_lists() {
        let j = r#"[{"uuid":"1","name":"Beto"},{"uuid":"2","name":"ana"},{"uuid":"3","name":"Beto"}]"#;
        assert_eq!(json_names(j), vec!["ana", "Beto"]);
        assert!(json_names("no es json").is_empty());
        assert_eq!(ban_lines("# nota\nAna\n\n 1.2.3.4 \n"), vec!["Ana", "1.2.3.4"]);
    }

    #[test]
    fn java_roster_follows_joins_and_leaves() {
        let mut r = Roster::default();
        r.feed("[12:00:05 INFO]: Cris joined the game");
        r.feed("[12:00:06 INFO]: Dani joined the game");
        r.feed("[12:00:07 INFO]: <Cris> Eva joined the game");
        assert_eq!(r.names, vec!["Cris", "Dani"]);
        r.feed("[12:01:00 INFO]: Cris left the game");
        assert_eq!(r.names, vec!["Dani"]);
        r.feed("[12:02:00 INFO]: There are 2 of a max of 20 players online: Ana, Beto");
        assert_eq!(r.names, vec!["Ana", "Beto"]);
        r.feed("[12:03:00 INFO]: There are 0 of a max of 20 players online:");
        assert!(r.names.is_empty());
    }

    #[test]
    fn bedrock_roster() {
        let mut r = Roster::default();
        r.feed("[2026-12-22 10:00:00:000 INFO] Player connected: Ana, xuid: 123");
        r.feed("[2026-12-22 10:00:01:000 INFO] Player connected: Beto, xuid: 124");
        r.feed("[2026-12-22 10:00:02:000 INFO] Player disconnected: Ana, xuid: 123");
        assert_eq!(r.names, vec!["Beto"]);
        r.feed("[2026-12-22 10:00:03:000 INFO] There are 2/10 players online:");
        r.feed("Cris, Dani");
        assert_eq!(r.names, vec!["Cris", "Dani"]);
    }

    #[test]
    fn terraria_roster() {
        let mut r = Roster::default();
        r.feed("Ana has joined.");
        r.feed("Beto has joined.");
        r.feed("Ana has left.");
        assert_eq!(r.names, vec!["Beto"]);
        r.collect = Some(vec![]);
        r.feed("Cris (127.0.0.1:51000)");
        r.feed("Eva Luz (192.168.1.5:51001)");
        r.feed("2 players connected.");
        assert_eq!(r.names, vec!["Cris", "Eva Luz"]);
        r.feed("No players connected.");
        assert!(r.names.is_empty());
    }

    #[test]
    fn zomboid_roster() {
        let mut r = Roster::default();
        r.feed(r#"[22-12-26 10:00:00.000] 7656119 "Luis Perez" fully connected (1200,3400,0)."#);
        r.feed(r#"[22-12-26 10:00:01.000] 7656120 "Ana" fully connected (1,2,0)."#);
        r.feed(r#"[22-12-26 10:05:00.000] 7656119 "Ana" disconnected player (1,2,0)."#);
        assert_eq!(r.names, vec!["Luis Perez"]);
        r.feed("[22-12-26 10:06:00.000] Players connected (2):");
        r.feed("-Ana");
        r.feed("-Beto");
        r.feed("-Intruso");
        assert_eq!(r.names, vec!["Ana", "Beto"]);
    }
}
