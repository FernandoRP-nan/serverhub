//! Código de invitación `SH1-<base64url(json)>`.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use crate::cloud::s3::CloudConfig;
use serde::{Deserialize, Serialize};

pub const PREFIX: &str = "SH1-";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    pub v: u8,
    pub group_id: String,
    pub folder_id: String,
    pub folder_label: String,
    pub owner_device_id: String,
    pub owner_name: String,
    pub provider: String,
    pub branch: String,
    pub server_name: String,
    pub display_name: String,
    pub admin_password: String,
}

/// Identificador seguro para rutas y patrones de .stignore.
pub fn is_safe_ident(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// ID de dispositivo de Syncthing: grupos A-Z2-7 separados por '-'.
pub fn is_device_id(s: &str) -> bool {
    s.len() == 63
        && s.split('-').count() == 8
        && s.chars().all(|c| c == '-' || c.is_ascii_uppercase() || ('2'..='7').contains(&c))
}

impl Invite {
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).expect("serializable");
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(json))
    }

    pub fn decode(code: &str) -> Result<Invite, String> {
        let bad = || "Código de invitación no válido".to_string();
        let compact: String = code.split_whitespace().collect();
        let body = compact.strip_prefix(PREFIX).ok_or_else(bad)?;
        let bytes = URL_SAFE_NO_PAD.decode(body.trim_end_matches('=')).map_err(|_| bad())?;
        let inv: Invite = serde_json::from_slice(&bytes).map_err(|_| bad())?;
        if inv.v != 1 {
            return Err("Este código es de una versión de ServerHub más nueva; actualiza la aplicación".into());
        }
        if !is_safe_ident(&inv.folder_id)
            || !is_safe_ident(&inv.group_id)
            || !is_safe_ident(&inv.server_name)
            || !is_device_id(&inv.owner_device_id)
            || inv.provider.is_empty()
            || inv.display_name.trim().is_empty()
        {
            return Err(bad());
        }
        Ok(inv)
    }
}

pub const PREFIX_V2: &str = "SH2-";

/// Acceso a la nube del grupo que viaja dentro del código v2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudInvite {
    pub provider: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key_id: String,
    pub secret: String,
    #[serde(default = "yes")]
    pub atomic_lock: bool,
}

fn yes() -> bool {
    true
}

/// Invitación de un grupo en la nube (`SH2-...`): no usa Syncthing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteV2 {
    pub v: u8,
    pub group_id: String,
    pub folder_id: String,
    pub owner_name: String,
    pub provider: String,
    pub branch: String,
    pub server_name: String,
    pub display_name: String,
    pub admin_password: String,
    pub cloud: CloudInvite,
    /// Túnel de playit.gg del grupo (con su secreto). Opcional: las invitaciones anteriores no lo traen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tunnel: Option<crate::tunnel::TunnelInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum AnyInvite {
    V1(Invite),
    V2(InviteV2),
}

impl From<&CloudConfig> for CloudInvite {
    fn from(c: &CloudConfig) -> Self {
        CloudInvite {
            provider: c.provider.clone(),
            endpoint: c.endpoint.clone(),
            region: c.region.clone(),
            bucket: c.bucket.clone(),
            prefix: c.prefix.clone(),
            access_key_id: c.access_key_id.clone(),
            secret: c.secret.clone(),
            atomic_lock: c.atomic_lock,
        }
    }
}

impl From<&CloudInvite> for CloudConfig {
    fn from(c: &CloudInvite) -> Self {
        CloudConfig {
            provider: c.provider.clone(),
            endpoint: c.endpoint.clone(),
            region: c.region.clone(),
            bucket: c.bucket.clone(),
            prefix: c.prefix.clone(),
            access_key_id: c.access_key_id.clone(),
            secret: c.secret.clone(),
            atomic_lock: c.atomic_lock,
        }
    }
}

