//! "Probar conexión": un ping RakNet sin conexión por UDP al puerto del servidor.
//! Solo comprueba que el host es alcanzable desde aquí, no que el juego vaya a aceptarte.

use serde::Serialize;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

/// Marca "offline message" de RakNet.
pub const MAGIC: [u8; 16] = [0x00, 0xff, 0xff, 0x00, 0xfe, 0xfe, 0xfe, 0xfe, 0xfd, 0xfd, 0xfd, 0xfd, 0x12, 0x34, 0x56, 0x78];
const ID_UNCONNECTED_PING: u8 = 0x01;
const ID_UNCONNECTED_PONG: u8 = 0x1c;
const TRIES: usize = 3;
const WAIT: Duration = Duration::from_millis(1500);

/// ID_UNCONNECTED_PING: id + marca de tiempo (8 bytes BE) + magic + GUID del cliente (8 bytes BE).
pub fn build_ping(timestamp: u64, guid: u64) -> Vec<u8> {
    let mut v = Vec::with_capacity(33);
    v.push(ID_UNCONNECTED_PING);
    v.extend_from_slice(&timestamp.to_be_bytes());
    v.extend_from_slice(&MAGIC);
    v.extend_from_slice(&guid.to_be_bytes());
    v
}

/// Respuesta válida: cualquier datagrama (algunos servidores contestan con otro tipo); `true` en el
/// segundo campo si además es un pong estándar.
pub fn parse_reply(buf: &[u8]) -> Option<bool> {
    if buf.is_empty() {
        None
    } else {
        Some(buf[0] == ID_UNCONNECTED_PONG)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TargetResult {
    pub addr: String,
    pub ok: bool,
    pub rtt_ms: Option<u64>,
    pub pong: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    pub public: Option<TargetResult>,
    pub lan: Option<TargetResult>,
}

async fn probe_addr(addr: SocketAddr) -> TargetResult {
    let mut res = TargetResult { addr: addr.to_string(), ok: false, rtt_ms: None, pong: false };
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else { return res };
    if sock.connect(addr).await.is_err() {
        return res;
    }
    let guid = uuid::Uuid::new_v4().as_u128() as u64;
    let mut buf = [0u8; 1500];
    for _ in 0..TRIES {
        let ts = chrono::Utc::now().timestamp_millis() as u64;
        let t0 = Instant::now();
        if sock.send(&build_ping(ts, guid)).await.is_err() {
            continue;
        }
        match tokio::time::timeout(WAIT, sock.recv(&mut buf)).await {
            Ok(Ok(n)) => {
                if let Some(pong) = parse_reply(&buf[..n]) {
                    res.ok = true;
                    res.pong = pong;
                    res.rtt_ms = Some(t0.elapsed().as_millis() as u64);
                    return res;
                }
            }
            Ok(Err(_)) => tokio::time::sleep(Duration::from_millis(300)).await,
            Err(_) => {}
        }
    }
    res
}

async fn resolve(host: &str, port: u16) -> Option<SocketAddr> {
    tokio::net::lookup_host((host, port)).await.ok()?.find(|a| a.is_ipv4())
}

pub async fn probe(public_ip: Option<&str>, lan_ip: Option<&str>, port: u16) -> ProbeResult {
    let mut out = ProbeResult { public: None, lan: None };
    if let Some(a) = match public_ip {
        Some(h) if !h.trim().is_empty() => resolve(h.trim(), port).await,
        _ => None,
    } {
        out.public = Some(probe_addr(a).await);
    }
    if let Some(a) = match lan_ip {
        Some(h) if !h.trim().is_empty() => resolve(h.trim(), port).await,
        _ => None,
    } {
        out.lan = Some(probe_addr(a).await);
    }
    out
}

#[tauri::command]
pub async fn probe_connection(host: Option<String>, lan_ip: Option<String>, port: u16) -> Result<ProbeResult, String> {
    if host.as_deref().map(str::trim).unwrap_or("").is_empty() && lan_ip.as_deref().map(str::trim).unwrap_or("").is_empty() {
        return Err("No hay ninguna IP que probar".into());
    }
    Ok(probe(host.as_deref(), lan_ip.as_deref(), port).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_layout() {
        let p = build_ping(0x0102030405060708, 0xAABBCCDDEEFF0011);
        assert_eq!(p.len(), 33);
        assert_eq!(p[0], 0x01);
        assert_eq!(&p[1..9], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&p[9..25], &MAGIC);
        assert_eq!(&p[25..], &[0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x00, 0x11]);
    }

    #[test]
    fn reply_parsing() {
        assert_eq!(parse_reply(&[]), None);
        assert_eq!(parse_reply(&[0x1c, 0, 0]), Some(true));
        assert_eq!(parse_reply(&[0x05]), Some(false));
    }

    #[tokio::test]
    async fn probe_loopback_echo() {
        let srv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = srv.local_addr().unwrap();
        tokio::spawn(async move {
            let mut b = [0u8; 64];
            let (n, from) = srv.recv_from(&mut b).await.unwrap();
            assert_eq!(b[0], 0x01);
            let mut r = vec![0x1c];
            r.extend_from_slice(&b[1..n.min(9)]);
            srv.send_to(&r, from).await.unwrap();
        });
        let r = probe_addr(addr).await;
        assert!(r.ok && r.pong);
    }
}
