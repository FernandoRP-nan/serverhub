//! Almacén S3 mínimo: firma SigV4 a mano sobre reqwest (rustls), sin el SDK de AWS.
//! Compatible con Cloudflare R2, Backblaze B2 y S3 genérico (direccionamiento por ruta).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

// ---------- errores ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudError {
    NotFound,
    /// If-Match / If-None-Match no se cumple (alguien se nos adelantó).
    PreconditionFailed,
    Auth(String),
    Http { status: u16, msg: String },
    Network(String),
    Other(String),
}

impl fmt::Display for CloudError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CloudError::NotFound => write!(f, "No existe en la nube"),
            CloudError::PreconditionFailed => write!(f, "Alguien modificó la nube a la vez"),
            CloudError::Auth(m) => write!(f, "La nube rechazó las credenciales: {m}"),
            CloudError::Http { status, msg } => write!(f, "La nube respondió HTTP {status}: {msg}"),
            CloudError::Network(m) => write!(f, "Sin conexión con la nube: {m}"),
            CloudError::Other(m) => write!(f, "{m}"),
        }
    }
}

impl From<CloudError> for String {
    fn from(e: CloudError) -> String {
        e.to_string()
    }
}

impl CloudError {
    /// Errores que merecen reintento (red o servidor).
    pub fn is_transient(&self) -> bool {
        match self {
            CloudError::Network(_) => true,
            CloudError::Http { status, .. } => *status >= 500 || *status == 429 || *status == 408,
            _ => false,
        }
    }
}

pub type CResult<T> = Result<T, CloudError>;

// ---------- trait ----------

#[derive(Debug, Clone)]
pub struct Object {
    pub bytes: Vec<u8>,
    pub etag: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectInfo {
    pub key: String,
    pub size: u64,
    pub etag: String,
    pub last_modified: Option<DateTime<Utc>>,
}

#[async_trait]
pub trait CloudStore: Send + Sync {
    /// `range` = (primer byte, último byte) inclusivos.
    async fn get(&self, key: &str, range: Option<(u64, u64)>) -> CResult<Object>;
    async fn put(&self, key: &str, bytes: Vec<u8>) -> CResult<String>;
    async fn put_if_none_match(&self, key: &str, bytes: Vec<u8>) -> CResult<String>;
    async fn put_if_match(&self, key: &str, bytes: Vec<u8>, etag: &str) -> CResult<String>;
    async fn delete(&self, key: &str) -> CResult<()>;
    /// Borra solo si el ETag sigue siendo `etag`. Devuelve false si ya no coincide.
    async fn delete_if_match(&self, key: &str, etag: &str) -> CResult<bool> {
        match self.head(key).await? {
            Some(i) if i.etag == etag => {
                self.delete(key).await?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }
    async fn list(&self, prefix: &str) -> CResult<Vec<ObjectInfo>>;
    async fn head(&self, key: &str) -> CResult<Option<ObjectInfo>>;
}

// ---------- configuración ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudConfig {
    /// "r2" | "b2" | "s3"
    pub provider: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    /// Prefijo de las claves, con barra final (`serverhub/<grupo>/`).
    pub prefix: String,
    pub access_key_id: String,
    pub secret: String,
    /// El almacén respeta If-Match/If-None-Match (bloqueo atómico). Se detecta al probar la conexión.
    #[serde(default = "yes")]
    pub atomic_lock: bool,
}

fn yes() -> bool {
    true
}

/// Lo que escribe el usuario en el formulario.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudInput {
    pub provider: String,
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret: String,
}

impl CloudConfig {
    pub fn from_input(i: &CloudInput, prefix: &str) -> Result<CloudConfig, String> {
        let provider = i.provider.trim().to_string();
        let (endpoint, region) = match provider.as_str() {
            "r2" => {
                let acc = i.account_id.trim();
                if acc.is_empty() || !acc.chars().all(|c| c.is_ascii_alphanumeric()) {
                    return Err("El Account ID de Cloudflare no es válido (solo letras y números)".into());
                }
                (format!("https://{acc}.r2.cloudflarestorage.com"), "auto".to_string())
            }
            "b2" | "s3" => {
                let ep = i.endpoint.trim().trim_end_matches('/').to_string();
                if !(ep.starts_with("https://") || ep.starts_with("http://")) {
                    return Err("El endpoint debe empezar por https://".into());
                }
                let mut region = i.region.trim().to_string();
                if region.is_empty() {
                    // s3.<región>.backblazeb2.com
                    region = ep
                        .split("//")
                        .nth(1)
                        .and_then(|h| h.strip_prefix("s3."))
                        .and_then(|h| h.split('.').next())
                        .filter(|r| !r.is_empty() && provider == "b2")
                        .unwrap_or("us-east-1")
                        .to_string();
                }
                (ep, region)
            }
            _ => return Err("Proveedor no soportado".into()),
        };
        let bucket = i.bucket.trim().to_string();
        if bucket.is_empty() || bucket.contains('/') {
            return Err("Escribe el nombre del bucket".into());
        }
        if i.access_key_id.trim().is_empty() || i.secret.trim().is_empty() {
            return Err("Faltan el Access Key ID o el Secret".into());
        }
        Ok(CloudConfig {
            provider,
            endpoint,
            region,
            bucket,
            prefix: prefix.to_string(),
            access_key_id: i.access_key_id.trim().to_string(),
            secret: i.secret.trim().to_string(),
            atomic_lock: true,
        })
    }
}

// ---------- SigV4 ----------

type HmacSha256 = Hmac<Sha256>;

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut m = HmacSha256::new_from_slice(key).expect("hmac acepta cualquier clave");
    m.update(data);
    m.finalize().into_bytes().to_vec()
}

