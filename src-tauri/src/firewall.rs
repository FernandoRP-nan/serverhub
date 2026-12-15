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

fn error_status(msg: impl Into<String>, ports: String) -> FirewallStatus {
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

/// Línea para la consola de la instancia (`None` si no hay firewall que mencionar).
pub fn log_line(f: &FirewallStatus) -> Option<String> {
    let t = match f.kind.as_str() {
        "none" => return None,
        "error" => format!("no se pudo comprobar: {}", f.message.as_deref().unwrap_or("error desconocido")),
        _ if f.blocked => "bloqueado por una regla de Windows".to_string(),
        _ if f.allowed => "regla presente ✓".to_string(),
        _ => "regla ausente".to_string(),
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
    /// Cubre todos los perfiles (Any, o Privado y Público como mínimo).
    pub broad_profile: bool,
}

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

fn profile_broad(v: &serde_json::Value) -> bool {
    if let Some(n) = v.as_i64() {
        return n == 0 || n & 6 == 6;
    }
    let s = val_str(v);
    if s.is_empty() || s.contains("any") || s.contains("all") {
        return true;
    }
    if let Ok(n) = s.trim().parse::<i64>() {
        return n == 0 || n & 6 == 6;
    }
    s.contains("private") && s.contains("public")
}

/// Interpreta la salida JSON del script de PowerShell (no depende del idioma de Windows).
pub fn parse_rules(json: &str) -> Result<Vec<FwRule>, String> {
    let t = json.trim().trim_start_matches('\u{feff}');
    if t.is_empty() {
        return Ok(vec![]);
    }
    let v: serde_json::Value = serde_json::from_str(t).map_err(|e| format!("respuesta no válida de PowerShell: {e}"))?;
    let items = match v {
        serde_json::Value::Array(a) => a,
        serde_json::Value::Null => vec![],
        o => vec![o],
    };
    let null = serde_json::Value::Null;
    Ok(items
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
                broad_profile: profile_broad(g("Profile")),
            }
        })
        .collect())
}

