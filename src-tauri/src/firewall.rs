//! Cortafuegos del anfitrión: Windows (regla de entrada para el java.exe del servidor) y firewalld en Linux.
//! Comprobar no necesita permisos; permitir los pide (UAC / pkexec) y solo se ejecuta al pulsar el botón.

use crate::commands::AppState;
use serde::Serialize;
use std::path::Path;
use tauri::State;

type Res<T> = Result<T, String>;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FirewallStatus {
    /// "windows" | "firewalld" | "none" | "error"
    pub kind: String,
    /// Hay una regla que deja entrar conexiones al servidor.
    pub allowed: bool,
    /// Una regla de bloqueo de entrada para el programa lo impide.
    pub blocked: bool,
    /// Rango UDP para el mensaje (p. ej. "16261-16262").
    pub ports: String,
    /// Motivo cuando `kind == "error"`.
    pub message: Option<String>,
}

fn none() -> FirewallStatus {
    FirewallStatus { kind: "none".into(), allowed: true, blocked: false, ports: String::new(), message: None }
}

pub fn error_status(msg: impl Into<String>, ports: String) -> FirewallStatus {
    FirewallStatus { kind: "error".into(), allowed: false, blocked: false, ports, message: Some(msg.into()) }
}

/// Resumen para publicar a los demás: "allowed" | "blocked" | "unknown".
pub fn summary(f: &FirewallStatus) -> &'static str {
    if f.kind == "error" {
        "unknown"
    } else if f.blocked {
        "blocked"
    } else if f.allowed {
        "allowed"
    } else {
        "unknown"
    }
}

fn summary_es(f: &FirewallStatus) -> &'static str {
    match summary(f) {
        "allowed" => "permitido ✓",
        "blocked" => "bloqueado",
        _ => "desconocido",
    }
}

/// Línea para la consola de la instancia (`None` si no hay firewall que mencionar).
pub fn log_line(f: &FirewallStatus) -> Option<String> {
    let t = match f.kind.as_str() {
        "none" => return None,
        "error" => format!("desconocido (no se pudo comprobar: {})", f.message.as_deref().unwrap_or("error desconocido")),
        _ if f.blocked => "bloqueado por una regla de Windows".to_string(),
        _ if f.allowed => "permitido ✓".to_string(),
        _ => "no hay regla para el servidor".to_string(),
    };
    Some(format!("[ServerHub] Firewall: {t}"))
}

/// Regla del Firewall de Windows tal como la devuelve `Get-NetFirewallRule` (como JSON).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FwRule {
    pub name: String,
    pub enabled: bool,
    pub inbound: bool,
    pub block: bool,
    /// Perfiles a los que se aplica: máscara Dominio=1, Privado=2, Público=4 (Any = 7).
    pub profiles: u8,
}

pub const PROFILE_ANY: u8 = 7;
/// Si no se sabe el perfil activo se exige cubrir Privado y Público.
pub const PROFILE_FALLBACK: u8 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    Blocked,
    Absent,
}

fn val_str(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.to_lowercase(),
        other => other.to_string().to_lowercase(),
    }
}

/// Máscara de perfiles desde el valor de PowerShell (texto como "Private, Public", o número).
fn profile_mask(v: &serde_json::Value) -> u8 {
    let from_n = |n: i64| if n == 0 { PROFILE_ANY } else { (n & 7) as u8 };
    if let Some(n) = v.as_i64() {
        return from_n(n);
    }
    let s = val_str(v);
    if s.is_empty() || s.contains("any") || s.contains("all") {
        return PROFILE_ANY;
    }
    if let Ok(n) = s.trim().parse::<i64>() {
        return from_n(n);
    }
    let mut m = 0;
    if s.contains("domain") {
        m |= 1;
    }
    if s.contains("private") {
        m |= 2;
    }
    if s.contains("public") {
        m |= 4;
    }
    if m == 0 {
        PROFILE_ANY
    } else {
        m
    }
}

/// Perfil de red activo (`NetworkCategory`) -> máscara; 0 si no se reconoce.
fn category_mask(v: &serde_json::Value) -> u8 {
    let s = val_str(v);
    match s.as_str() {
        "public" | "0" => 4,
        "private" | "1" => 2,
        x if x.contains("domain") || x == "2" => 1,
        _ => 0,
    }
}