impl InviteV2 {
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).expect("serializable");
        format!("{PREFIX_V2}{}", URL_SAFE_NO_PAD.encode(json))
    }

    pub fn decode(code: &str) -> Result<InviteV2, String> {
        let bad = || "Código de invitación no válido".to_string();
        let compact: String = code.split_whitespace().collect();
        let body = compact.strip_prefix(PREFIX_V2).ok_or_else(bad)?;
        let bytes = URL_SAFE_NO_PAD.decode(body.trim_end_matches('=')).map_err(|_| bad())?;
        let inv: InviteV2 = serde_json::from_slice(&bytes).map_err(|_| bad())?;
        if inv.v != 2 {
            return Err("Este código es de una versión de ServerHub más nueva; actualiza la aplicación".into());
        }
        let c = &inv.cloud;
        let prefix_ok = c.prefix.starts_with("serverhub/")
            && c.prefix.ends_with('/')
            && !c.prefix.contains("..")
            && !c.prefix.contains("//")
            && c.prefix.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '/' | '.'));
        if !is_safe_ident(&inv.folder_id)
            || !is_safe_ident(&inv.group_id)
            || !is_safe_ident(&inv.server_name)
            || inv.provider.is_empty()
            || inv.display_name.trim().is_empty()
            || !(c.endpoint.starts_with("https://") || c.endpoint.starts_with("http://"))
            || c.bucket.trim().is_empty()
            || c.bucket.contains('/')
            || c.access_key_id.trim().is_empty()
            || c.secret.trim().is_empty()
            || !prefix_ok
        {
            return Err(bad());
        }
        Ok(inv)
    }
}

