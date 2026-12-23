//! Consolas remotas: servidores que no leen comandos por stdin (Palworld, 7 Days to Die, Valheim,
//! Satisfactory). Se les habla por RCON (protocolo Source), por telnet o con una señal de interrupción.

use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Remote {
    /// RCON de Source (Palworld) en este equipo.
    Rcon { port: u16, password: String },
    /// Consola telnet (7 Days to Die) en este equipo.
    Telnet { port: u16, password: String },
    /// Sin consola: la parada limpia es una interrupción (SIGINT) al proceso.
    Interrupt,
}

const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Ejecuta `cmd` y devuelve la respuesta (vacía si no hay). `Interrupt` no pasa por aquí.
pub async fn exec(r: &Remote, cmd: &str) -> Result<String, String> {
    match r {
        Remote::Rcon { port, password } => {
            let mut out = rcon(*port, password, cmd).await?;
            if cmd.trim().eq_ignore_ascii_case("ShowPlayers") {
                out.push('\n');
                out.push_str(&summarize_players(&out));
            }
            Ok(out)
        }
        Remote::Telnet { port, password } => telnet(*port, password, cmd).await,
        Remote::Interrupt => Err("Este servidor se detiene con una señal, no con comandos".into()),
    }
}

/// «Jugadores conectados: N» a partir de la lista CSV de Palworld (`name,playeruid,steamid` + una línea por jugador).
pub fn summarize_players(csv: &str) -> String {
    let n = csv.lines().map(str::trim).filter(|l| !l.is_empty() && !l.to_lowercase().starts_with("name,")).count();
    format!("Jugadores conectados: {n}")
}

// ---------- RCON ----------

/// Paquete RCON: tamaño, id, tipo, cuerpo y dos ceros.
pub fn rcon_packet(id: i32, kind: i32, body: &str) -> Vec<u8> {
    let b = body.as_bytes();
    let size = (b.len() + 10) as i32;
    let mut v = Vec::with_capacity(b.len() + 14);
    v.extend_from_slice(&size.to_le_bytes());
    v.extend_from_slice(&id.to_le_bytes());
    v.extend_from_slice(&kind.to_le_bytes());
    v.extend_from_slice(b);
    v.extend_from_slice(&[0, 0]);
    v
}

/// Separa un paquete del búfer: `(id, tipo, cuerpo, bytes consumidos)`.
pub fn rcon_parse(buf: &[u8]) -> Option<(i32, i32, String, usize)> {
    if buf.len() < 4 {
        return None;
    }
    let size = i32::from_le_bytes(buf[0..4].try_into().ok()?);
    if !(10..=1_048_576).contains(&size) {
        return None;
    }
    let total = 4 + size as usize;
    if buf.len() < total {
        return None;
    }
    let id = i32::from_le_bytes(buf[4..8].try_into().ok()?);
    let kind = i32::from_le_bytes(buf[8..12].try_into().ok()?);
    let body = String::from_utf8_lossy(&buf[12..total - 2]).to_string();
    Some((id, kind, body, total))
}