/// Interpreta la salida JSON del script de PowerShell (no depende del idioma de Windows).
/// Devuelve (máscara de perfiles activos, 0 = desconocido; reglas).
pub fn parse_report(json: &str) -> Result<(u8, Vec<FwRule>), String> {
    let t = json.trim().trim_start_matches('\u{feff}');
    if t.is_empty() {
        return Ok((0, vec![]));
    }
    let v: serde_json::Value = serde_json::from_str(t).map_err(|e| format!("respuesta no válida de PowerShell: {e}"))?;
    let (profiles, rules) = match &v {
        serde_json::Value::Object(o) if o.contains_key("Rules") || o.contains_key("Profiles") => {
            (o.get("Profiles").cloned().unwrap_or_default(), o.get("Rules").cloned().unwrap_or_default())
        }
        _ => (serde_json::Value::Null, v.clone()),
    };
    let listed = |v: serde_json::Value| match v {
        serde_json::Value::Array(a) => a,
        serde_json::Value::Null => vec![],
        o => vec![o],
    };
    let active = listed(profiles).iter().fold(0u8, |m, p| m | category_mask(p));
    let null = serde_json::Value::Null;
    let rules = listed(rules)
        .iter()
        .map(|r| {
            let g = |k: &str| r.get(k).unwrap_or(&null);
            let en = val_str(g("Enabled"));
            let dir = val_str(g("Direction"));
            let act = val_str(g("Action"));
            FwRule {
                name: g("Name").as_str().unwrap_or("").to_string(),
                enabled: en == "true" || en == "1",
                inbound: dir == "inbound" || dir == "1",
                block: act == "block" || act == "4",
                profiles: profile_mask(g("Profile")),
            }
        })
        .collect();
    Ok((active, rules))
}

#[cfg(test)]
pub fn parse_rules(json: &str) -> Result<Vec<FwRule>, String> {
    parse_report(json).map(|(_, r)| r)
}

/// Cualquier regla de entrada habilitada del programa (con el nombre que sea: la de Windows al
/// aceptar su aviso, la de Java, la nuestra) que cubra el perfil activo deja entrar; un bloqueo gana.
pub fn evaluate(rules: &[FwRule], active: u8) -> Verdict {
    let known = active != 0;
    let act = if known { active } else { PROFILE_FALLBACK };
    let live = || rules.iter().filter(|r| r.enabled && r.inbound);
    if live().any(|r| r.block && r.profiles & act != 0) {
        Verdict::Blocked
    } else if live().any(|r| !r.block && if known { r.profiles & act != 0 } else { r.profiles & act == act }) {
        Verdict::Allowed
    } else {
        Verdict::Absent
    }
}

/// Combina el veredicto de PowerShell con la existencia de nuestra regla (netsh). Un error de
/// PowerShell nunca cuenta como permitido salvo que nuestra regla exista.
pub fn merge(ps: Result<Verdict, String>, ours: bool, ports: String) -> FirewallStatus {
    let mk = |allowed, blocked| FirewallStatus { kind: "windows".into(), allowed, blocked, ports: ports.clone(), message: None };
    match ps {
        Ok(Verdict::Blocked) => mk(false, true),
        Ok(Verdict::Allowed) => mk(true, false),
        Ok(Verdict::Absent) => mk(ours, false),
        Err(_) if ours => mk(true, false),
        Err(e) => error_status(e, ports),
    }
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Script de solo lectura (sin administrador): perfil de red activo y reglas del programa.
pub fn ps_query_script(program: &str) -> String {
    format!(
        "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $ErrorActionPreference='Stop'; \
$p=@(Get-NetConnectionProfile -ErrorAction SilentlyContinue | ForEach-Object {{ [string]$_.NetworkCategory }}); \
$r=@(Get-NetFirewallApplicationFilter -Program {} -ErrorAction SilentlyContinue | Get-NetFirewallRule -ErrorAction SilentlyContinue | \
Select-Object @{{n='Name';e={{$_.DisplayName}}}},@{{n='Enabled';e={{[string]$_.Enabled}}}},@{{n='Direction';e={{[string]$_.Direction}}}},\
@{{n='Action';e={{[string]$_.Action}}}},@{{n='Profile';e={{[string]$_.Profile}}}}); ConvertTo-Json -InputObject @{{Profiles=$p;Rules=$r}} -Compress -Depth 4",
        ps_quote(program)
    )
}

/// Solo letras, números, espacio, guion y punto: el nombre va dentro de una línea de comandos.
pub fn rule_name(install_id: &str) -> String {
    let id: String = install_id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).collect();
    format!("ServerHub - {id}")
}