impl AnyInvite {
    /// Acepta `SH1-` (Syncthing) y `SH2-` (nube).
    pub fn decode(code: &str) -> Result<AnyInvite, String> {
        let compact: String = code.split_whitespace().collect();
        if compact.starts_with(PREFIX_V2) {
            InviteV2::decode(code).map(AnyInvite::V2)
        } else {
            Invite::decode(code).map(AnyInvite::V1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn sample() -> Invite {
        Invite {
            v: 1,
            group_id: "g-1234".into(),
            folder_id: "sh-abcd1234".into(),
            folder_label: "Mundo de Ana".into(),
            owner_device_id: "T2Q7D66-ZFSLYMG-RFWW6HR-VMWEUV7-IPN5QCS-SYORNGC-2J2ALC3-TIBSXQO".into(),
            owner_name: "Ana".into(),
            provider: "zomboid".into(),
            branch: "public".into(),
            server_name: "mundo_ana".into(),
            display_name: "Mundo de Ana".into(),
            admin_password: "p4ss ñ ✓".into(),
        }
    }

    #[test]
    fn roundtrip() {
        let i = sample();
        let code = i.encode();
        assert!(code.starts_with("SH1-"));
        assert!(!code.contains(['+', '/', '=']));
        assert_eq!(Invite::decode(&code).unwrap(), i);
        // tolerates whitespace/newlines from chat apps
        let spaced = format!("  {}\n{} ", &code[..10], &code[10..]);
        assert_eq!(Invite::decode(&spaced).unwrap(), i);
    }

    #[test]
    fn rejects_garbage() {
        for g in ["", "hola", "SH1-", "SH1-!!!", "SH2-abcd", "SH1-e30", "SH1-bm8gZXMganNvbg"] {
            assert!(Invite::decode(g).is_err(), "{g}");
        }
    }

    #[test]
    fn rejects_unsafe_fields() {
        let mut i = sample();
        i.server_name = "../etc".into();
        assert!(Invite::decode(&i.encode()).is_err());
        let mut i = sample();
        i.owner_device_id = "nope".into();
        assert!(Invite::decode(&i.encode()).is_err());
        let mut i = sample();
        i.folder_id = "a/b".into();
        assert!(Invite::decode(&i.encode()).is_err());
        let mut i = sample();
        i.v = 2;
        assert!(Invite::decode(&i.encode()).unwrap_err().contains("más nueva"));
    }

    #[test]
    fn invite_v2_roundtrip_and_v1_compat() {
        let v2 = InviteV2 {
            v: 2,
            group_id: "g-1234".into(),
            folder_id: "sh-abcd1234".into(),
            owner_name: "Ana".into(),
            provider: "zomboid".into(),
            branch: "public".into(),
            server_name: "mundo".into(),
            display_name: "Mundo de Ana".into(),
            admin_password: "pw".into(),
            cloud: CloudInvite {
                provider: "r2".into(),
                endpoint: "https://abc.r2.cloudflarestorage.com".into(),
                region: "auto".into(),
                bucket: "serverhub".into(),
                prefix: "serverhub/g-1234/".into(),
                access_key_id: "AK".into(),
                secret: "SK+/=".into(),
                atomic_lock: true,
            },
            tunnel: None,
        };
        let code = v2.encode();
        assert!(code.starts_with("SH2-"));
        assert_eq!(AnyInvite::decode(&code).unwrap(), AnyInvite::V2(v2.clone()));
        let spaced = format!("  {}\n{} ", &code[..20], &code[20..]);
        assert_eq!(InviteV2::decode(&spaced).unwrap(), v2);
        // SH1 sigue funcionando
        let v1 = sample();
        assert_eq!(AnyInvite::decode(&v1.encode()).unwrap(), AnyInvite::V1(v1));
        // un SH2 no se decodifica como SH1 ni al revés
        assert!(Invite::decode(&code).is_err());
        assert!(InviteV2::decode(&sample().encode()).is_err());
        // validaciones
        let mut bad = v2.clone();
        bad.cloud.prefix = "otro/../x/".into();
        assert!(InviteV2::decode(&bad.encode()).is_err());
        let mut bad = v2.clone();
        bad.cloud.endpoint = "ftp://x".into();
        assert!(InviteV2::decode(&bad.encode()).is_err());
        let mut bad = v2;
        bad.v = 3;
        assert!(InviteV2::decode(&bad.encode()).unwrap_err().contains("más nueva"));
        // la configuración de nube se reconstruye idéntica
        let cfg: CloudConfig = (&InviteV2::decode(&code).unwrap().cloud).into();
        assert_eq!(CloudInvite::from(&cfg), InviteV2::decode(&code).unwrap().cloud);
    }

    #[test]
    fn invite_v2_with_tunnel_roundtrip_and_old_code_compat() {
        let mut v2 = InviteV2 {
            v: 2,
            group_id: "g-1234".into(),
            folder_id: "sh-abcd1234".into(),
            owner_name: "Ana".into(),
            provider: "zomboid".into(),
            branch: "public".into(),
            server_name: "mundo".into(),
            display_name: "Mundo".into(),
            admin_password: "pw".into(),
            cloud: CloudInvite {
                provider: "r2".into(),
                endpoint: "https://abc.r2.cloudflarestorage.com".into(),
                region: "auto".into(),
                bucket: "serverhub".into(),
                prefix: "serverhub/g-1234/".into(),
                access_key_id: "AK".into(),
                secret: "SK".into(),
                atomic_lock: true,
            },
            tunnel: None,
        };
        // Sin túnel el JSON no cambia respecto a las invitaciones anteriores (sin la clave `tunnel`).
        let plain = v2.encode();
        let body = URL_SAFE_NO_PAD.decode(plain.strip_prefix(PREFIX_V2).unwrap()).unwrap();
        assert!(!String::from_utf8(body).unwrap().contains("tunnel"));
        assert_eq!(InviteV2::decode(&plain).unwrap().tunnel, None);
        v2.tunnel = Some(crate::tunnel::TunnelInfo {
            secret: "00ff".into(),
            tunnel_id: "t-1".into(),
            host: "203.0.113.9".into(),
            hostname: "ex.example".into(),
            port: 10233,
            udp_port: 10234,
        });
        let code = v2.encode();
        assert_eq!(InviteV2::decode(&code).unwrap(), v2);
    }
}