async fn rcon_read(s: &mut TcpStream, buf: &mut Vec<u8>) -> Result<(i32, i32, String), String> {
    loop {
        if let Some((id, kind, body, used)) = rcon_parse(buf) {
            buf.drain(..used);
            return Ok((id, kind, body));
        }
        let mut chunk = [0u8; 4096];
        let n = tokio::time::timeout(IO_TIMEOUT, s.read(&mut chunk))
            .await
            .map_err(|_| "RCON no respondió".to_string())?
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("RCON cerró la conexión".into());
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

async fn rcon(port: u16, password: &str, cmd: &str) -> Result<String, String> {
    let mut s = tokio::time::timeout(IO_TIMEOUT, TcpStream::connect(("127.0.0.1", port)))
        .await
        .map_err(|_| "RCON no está disponible todavía".to_string())?
        .map_err(|e| format!("RCON no está disponible: {e}"))?;
    let mut buf = Vec::new();
    s.write_all(&rcon_packet(1, 3, password)).await.map_err(|e| e.to_string())?;
    // Algunos servidores mandan primero un paquete vacío y después la respuesta de autenticación.
    loop {
        let (id, kind, _) = rcon_read(&mut s, &mut buf).await?;
        if id == -1 {
            return Err("RCON rechazó la contraseña de administrador".into());
        }
        if kind == 2 {
            break;
        }
    }
    s.write_all(&rcon_packet(2, 2, cmd)).await.map_err(|e| e.to_string())?;
    let mut out = String::new();
    // Respuesta de un solo paquete; si el servidor cierra al terminar (DoExit) no es un error.
    match rcon_read(&mut s, &mut buf).await {
        Ok((_, _, body)) => out.push_str(&body),
        Err(e) if e.contains("cerró") => {}
        Err(e) => return Err(e),
    }
    Ok(out)
}

// ---------- telnet (7 Days to Die) ----------

async fn read_until(s: &mut TcpStream, acc: &mut String, needle: &str, wait: Duration) -> bool {
    let end = tokio::time::Instant::now() + wait;
    let mut chunk = [0u8; 4096];
    while tokio::time::Instant::now() < end {
        if acc.to_lowercase().contains(needle) {
            return true;
        }
        match tokio::time::timeout(Duration::from_millis(400), s.read(&mut chunk)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => acc.push_str(&String::from_utf8_lossy(&strip_iac(&chunk[..n]))),
            Ok(Err(_)) => break,
            Err(_) => {}
        }
    }
    acc.to_lowercase().contains(needle)
}

/// Quita las secuencias de negociación telnet (IAC …).
pub fn strip_iac(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == 255 && i + 1 < b.len() {
            i += if b[i + 1] >= 251 { 3 } else { 2 };
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

async fn telnet(port: u16, password: &str, cmd: &str) -> Result<String, String> {
    let mut s = tokio::time::timeout(IO_TIMEOUT, TcpStream::connect(("127.0.0.1", port)))
        .await
        .map_err(|_| "La consola telnet no está disponible todavía".to_string())?
        .map_err(|e| format!("La consola telnet no está disponible: {e}"))?;
    let mut acc = String::new();
    if read_until(&mut s, &mut acc, "password", Duration::from_secs(3)).await {
        s.write_all(format!("{password}\r\n").as_bytes()).await.map_err(|e| e.to_string())?;
        if !read_until(&mut s, &mut acc, "logon successful", Duration::from_secs(4)).await {
            return Err("La consola telnet rechazó la contraseña".into());
        }
    }
    acc.clear();
    s.write_all(format!("{}\r\n", cmd.replace(['\r', '\n'], " ")).as_bytes()).await.map_err(|e| e.to_string())?;
    // La respuesta no tiene marca de fin: se lee hasta que la conexión calla un momento.
    let mut chunk = [0u8; 4096];
    let end = tokio::time::Instant::now() + Duration::from_secs(4);
    while tokio::time::Instant::now() < end {
        match tokio::time::timeout(Duration::from_millis(700), s.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) => break,
            Ok(Ok(n)) => acc.push_str(&String::from_utf8_lossy(&strip_iac(&chunk[..n]))),
            Err(_) => break,
        }
    }
    let _ = s.shutdown().await;
    Ok(acc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rcon_packets_round_trip() {
        let p = rcon_packet(7, 2, "Save");
        assert_eq!(p.len(), 4 + 4 + 4 + 4 + 2);
        let (id, kind, body, used) = rcon_parse(&p).unwrap();
        assert_eq!((id, kind, body.as_str(), used), (7, 2, "Save", p.len()));
        assert!(rcon_parse(&p[..p.len() - 1]).is_none());
        assert!(rcon_parse(&[1, 0]).is_none());
    }

    #[test]
    fn counts_palworld_players() {
        assert_eq!(summarize_players("name,playeruid,steamid\nAna,1,2\nBeto,3,4\n"), "Jugadores conectados: 2");
        assert_eq!(summarize_players("name,playeruid,steamid"), "Jugadores conectados: 0");
    }

    #[test]
    fn telnet_negotiation_is_removed() {
        assert_eq!(strip_iac(&[255, 251, 1, b'h', b'i', 255, 241]), b"hi");
    }

    #[tokio::test]
    async fn rcon_talks_to_a_fake_server() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 256];
            let mut step = 0;
            loop {
                let n = s.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                while let Some((id, kind, body, used)) = rcon_parse(&buf) {
                    buf.drain(..used);
                    if kind == 3 {
                        let ok = body == "pw";
                        s.write_all(&rcon_packet(if ok { id } else { -1 }, 2, "")).await.unwrap();
                    } else {
                        step += 1;
                        s.write_all(&rcon_packet(id, 0, &format!("ok {body} {step}"))).await.unwrap();
                    }
                }
            }
        });
        let r = Remote::Rcon { port, password: "pw".into() };
        assert_eq!(exec(&r, "Save").await.unwrap(), "ok Save 1");
        let bad = Remote::Rcon { port, password: "x".into() };
        assert!(exec(&bad, "Save").await.is_err());
    }
}