pub fn hex(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push(H[(x >> 4) as usize] as char);
        s.push(H[(x & 15) as usize] as char);
    }
    s
}

pub fn sha256_hex(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

/// Codificación URI de AWS (RFC 3986; `/` solo se respeta si `keep_slash`).
pub fn uri_encode(s: &str, keep_slash: bool) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b'/' if keep_slash => o.push('/'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

pub fn signing_key(secret: &str, date: &str, region: &str, service: &str) -> Vec<u8> {
    let k = hmac(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let k = hmac(&k, region.as_bytes());
    let k = hmac(&k, service.as_bytes());
    hmac(&k, b"aws4_request")
}

pub struct SignInput<'a> {
    pub method: &'a str,
    /// Ruta ya codificada.
    pub canonical_uri: &'a str,
    /// Pares (nombre, valor) sin codificar.
    pub query: &'a [(String, String)],
    /// Cabeceras a firmar: nombres en minúsculas.
    pub headers: &'a BTreeMap<String, String>,
    pub payload_hash: &'a str,
    pub amz_date: &'a str, // 20130524T000000Z
    pub region: &'a str,
    pub service: &'a str,
    pub access_key: &'a str,
    pub secret: &'a str,
}

/// Devuelve (cabecera Authorization, firma hex).
pub fn sign(i: &SignInput) -> (String, String) {
    let mut q: Vec<(String, String)> =
        i.query.iter().map(|(k, v)| (uri_encode(k, false), uri_encode(v, false))).collect();
    q.sort();
    let cq = q.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let ch: String = i.headers.iter().map(|(k, v)| format!("{k}:{}\n", v.trim())).collect();
    let signed = i.headers.keys().cloned().collect::<Vec<_>>().join(";");
    let creq = format!("{}\n{}\n{}\n{}\n{}\n{}", i.method, i.canonical_uri, cq, ch, signed, i.payload_hash);
    let date = &i.amz_date[..8];
    let scope = format!("{date}/{}/{}/aws4_request", i.region, i.service);
    let sts = format!("AWS4-HMAC-SHA256\n{}\n{scope}\n{}", i.amz_date, sha256_hex(creq.as_bytes()));
    let key = signing_key(i.secret, date, i.region, i.service);
    let sig = hex(&hmac(&key, sts.as_bytes()));
    (
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={sig}",
            i.access_key
        ),
        sig,
    )
}

// ---------- cliente ----------

pub struct S3Store {
    http: reqwest::Client,
    cfg: CloudConfig,
    host: String,
}

fn unquote(etag: &str) -> String {
    etag.trim().trim_start_matches("W/").trim_matches('"').to_string()
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn xml_tag<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let a = s.find(&open)? + open.len();
    let b = s[a..].find(&format!("</{tag}>"))? + a;
    Some(&s[a..b])
}

/// Interpreta una página de ListObjectsV2: (objetos, siguiente token si está truncada).
pub fn parse_list(xml: &str) -> (Vec<ObjectInfo>, Option<String>) {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(a) = rest.find("<Contents>") {
        let Some(b) = rest[a..].find("</Contents>") else { break };
        let c = &rest[a..a + b];
        if let Some(key) = xml_tag(c, "Key") {
            out.push(ObjectInfo {
                key: xml_unescape(key),
                size: xml_tag(c, "Size").and_then(|s| s.trim().parse().ok()).unwrap_or(0),
                etag: xml_tag(c, "ETag").map(|e| unquote(&xml_unescape(e))).unwrap_or_default(),
                last_modified: xml_tag(c, "LastModified")
                    .and_then(|d| DateTime::parse_from_rfc3339(d.trim()).ok())
                    .map(|d| d.with_timezone(&Utc)),
            });
        }
        rest = &rest[a + b..];
    }
    let truncated = xml_tag(xml, "IsTruncated").map(|t| t.trim() == "true").unwrap_or(false);
    let token = if truncated { xml_tag(xml, "NextContinuationToken").map(xml_unescape) } else { None };
    (out, token)
}

impl S3Store {
    pub fn new(cfg: CloudConfig) -> Result<S3Store, String> {
        let url = reqwest::Url::parse(&cfg.endpoint).map_err(|e| format!("Endpoint no válido: {e}"))?;
        let host = match (url.host_str(), url.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_string(),
            _ => return Err("Endpoint sin host".into()),
        };
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(180))
            .pool_max_idle_per_host(16)
            .user_agent("ServerHub")
            .build()
            .map_err(|e| e.to_string())?;
        Ok(S3Store { http, cfg, host })
    }

    fn full_key(&self, key: &str) -> String {
        format!("{}{key}", self.cfg.prefix)
    }

    async fn send(
        &self,
        method: reqwest::Method,
        key: Option<&str>,
        query: &[(String, String)],
        extra: &[(&str, String)],
        body: Vec<u8>,
    ) -> CResult<reqwest::Response> {
        let path = match key {
            Some(k) => format!("/{}/{}", self.cfg.bucket, self.full_key(k)),
            None => format!("/{}", self.cfg.bucket),
        };
        let canonical_uri = uri_encode(&path, true);
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let payload = sha256_hex(&body);
        let mut hs: BTreeMap<String, String> = BTreeMap::new();
        hs.insert("host".into(), self.host.clone());
        hs.insert("x-amz-content-sha256".into(), payload.clone());
        hs.insert("x-amz-date".into(), amz_date.clone());
        for (k, v) in extra {
            hs.insert(k.to_string(), v.clone());
        }
        let (auth, _) = sign(&SignInput {
            method: method.as_str(),
            canonical_uri: &canonical_uri,
            query,
            headers: &hs,
            payload_hash: &payload,
            amz_date: &amz_date,
            region: &self.cfg.region,
            service: "s3",
            access_key: &self.cfg.access_key_id,
            secret: &self.cfg.secret,
        });
        let mut url = format!("{}{canonical_uri}", self.cfg.endpoint.trim_end_matches('/'));
        if !query.is_empty() {
            let qs: Vec<String> =
                query.iter().map(|(k, v)| format!("{}={}", uri_encode(k, false), uri_encode(v, false))).collect();
            url.push('?');
            url.push_str(&qs.join("&"));
        }
        let mut rb = self.http.request(method, url).header("Authorization", auth);
        for (k, v) in &hs {
            if k != "host" {
                rb = rb.header(k.as_str(), v.as_str());
            }
        }
        if !body.is_empty() {
            rb = rb.body(body);
        }
        rb.send().await.map_err(|e| CloudError::Network(clean_err(&e)))
    }

    /// Envío con reintentos ante fallos de red/servidor (solo para operaciones idempotentes).
    async fn send_retry(
        &self,
        method: reqwest::Method,
        key: Option<&str>,
        query: &[(String, String)],
        extra: &[(&str, String)],
        body: &[u8],
    ) -> CResult<reqwest::Response> {
        let mut last = CloudError::Other("sin intentos".into());
        for attempt in 0..4u32 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(400 * (1 << attempt))).await;
            }
            match self.send(method.clone(), key, query, extra, body.to_vec()).await {
                Ok(r) if r.status().is_server_error() || r.status().as_u16() == 429 => {
                    let e = error_from(r).await;
                    last = e;
                }
                Ok(r) => return Ok(r),
                Err(e) if e.is_transient() => last = e,
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }
}