pub fn evaluate(rules: &[FwRule]) -> Verdict {
    let live = || rules.iter().filter(|r| r.enabled && r.inbound);
    if live().any(|r| r.block) {
        Verdict::Blocked
    } else if live().any(|r| !r.block && r.broad_profile) {
        Verdict::Allowed
    } else {
        Verdict::Absent
    }
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Script de solo lectura (sin administrador) que lista las reglas de entrada del programa.
pub fn ps_query_script(program: &str) -> String {
    format!(
        "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $ErrorActionPreference='Stop'; \
$r=@(Get-NetFirewallApplicationFilter -Program {} -ErrorAction SilentlyContinue | Get-NetFirewallRule -ErrorAction SilentlyContinue | \
Select-Object @{{n='Name';e={{$_.DisplayName}}}},@{{n='Enabled';e={{[string]$_.Enabled}}}},@{{n='Direction';e={{[string]$_.Direction}}}},\
@{{n='Action';e={{[string]$_.Action}}}},@{{n='Profile';e={{[string]$_.Profile}}}}); ConvertTo-Json -InputObject $r -Compress",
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
pub fn netsh_add_line(name: &str, program: &str, ports: &str) -> String {
    let mut s = format!("netsh advfirewall firewall delete rule name=\"{name}\" & ");
    if !ports.is_empty() {
        s.push_str(&format!("netsh advfirewall firewall delete rule name=\"{name} UDP\" & "));
    }
    s.push_str(&format!(
        "netsh advfirewall firewall add rule name=\"{name}\" dir=in action=allow program=\"{program}\" enable=yes profile=any"
    ));
    if !ports.is_empty() {
        s.push_str(&format!(
            " & netsh advfirewall firewall add rule name=\"{name} UDP\" dir=in action=allow protocol=UDP localport={ports} enable=yes profile=any"
        ));
    }
    s
}

/// Paso (ya elevado) de PowerShell que ejecuta `cmd /c <line>` y espera.
pub fn cmd_step(line: &str) -> String {
    format!("Start-Process -FilePath cmd.exe -ArgumentList '/c','{}' -Wait -WindowStyle Hidden", line.replace('\'', "''"))
}

/// Script elevado: quita las reglas de BLOQUEO de entrada de ese programa y añade las nuestras.
pub fn inner_allow_script(name: &str, program: &str, ports: &str) -> String {
    format!(
        "$ErrorActionPreference='SilentlyContinue'\nGet-NetFirewallApplicationFilter -Program {} | Get-NetFirewallRule | Where-Object {{ $_.Action -eq 'Block' -and $_.Direction -eq 'Inbound' }} | Remove-NetFirewallRule\n{}",
        ps_quote(program),
        cmd_step(&netsh_add_line(name, program, ports))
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

pub fn pkexec_script(ports: &[u16]) -> String {
    let adds: Vec<String> = ports.iter().map(|p| format!("--add-port={p}/udp")).collect();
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

pub async fn check(install_id: &str, program: &str, ports: &[u16]) -> FirewallStatus {
    let list = port_list(ports);
    if cfg!(windows) {
        let args: Vec<String> = ["-NoProfile", "-NonInteractive", "-Command"].iter().map(|s| s.to_string()).chain([ps_query_script(program)]).collect();
        let ps = match run("powershell", &args).await {
            Some((true, out)) => parse_rules(&out).map(|r| evaluate(&r)),
            Some((false, _)) => Err("PowerShell devolvió un error".to_string()),
            None => Err("PowerShell no respondió".to_string()),
        };
        let mk = |allowed, blocked| FirewallStatus { kind: "windows".into(), allowed, blocked, ports: list.clone(), message: None };
        return match ps {
            Ok(Verdict::Allowed) => mk(true, false),
            Ok(Verdict::Blocked) => mk(false, true),
            Ok(Verdict::Absent) => {
                // Nuestra regla por nombre (netsh devuelve 0 solo si existe, sea cual sea el idioma).
                let ours = run("netsh", &netsh_show_args(&rule_name(install_id))).await.map(|(ok, _)| ok).unwrap_or(false);
                mk(ours, false)
            }
            Err(e) => {
                let ours = run("netsh", &netsh_show_args(&rule_name(install_id))).await.map(|(ok, _)| ok).unwrap_or(false);
                if ours {
                    mk(true, false)
                } else {
                    error_status(e, list)
                }
            }
        };
    }
    if cfg!(all(unix, not(target_os = "macos"))) {
        let running = run("firewall-cmd", &["--state".to_string()]).await.map(|(ok, out)| ok && out.trim() == "running").unwrap_or(false);
        if !running {
            return none();
        }
        let mut allowed = !ports.is_empty();
        for p in ports {
            let ok = run("firewall-cmd", &[format!("--query-port={p}/udp")]).await.map(|(ok, _)| ok).unwrap_or(false);
            allowed &= ok;
        }
        return FirewallStatus { kind: "firewalld".into(), allowed, blocked: false, ports: list, message: None };
    }
    none()
}

async fn allow_now(install_id: &str, program: &str, ports: &[u16]) -> Res<()> {
    if cfg!(windows) {
        let name = rule_name(install_id);
        let script = elevate_script(&inner_allow_script(&name, program, &port_list(ports)));
        let args: Vec<String> =
            ["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand"].iter().map(|s| s.to_string()).chain([encode_ps(&script)]).collect();
        run("powershell", &args).await;
        let st = check(install_id, program, ports).await;
        return if st.allowed && !st.blocked { Ok(()) } else { Err("No se pudo crear la regla (¿cancelaste el aviso de administrador?)".into()) };
    }
    if cfg!(all(unix, not(target_os = "macos"))) {
        let args = vec!["sh".to_string(), "-c".to_string(), pkexec_script(ports)];
        return match run("pkexec", &args).await {
            Some((true, _)) => Ok(()),
            _ => Err("No se pudo abrir los puertos (¿cancelaste la autorización?)".into()),
        };
    }
    Err("No disponible en este sistema".into())
}

/// (id de la instalación, programa que lanza el servidor, puertos UDP)
pub fn target(s: &AppState, id: &str) -> Res<(String, String, Vec<u16>)> {
    s.store.read(|c| {
        let inst = c.instance(id)?;
        let ins = c.installation(&inst.installation_id)?;
        let p = s.registry.get(&inst.provider)?;
        let program = p.build_launch(inst, ins).program;
        let ports = match p.connection_info(inst) {
            Some(ci) => vec![ci.port, ci.udp_port],
            None => p.ports(inst),
        };
        Ok::<_, String>((ins.id.clone(), program, ports))
    })
}

#[tauri::command]
pub async fn get_firewall_status(s: State<'_, AppState>, id: String) -> Res<FirewallStatus> {
    Ok(match target(&s, &id) {
        Ok((ins, program, ports)) => check(&ins, &program, &ports).await,
        Err(e) => error_status(e, String::new()),
    })
}

#[tauri::command]
pub async fn allow_firewall(s: State<'_, AppState>, id: String) -> Res<FirewallStatus> {
    let (ins, program, ports) = target(&s, &id)?;
    if !Path::new(&program).is_absolute() && cfg!(windows) {
        return Err("No se encontró el programa del servidor".into());
    }
    allow_now(&ins, &program, &ports).await?;
    Ok(check(&ins, &program, &ports).await)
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
        let j = r#"[{"Name":"Java(TM) Platform SE binary","Enabled":"True","Direction":"Inbound","Action":"Allow","Profile":"Private"},
                    {"Name":"ServerHub - x","Enabled":"True","Direction":"Inbound","Action":"Allow","Profile":"Any"}]"#;
        let r = rules(j);
        assert_eq!(r.len(), 2);
        assert!(!r[0].broad_profile && r[1].broad_profile && !r[0].block);
        assert_eq!(evaluate(&r), Verdict::Allowed);
        // Solo la regla limitada a Privado: no basta.
        assert_eq!(evaluate(&r[..1]), Verdict::Absent);
        let blk = r#"{"Name":"OpenJDK","Enabled":"True","Direction":"Inbound","Action":"Block","Profile":"Domain, Private, Public"}"#;
        let r = rules(blk);
        assert!(r[0].block && r[0].broad_profile);
        assert_eq!(evaluate(&r), Verdict::Blocked);
        assert_eq!(evaluate(&[r[0].clone(), FwRule { block: false, ..r[0].clone() }]), Verdict::Blocked);
    }

    #[test]
    fn parses_numeric_and_ignores_disabled_or_outbound() {
        let r = rules(r#"[{"Name":"a","Enabled":1,"Direction":1,"Action":4,"Profile":0},
                          {"Name":"b","Enabled":"False","Direction":"Inbound","Action":"Block","Profile":"Any"},
                          {"Name":"c","Enabled":"True","Direction":"Outbound","Action":"Block","Profile":"Any"}]"#);
        assert!(r[0].enabled && r[0].inbound && r[0].block && r[0].broad_profile);
        assert_eq!(evaluate(&r[1..]), Verdict::Absent);
        assert_eq!(evaluate(&r), Verdict::Blocked);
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
        assert_eq!(log_line(&st("windows", true, false, None)).unwrap(), "[ServerHub] Firewall: regla presente ✓");
        assert_eq!(log_line(&st("windows", false, false, None)).unwrap(), "[ServerHub] Firewall: regla ausente");
        assert_eq!(log_line(&st("windows", false, true, None)).unwrap(), "[ServerHub] Firewall: bloqueado por una regla de Windows");
        assert_eq!(log_line(&st("error", false, false, Some("boom"))).unwrap(), "[ServerHub] Firewall: no se pudo comprobar: boom");
        assert!(log_line(&none()).is_none());
        assert_eq!(summary(&st("windows", true, false, None)), "allowed");
        assert_eq!(summary(&st("windows", false, true, None)), "blocked");
        assert_eq!(summary(&st("error", false, false, Some("x"))), "unknown");
    }
}