/// `16271-16272` si son consecutivos, si no `a,b`.
pub fn port_list(ports: &[u16]) -> String {
    let mut p: Vec<u16> = ports.iter().copied().filter(|p| *p != 0).collect();
    p.sort_unstable();
    p.dedup();
    match p.as_slice() {
        [] => String::new(),
        [a] => a.to_string(),
        [a, b] if *b == *a + 1 => format!("{a}-{b}"),
        _ => p.iter().map(u16::to_string).collect::<Vec<_>>().join(","),
    }
}

pub fn netsh_show_args(name: &str) -> Vec<String> {
    ["advfirewall", "firewall", "show", "rule"].iter().map(|s| s.to_string()).chain([format!("name={name}")]).collect()
}

/// Las dos órdenes netsh (programa y puertos UDP) como una sola línea para `cmd /c`.
#[cfg(test)]
pub fn netsh_add_line(name: &str, program: &str, ports: &str) -> String {
    netsh_add_line2(name, program, ports, "")
}

/// Igual, con puertos TCP además de los UDP (Minecraft Java, Terraria).
pub fn netsh_add_line2(name: &str, program: &str, ports: &str, tcp: &str) -> String {
    let mut s = format!("netsh advfirewall firewall delete rule name=\"{name}\" & ");
    if !ports.is_empty() {
        s.push_str(&format!("netsh advfirewall firewall delete rule name=\"{name} UDP\" & "));
    }
    if !tcp.is_empty() {
        s.push_str(&format!("netsh advfirewall firewall delete rule name=\"{name} TCP\" & "));
    }
    s.push_str(&format!(
        "netsh advfirewall firewall add rule name=\"{name}\" dir=in action=allow program=\"{program}\" enable=yes profile=any"
    ));
    if !ports.is_empty() {
        s.push_str(&format!(
            " & netsh advfirewall firewall add rule name=\"{name} UDP\" dir=in action=allow protocol=UDP localport={ports} enable=yes profile=any"
        ));
    }
    if !tcp.is_empty() {
        s.push_str(&format!(
            " & netsh advfirewall firewall add rule name=\"{name} TCP\" dir=in action=allow protocol=TCP localport={tcp} enable=yes profile=any"
        ));
    }
    s
}

/// Paso (ya elevado) de PowerShell que ejecuta `cmd /c <line>` y espera.
pub fn cmd_step(line: &str) -> String {
    format!("Start-Process -FilePath cmd.exe -ArgumentList '/c','{}' -Wait -WindowStyle Hidden", line.replace('\'', "''"))
}

/// Script elevado: quita las reglas de BLOQUEO de entrada de ese programa y añade las nuestras.
#[cfg(test)]
pub fn inner_allow_script(name: &str, program: &str, ports: &str) -> String {
    inner_allow_script2(name, program, ports, "")
}

pub fn inner_allow_script2(name: &str, program: &str, ports: &str, tcp: &str) -> String {
    format!(
        "$ErrorActionPreference='SilentlyContinue'\nGet-NetFirewallApplicationFilter -Program {} | Get-NetFirewallRule | Where-Object {{ $_.Action -eq 'Block' -and $_.Direction -eq 'Inbound' }} | Remove-NetFirewallRule\n{}",
        ps_quote(program),
        cmd_step(&netsh_add_line2(name, program, ports, tcp))
    )
}

/// Script de PowerShell que lanza `inner` en otro PowerShell elevado (UAC) y espera.
pub fn elevate_script(inner: &str) -> String {
    format!(
        "Start-Process -FilePath powershell.exe -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{}' -Verb RunAs -Wait -WindowStyle Hidden",
        encode_ps(inner)
    )
}

/// `-EncodedCommand`: UTF-16LE en base64 (evita todo problema de comillas).
pub fn encode_ps(script: &str) -> String {
    use base64::Engine;
    let bytes: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(test)]
pub fn pkexec_script(ports: &[u16]) -> String {
    pkexec_script2(ports, &[])
}

pub fn pkexec_script2(ports: &[u16], tcp: &[u16]) -> String {
    let adds: Vec<String> = ports
        .iter()
        .map(|p| format!("--add-port={p}/udp"))
        .chain(tcp.iter().map(|p| format!("--add-port={p}/tcp")))
        .collect();
    format!("firewall-cmd --permanent {} && firewall-cmd --reload", adds.join(" "))
}