fn clean_err(e: &reqwest::Error) -> String {
    // Nunca incluir la URL completa con parámetros: solo el motivo.
    let mut s = if e.is_timeout() {
        "tiempo de espera agotado".to_string()
    } else if e.is_connect() {
        "no se pudo conectar".to_string()
    } else {
        "error de red".to_string()
    };
    if let Some(src) = std::error::Error::source(e) {
        s.push_str(&format!(" ({src})"));
    }
    s
}

async fn error_from(r: reqwest::Response) -> CloudError {
    let status = r.status().as_u16();
    let body = r.text().await.unwrap_or_default();
    let code = xml_tag(&body, "Code").unwrap_or("").to_string();
    let msg = xml_tag(&body, "Message").map(xml_unescape).unwrap_or_default();
    match status {
        404 => CloudError::NotFound,
        412 => CloudError::PreconditionFailed,
        401 | 403 => CloudError::Auth(if msg.is_empty() { code } else { msg }),
        409 if code == "ConditionalRequestConflict" || code == "OperationAborted" => CloudError::PreconditionFailed,
        _ => CloudError::Http { status, msg: if msg.is_empty() { code } else { format!("{code}: {msg}") } },
    }
}

#[async_trait]
impl CloudStore for S3Store {
    async fn get(&self, key: &str, range: Option<(u64, u64)>) -> CResult<Object> {
        let mut extra = vec![];
        if let Some((a, b)) = range {
            extra.push(("range", format!("bytes={a}-{b}")));
        }
        let r = self.send_retry(reqwest::Method::GET, Some(key), &[], &extra, &[]).await?;
        if !r.status().is_success() {
            return Err(error_from(r).await);
        }
        let etag = r.headers().get("etag").and_then(|v| v.to_str().ok()).map(unquote).unwrap_or_default();
        let ranged_ok = r.status().as_u16() == 206 || range.is_none();
        let bytes = r.bytes().await.map_err(|e| CloudError::Network(clean_err(&e)))?.to_vec();
        if !ranged_ok {
            // Un 200 con rango pedido puede ser un cuerpo entero: solo vale si coincide con lo pedido.
            let (a, b) = range.expect("rango");
            if a != 0 || bytes.len() as u64 != b - a + 1 {
                return Err(CloudError::Other("El almacén ignoró el rango pedido".into()));
            }
        }
        Ok(Object { bytes, etag })
    }

