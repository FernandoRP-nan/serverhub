//! Código de invitación `SH1-<base64url(json)>`.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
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
}