#[cfg(windows)]
async fn run(prog: &str, args: &[String]) -> Option<(bool, String)> {
    let mut c = tokio::process::Command::new(prog);
    c.args(args).creation_flags(0x0800_0000);
    let o = tokio::time::timeout(std::time::Duration::from_secs(15), c.output()).await.ok()?.ok()?;
    Some((o.status.success(), String::from_utf8_lossy(&o.stdout).to_string()))
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn run(prog: &str, args: &[String]) -> Option<(bool, String)> {
    let mut c = tokio::process::Command::new(prog);
    c.args(args);
    let o = tokio::time::timeout(std::time::Duration::from_secs(15), c.output()).await.ok()?.ok()?;
    Some((o.status.success(), String::from_utf8_lossy(&o.stdout).to_string()))
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
async fn run(_prog: &str, _args: &[String]) -> Option<(bool, String)> {
    None
}

pub async fn check(install_id: &str, program: &str, ports: &[u16], tcp: &[u16]) -> FirewallStatus {
    let list = [port_list(ports), port_list(tcp)].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" + ");
    if cfg!(windows) {
        let args: Vec<String> = ["-NoProfile", "-NonInteractive", "-Command"].iter().map(|s| s.to_string()).chain([ps_query_script(program)]).collect();
        let ps = match run("powershell", &args).await {
            Some((true, out)) => parse_report(&out).map(|(active, r)| evaluate(&r, active)),
            Some((false, _)) => Err("PowerShell devolvió un error".to_string()),
            None => Err("PowerShell no respondió".to_string()),
        };
        // Nuestra regla por nombre (netsh devuelve 0 solo si existe, sea cual sea el idioma): solo hace falta si PowerShell no la vio.
        let ours = if matches!(ps, Ok(Verdict::Allowed) | Ok(Verdict::Blocked)) {
            false
        } else {
            run("netsh", &netsh_show_args(&rule_name(install_id))).await.map(|(ok, _)| ok).unwrap_or(false)
        };
        return merge(ps, ours, list);
    }
    if cfg!(all(unix, not(target_os = "macos"))) {
        let running = run("firewall-cmd", &["--state".to_string()]).await.map(|(ok, out)| ok && out.trim() == "running").unwrap_or(false);
        if !running {
            return none();
        }
        let mut allowed = !(ports.is_empty() && tcp.is_empty());
        for (p, proto) in ports.iter().map(|p| (p, "udp")).chain(tcp.iter().map(|p| (p, "tcp"))) {
            let ok = run("firewall-cmd", &[format!("--query-port={p}/{proto}")]).await.map(|(ok, _)| ok).unwrap_or(false);
            allowed &= ok;
        }
        return FirewallStatus { kind: "firewalld".into(), allowed, blocked: false, ports: list, message: None };
    }
    none()
}

async fn allow_now(install_id: &str, program: &str, ports: &[u16], tcp: &[u16]) -> Res<()> {
    if cfg!(windows) {
        let name = rule_name(install_id);
        let script = elevate_script(&inner_allow_script2(&name, program, &port_list(ports), &port_list(tcp)));
        let args: Vec<String> =
            ["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand"].iter().map(|s| s.to_string()).chain([encode_ps(&script)]).collect();
        run("powershell", &args).await;
        let st = check(install_id, program, ports, tcp).await;
        return if st.allowed && !st.blocked { Ok(()) } else { Err("No se pudo crear la regla (¿cancelaste el aviso de administrador?)".into()) };
    }
    if cfg!(all(unix, not(target_os = "macos"))) {
        let args = vec!["sh".to_string(), "-c".to_string(), pkexec_script2(ports, tcp)];
        return match run("pkexec", &args).await {
            Some((true, _)) => Ok(()),
            _ => Err("No se pudo abrir los puertos (¿cancelaste la autorización?)".into()),
        };
    }
    Err("No disponible en este sistema".into())
}

/// (id de la instalación, programa que lanza el servidor, puertos UDP, puertos TCP)
pub fn target(s: &AppState, id: &str) -> Res<(String, String, Vec<u16>, Vec<u16>)> {
    s.store.read(|c| {
        let inst = c.instance(id)?;
        let ins = c.installation(&inst.installation_id)?;
        let p = s.registry.get(&inst.provider)?;
        let program = p.program_path(ins);
        // `port` usa el protocolo del juego; `udp_port` (si lo hay) siempre es UDP.
        let (mut udp, mut tcp) = match p.connection_info(inst) {
            Some(ci) if p.protocol() == crate::providers::Protocol::Tcp => (vec![ci.udp_port], vec![ci.port]),
            Some(ci) => (vec![ci.port, ci.udp_port], vec![]),
            None if p.protocol() == crate::providers::Protocol::Tcp => (vec![], p.ports(inst)),
            None => (p.ports(inst), vec![]),
        };
        for (port, proto) in p.extra_ports(inst) {
            match proto {
                crate::providers::Protocol::Udp => udp.push(port),
                crate::providers::Protocol::Tcp => tcp.push(port),
            }
        }
        udp.retain(|x| *x != 0);
        udp.sort_unstable();
        udp.dedup();
        tcp.retain(|x| *x != 0);
        tcp.sort_unstable();
        tcp.dedup();
        Ok::<_, String>((ins.id.clone(), program, udp, tcp))
    })
}

#[tauri::command]
pub async fn get_firewall_status(s: State<'_, AppState>, id: String) -> Res<FirewallStatus> {
    Ok(match target(&s, &id) {
        Ok((ins, program, ports, tcp)) => check(&ins, &program, &ports, &tcp).await,
        Err(e) => error_status(e, String::new()),
    })
}

#[tauri::command]
pub async fn allow_firewall(s: State<'_, AppState>, id: String) -> Res<FirewallStatus> {
    let (ins, program, ports, tcp) = target(&s, &id)?;
    if !Path::new(&program).is_absolute() && cfg!(windows) {
        return Err("No se encontró el programa del servidor".into());
    }
    let r = allow_now(&ins, &program, &ports, &tcp).await;
    let st = check(&ins, &program, &ports, &tcp).await;
    let line = match &r {
        Ok(()) => format!("[ServerHub] Firewall: regla creada; ahora está {}", summary_es(&st)),
        Err(e) => format!("[ServerHub] Firewall: no se pudo permitir: {e}"),
    };
    s.procs.log(&id, &line);
    r?;
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_ports() {
        assert_eq!(rule_name("abc-123\"&x"), "ServerHub - abc-123x");
        assert_eq!(port_list(&[16272, 16271]), "16271-16272");
        assert_eq!(port_list(&[16261, 16300]), "16261,16300");
        assert_eq!(port_list(&[0, 5, 5]), "5");
        assert_eq!(port_list(&[]), "");
    }

    #[test]
    fn netsh_line() {
        let l = netsh_add_line("ServerHub - x", r"C:\a b\java.exe", "16271-16272");
        assert!(l.contains(r#"name="ServerHub - x" dir=in action=allow program="C:\a b\java.exe" enable=yes profile=any"#));
        assert!(l.contains(r#"name="ServerHub - x UDP" dir=in action=allow protocol=UDP localport=16271-16272"#));
        assert!(!netsh_add_line("n", "p", "").contains("UDP"));
    }

    #[test]
    fn powershell_escape_and_encoding() {
        assert!(cmd_step("netsh x name=\"it's\"").contains("it''s"));
        assert!(elevate_script("x").contains("-Verb RunAs"));
        let inner = inner_allow_script("n", r"C:\j'a\java.exe", "1-2");
        assert!(inner.contains("Remove-NetFirewallRule") && inner.contains("-Program 'C:\\j''a\\java.exe'") && inner.contains("'Block'"));
        // "A" en UTF-16LE = 41 00 -> "QQA="
        assert_eq!(encode_ps("A"), "QQA=");
    }

    #[test]
    fn firewalld_script() {
        assert_eq!(
            pkexec_script(&[16271, 16272]),
            "firewall-cmd --permanent --add-port=16271/udp --add-port=16272/udp && firewall-cmd --reload"
        );
    }

    fn rules(j: &str) -> Vec<FwRule> {
        parse_rules(j).unwrap()
    }

    #[test]
    fn parses_allow_block_and_profiles() {
        let j = r#"{"Profiles":["Public"],"Rules":[{"Name":"Java(TM) Platform SE binary","Enabled":"True","Direction":"Inbound","Action":"Allow","Profile":"Private"},
                    {"Name":"OpenJDK Platform binary","Enabled":"True","Direction":"Inbound","Action":"Allow","Profile":"Public"}]}"#;
        let (active, r) = parse_report(j).unwrap();
        assert_eq!(active, 4);
        assert_eq!((r[0].profiles, r[1].profiles), (2, 4));
        // Cualquier nombre de regla vale si cubre el perfil activo (Público).
        assert_eq!(evaluate(&r, active), Verdict::Allowed);
        // Solo la regla de Privado y la red activa es Pública: no basta.
        assert_eq!(evaluate(&r[..1], active), Verdict::Absent);
        // Perfil activo desconocido: hay que cubrir Privado y Público.
        assert_eq!(evaluate(&r[..1], 0), Verdict::Absent);
        assert_eq!(evaluate(&[FwRule { profiles: PROFILE_ANY, ..r[0].clone() }], 0), Verdict::Allowed);
        let blk = r#"{"Name":"OpenJDK","Enabled":"True","Direction":"Inbound","Action":"Block","Profile":"Domain, Private, Public"}"#;
        let r = rules(blk);
        assert!(r[0].block && r[0].profiles == 7);
        assert_eq!(evaluate(&r, 4), Verdict::Blocked);
        // Bloqueo gana al permitir; un bloqueo de otro perfil no cuenta.
        assert_eq!(evaluate(&[r[0].clone(), FwRule { block: false, ..r[0].clone() }], 4), Verdict::Blocked);
        assert_eq!(evaluate(&[FwRule { profiles: 2, ..r[0].clone() }], 4), Verdict::Absent);
    }

    #[test]
    fn parses_numeric_and_ignores_disabled_or_outbound() {
        let r = rules(r#"[{"Name":"a","Enabled":1,"Direction":1,"Action":4,"Profile":0},
                          {"Name":"b","Enabled":"False","Direction":"Inbound","Action":"Block","Profile":"Any"},
                          {"Name":"c","Enabled":"True","Direction":"Outbound","Action":"Block","Profile":"Any"}]"#);
        assert!(r[0].enabled && r[0].inbound && r[0].block && r[0].profiles == 7);
        assert_eq!(evaluate(&r[1..], 2), Verdict::Absent);
        assert_eq!(evaluate(&r, 2), Verdict::Blocked);
    }

    #[test]
    fn merge_status_logic() {
        let m = |ps: Result<Verdict, String>, ours| merge(ps, ours, "1-2".into());
        assert!(m(Ok(Verdict::Allowed), false).allowed);
        let b = m(Ok(Verdict::Blocked), true);
        assert!(b.blocked && !b.allowed);
        assert!(m(Ok(Verdict::Absent), true).allowed);
        let a = m(Ok(Verdict::Absent), false);
        assert!(!a.allowed && !a.blocked && a.kind == "windows");
        assert!(m(Err("x".into()), true).allowed);
        let e = m(Err("x".into()), false);
        assert_eq!((e.kind.as_str(), e.allowed), ("error", false));
        assert_eq!(summary(&e), "unknown");
    }

    #[test]
    fn parse_empty_and_invalid() {
        assert_eq!(rules("").len(), 0);
        assert_eq!(rules("[]").len(), 0);
        assert_eq!(rules("\u{feff}null").len(), 0);
        assert!(parse_rules("Get-NetFirewallRule : error").is_err());
    }

    #[test]
    fn log_lines_and_summary() {
        let st = |kind: &str, allowed, blocked, message: Option<&str>| FirewallStatus {
            kind: kind.into(), allowed, blocked, ports: String::new(), message: message.map(String::from),
        };
        assert_eq!(log_line(&st("windows", true, false, None)).unwrap(), "[ServerHub] Firewall: permitido ✓");
        assert_eq!(log_line(&st("windows", false, false, None)).unwrap(), "[ServerHub] Firewall: no hay regla para el servidor");
        assert_eq!(log_line(&st("windows", false, true, None)).unwrap(), "[ServerHub] Firewall: bloqueado por una regla de Windows");
        assert_eq!(log_line(&st("error", false, false, Some("boom"))).unwrap(), "[ServerHub] Firewall: desconocido (no se pudo comprobar: boom)");
        assert!(log_line(&none()).is_none());
        assert_eq!(summary(&st("windows", true, false, None)), "allowed");
        assert_eq!(summary(&st("windows", false, true, None)), "blocked");
        assert_eq!(summary(&st("error", false, false, Some("x"))), "unknown");
    }
}