    async fn put(&self, key: &str, bytes: Vec<u8>) -> CResult<String> {
        let r = self.send_retry(reqwest::Method::PUT, Some(key), &[], &[], &bytes).await?;
        if !r.status().is_success() {
            return Err(error_from(r).await);
        }
        Ok(r.headers().get("etag").and_then(|v| v.to_str().ok()).map(unquote).unwrap_or_default())
    }

    async fn put_if_none_match(&self, key: &str, bytes: Vec<u8>) -> CResult<String> {
        let r = self.send(reqwest::Method::PUT, Some(key), &[], &[("if-none-match", "*".into())], bytes).await?;
        if !r.status().is_success() {
            return Err(error_from(r).await);
        }
        Ok(r.headers().get("etag").and_then(|v| v.to_str().ok()).map(unquote).unwrap_or_default())
    }

    async fn put_if_match(&self, key: &str, bytes: Vec<u8>, etag: &str) -> CResult<String> {
        let r = self.send(reqwest::Method::PUT, Some(key), &[], &[("if-match", format!("\"{etag}\""))], bytes).await?;
        if !r.status().is_success() {
            return Err(error_from(r).await);
        }
        Ok(r.headers().get("etag").and_then(|v| v.to_str().ok()).map(unquote).unwrap_or_default())
    }

