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
    /// "windows" | "firewalld" | "none"
    pub kind: String,
    /// Hay una regla que deja entrar conexiones al servidor.
    pub allowed: bool,
    /// Rango UDP para el mensaje (p. ej. "16261-16262").
    pub ports: String,
}

fn none() -> FirewallStatus {
    FirewallStatus { kind: "none".into(), allowed: true, ports: String::new() }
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
    let mut s = format!(
        "netsh advfirewall firewall add rule name=\"{name}\" dir=in action=allow program=\"{program}\" enable=yes profile=any"
    );
    if !ports.is_empty() {
        s.push_str(&format!(
            " & netsh advfirewall firewall add rule name=\"{name} UDP\" dir=in action=allow protocol=UDP localport={ports} enable=yes profile=any"
        ));
    }
    s
}

/// Script de PowerShell que lanza `cmd /c <line>` elevado (UAC) y espera.
pub fn elevate_script(line: &str) -> String {
    let esc = line.replace('\'', "''");
    format!("Start-Process -FilePath cmd.exe -ArgumentList '/c','{esc}' -Verb RunAs -Wait -WindowStyle Hidden")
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

pub async fn check(install_id: &str, ports: &[u16]) -> FirewallStatus {
    let list = port_list(ports);
    if cfg!(windows) {
        // netsh devuelve código 0 solo si la regla existe (no depende del idioma de Windows).
        let found = run("netsh", &netsh_show_args(&rule_name(install_id))).await.map(|(ok, _)| ok).unwrap_or(false);
        return FirewallStatus { kind: "windows".into(), allowed: found, ports: list };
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
        return FirewallStatus { kind: "firewalld".into(), allowed, ports: list };
    }
    none()
}

async fn allow_now(install_id: &str, program: &str, ports: &[u16]) -> Res<()> {
    if cfg!(windows) {
        let name = rule_name(install_id);
        let script = elevate_script(&netsh_add_line(&name, program, &port_list(ports)));
        let args: Vec<String> =
            ["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand"].iter().map(|s| s.to_string()).chain([encode_ps(&script)]).collect();
        run("powershell", &args).await;
        let ok = run("netsh", &netsh_show_args(&name)).await.map(|(ok, _)| ok).unwrap_or(false);
        return if ok { Ok(()) } else { Err("No se pudo crear la regla (¿cancelaste el aviso de administrador?)".into()) };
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
fn target(s: &AppState, id: &str) -> Res<(String, String, Vec<u16>)> {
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
    let (ins, _, ports) = target(&s, &id)?;
    Ok(check(&ins, &ports).await)
}

#[tauri::command]
pub async fn allow_firewall(s: State<'_, AppState>, id: String) -> Res<FirewallStatus> {
    let (ins, program, ports) = target(&s, &id)?;
    if !Path::new(&program).is_absolute() && cfg!(windows) {
        return Err("No se encontró el programa del servidor".into());
    }
    allow_now(&ins, &program, &ports).await?;
    Ok(check(&ins, &ports).await)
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
        let s = elevate_script("netsh x name=\"it's\"");
        assert!(s.contains("it''s") && s.contains("-Verb RunAs"));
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
}