    async fn delete(&self, key: &str) -> CResult<()> {
        let r = self.send_retry(reqwest::Method::DELETE, Some(key), &[], &[], &[]).await?;
        if r.status().is_success() || r.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(error_from(r).await)
        }
    }

    async fn list(&self, prefix: &str) -> CResult<Vec<ObjectInfo>> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut q = vec![
                ("list-type".to_string(), "2".to_string()),
                ("prefix".to_string(), self.full_key(prefix)),
            ];
            if let Some(t) = &token {
                q.push(("continuation-token".to_string(), t.clone()));
            }
            let r = self.send_retry(reqwest::Method::GET, None, &q, &[], &[]).await?;
            if !r.status().is_success() {
                return Err(error_from(r).await);
            }
            let xml = r.text().await.map_err(|e| CloudError::Network(clean_err(&e)))?;
            let (mut page, next) = parse_list(&xml);
            for o in &mut page {
                o.key = o.key.strip_prefix(&self.cfg.prefix).unwrap_or(&o.key).to_string();
            }
            out.extend(page);
            match next {
                Some(t) => token = Some(t),
                None => break,
            }
        }
        Ok(out)
    }

    async fn head(&self, key: &str) -> CResult<Option<ObjectInfo>> {
        let r = self.send_retry(reqwest::Method::HEAD, Some(key), &[], &[], &[]).await?;
        match r.status().as_u16() {
            404 => Ok(None),
            s if (200..300).contains(&s) => {
                let h = r.headers();
                Ok(Some(ObjectInfo {
                    key: key.to_string(),
                    size: h.get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0),
                    etag: h.get("etag").and_then(|v| v.to_str().ok()).map(unquote).unwrap_or_default(),
                    last_modified: h
                        .get("last-modified")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| DateTime::parse_from_rfc2822(v).ok())
                        .map(|d| d.with_timezone(&Utc)),
                }))
            }
            _ => Err(error_from(r).await),
        }
    }
}

// ---------- almacén en memoria (pruebas) ----------

#[cfg(test)]
pub mod mem {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    type MemObj = (Vec<u8>, String, DateTime<Utc>);
    type GetLog = Vec<(String, Option<(u64, u64)>)>;

    #[derive(Default)]
    pub struct MemStore {
        pub objs: Mutex<HashMap<String, MemObj>>,
        pub gets: Mutex<GetLog>,
        pub counter: Mutex<u64>,
    }

    impl MemStore {
        fn new_etag(&self, b: &[u8]) -> String {
            let mut c = self.counter.lock().unwrap();
            *c += 1;
            format!("{}-{}", &super::sha256_hex(b)[..8], *c)
        }
        pub fn keys(&self) -> Vec<String> {
            let mut k: Vec<String> = self.objs.lock().unwrap().keys().cloned().collect();
            k.sort();
            k
        }
    }

    #[async_trait]
    impl CloudStore for MemStore {
        async fn get(&self, key: &str, range: Option<(u64, u64)>) -> CResult<Object> {
            self.gets.lock().unwrap().push((key.to_string(), range));
            let m = self.objs.lock().unwrap();
            let (b, e, _) = m.get(key).ok_or(CloudError::NotFound)?;
            let bytes = match range {
                Some((a, z)) => b[(a as usize).min(b.len())..((z as usize) + 1).min(b.len())].to_vec(),
                None => b.clone(),
            };
            Ok(Object { bytes, etag: e.clone() })
        }
        async fn put(&self, key: &str, bytes: Vec<u8>) -> CResult<String> {
            let e = self.new_etag(&bytes);
            self.objs.lock().unwrap().insert(key.into(), (bytes, e.clone(), Utc::now()));
            Ok(e)
        }
        async fn put_if_none_match(&self, key: &str, bytes: Vec<u8>) -> CResult<String> {
            let e = self.new_etag(&bytes);
            let mut m = self.objs.lock().unwrap();
            if m.contains_key(key) {
                return Err(CloudError::PreconditionFailed);
            }
            m.insert(key.into(), (bytes, e.clone(), Utc::now()));
            Ok(e)
        }
        async fn put_if_match(&self, key: &str, bytes: Vec<u8>, etag: &str) -> CResult<String> {
            let e = self.new_etag(&bytes);
            let mut m = self.objs.lock().unwrap();
            match m.get(key) {
                Some((_, cur, _)) if cur == etag => {
                    m.insert(key.into(), (bytes, e.clone(), Utc::now()));
                    Ok(e)
                }
                _ => Err(CloudError::PreconditionFailed),
            }
        }
        async fn delete(&self, key: &str) -> CResult<()> {
            self.objs.lock().unwrap().remove(key);
            Ok(())
        }
        async fn list(&self, prefix: &str) -> CResult<Vec<ObjectInfo>> {
            let m = self.objs.lock().unwrap();
            let mut v: Vec<ObjectInfo> = m
                .iter()
                .filter(|(k, _)| k.starts_with(prefix))
                .map(|(k, (b, e, t))| ObjectInfo { key: k.clone(), size: b.len() as u64, etag: e.clone(), last_modified: Some(*t) })
                .collect();
            v.sort_by(|a, b| a.key.cmp(&b.key));
            Ok(v)
        }
        async fn head(&self, key: &str) -> CResult<Option<ObjectInfo>> {
            let m = self.objs.lock().unwrap();
            Ok(m.get(key).map(|(b, e, t)| ObjectInfo { key: key.into(), size: b.len() as u64, etag: e.clone(), last_modified: Some(*t) }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signing_key_aws_vector() {
        // Ejemplo de la documentación de AWS (derivación de la clave de firma).
        let k = signing_key("wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY", "20150830", "us-east-1", "iam");
        assert_eq!(hex(&k), "c4afb1cc5771d871763a393e44b703571b55cc28424d1a5e86da6ed3c154a4b9");
    }

    #[test]
    fn sigv4_iam_vector() {
        let mut h = BTreeMap::new();
        h.insert("content-type".to_string(), "application/x-www-form-urlencoded; charset=utf-8".to_string());
        h.insert("host".to_string(), "iam.amazonaws.com".to_string());
        h.insert("x-amz-date".to_string(), "20150830T123600Z".to_string());
        let q = vec![("Action".to_string(), "ListUsers".to_string()), ("Version".to_string(), "2010-05-08".to_string())];
        let (auth, sig) = sign(&SignInput {
            method: "GET",
            canonical_uri: "/",
            query: &q,
            headers: &h,
            payload_hash: &sha256_hex(b""),
            amz_date: "20150830T123600Z",
            region: "us-east-1",
            service: "iam",
            access_key: "AKIDEXAMPLE",
            secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
        });
        assert_eq!(sig, "5d672d79c15b13162d9279b0855cfba6789a8edb4c82c400e06b5924a6f2b5d7");
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/iam/aws4_request"));
    }

    #[test]
    fn sigv4_s3_get_range_vector() {
        // Ejemplo "GET Object con Range" de la documentación de S3.
        let mut h = BTreeMap::new();
        h.insert("host".to_string(), "examplebucket.s3.amazonaws.com".to_string());
        h.insert("range".to_string(), "bytes=0-9".to_string());
        h.insert("x-amz-content-sha256".to_string(), sha256_hex(b""));
        h.insert("x-amz-date".to_string(), "20130524T000000Z".to_string());
        let (_, sig) = sign(&SignInput {
            method: "GET",
            canonical_uri: "/test.txt",
            query: &[],
            headers: &h,
            payload_hash: &sha256_hex(b""),
            amz_date: "20130524T000000Z",
            region: "us-east-1",
            service: "s3",
            access_key: "AKIAIOSFODNN7EXAMPLE",
            secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        });
        assert_eq!(sig, "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41");
    }

    #[test]
    fn uri_encoding() {
        assert_eq!(uri_encode("/b/serverhub/a b+c/ñ.pack", true), "/b/serverhub/a%20b%2Bc/%C3%B1.pack");
        assert_eq!(uri_encode("a/b", false), "a%2Fb");
    }

    #[test]
    fn list_parse() {
        let xml = r#"<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>tok&amp;1</NextContinuationToken>
        <Contents><Key>p/a&amp;b.pack</Key><LastModified>2026-01-02T03:04:05.000Z</LastModified><ETag>&quot;abc&quot;</ETag><Size>42</Size></Contents>
        <Contents><Key>p/c</Key><ETag>"d"</ETag><Size>7</Size></Contents></ListBucketResult>"#;
        let (v, t) = parse_list(xml);
        assert_eq!(t.as_deref(), Some("tok&1"));
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].key.as_str(), v[0].size, v[0].etag.as_str()), ("p/a&b.pack", 42, "abc"));
        assert!(v[0].last_modified.is_some());
        assert_eq!(v[1].etag, "d");
    }

    #[test]
    fn config_from_input() {
        let i = CloudInput {
            provider: "r2".into(),
            account_id: "abc123".into(),
            endpoint: "".into(),
            region: "".into(),
            bucket: "serverhub".into(),
            access_key_id: "AK".into(),
            secret: "SK".into(),
        };
        let c = CloudConfig::from_input(&i, "serverhub/g/").unwrap();
        assert_eq!(c.endpoint, "https://abc123.r2.cloudflarestorage.com");
        assert_eq!(c.region, "auto");
        let mut b = i.clone();
        b.provider = "b2".into();
        b.endpoint = "https://s3.us-west-004.backblazeb2.com/".into();
        assert_eq!(CloudConfig::from_input(&b, "p/").unwrap().region, "us-west-004");
        b.provider = "x".into();
        assert!(CloudConfig::from_input(&b, "p/").is_err());
    }
}
