//! Importación automática del "Servidor 1" existente (solo Linux).

use crate::models::{Config, Installation, ServerInstance};
use crate::steam::read_manifest;
use std::path::Path;

/// Extrae la contraseña tras `-ADMINPASSWORD` (sin distinguir mayúsculas).
pub fn parse_admin_password(script: &str) -> Option<String> {
    for line in script.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(i) = lower.find("-adminpassword") else { continue };
        let rest = line[i + "-adminpassword".len()..].trim_start_matches([' ', '=', '\t']);
        let tok = if let Some(r) = rest.strip_prefix('"') {
            r.split('"').next().unwrap_or("")
        } else if let Some(r) = rest.strip_prefix('\'') {
            r.split('\'').next().unwrap_or("")
        } else {
            rest.split_whitespace().next().unwrap_or("")
        };
        if !tok.is_empty() {
            return Some(tok.to_string());
        }
    }
    None
}

/// Importa Servidor 1 si existe. Devuelve true si se añadió algo.
#[cfg(unix)]
pub fn import_server1(home: &Path, cfg: &mut Config) -> Result<bool, String> {
    let server_dir = home.join(".local/share/Steam/steamapps/common/Project Zomboid Dedicated Server");
    let script = home.join(".local/bin/pzserver");
    if !server_dir.is_dir() {
        return Ok(false);
    }
    let data_dir = home.join("Zomboid");
    let server_name = "servertest".to_string();
    if cfg
        .instances
        .iter()
        .any(|i| i.data_dir == data_dir && i.server_name == server_name)
    {
        return Ok(false);
    }
    let manifest = read_manifest(&server_dir, 380870).unwrap_or_default();
    let branch = manifest.branch.clone().unwrap_or_else(|| "public".into());
    let inst_id = match cfg.installations.iter().find(|i| i.path == server_dir) {
        Some(i) => i.id.clone(),
        None => {
            let id = uuid::Uuid::new_v4().to_string();
            cfg.installations.push(Installation {
                id: id.clone(),
                provider: "zomboid".into(),
                app_id: 380870,
                branch,
                path: server_dir,
                buildid: manifest.buildid,
                managed: false,
            });
            id
        }
    };
    let password = std::fs::read_to_string(&script)
        .ok()
        .and_then(|s| parse_admin_password(&s))
        .unwrap_or_else(crate::util::random_password);
    cfg.instances.push(ServerInstance {
        id: uuid::Uuid::new_v4().to_string(),
        name: "Servidor 1".into(),
        provider: "zomboid".into(),
        installation_id: inst_id,
        server_name,
        data_dir,
        admin_password: password,
        auto_update_on_start: true,
        extra_args: vec![],
        memory_gb: None,
        use_official_script: false,
        created_at: chrono::Utc::now(),
        shared: None,
    });
    Ok(true)
}

#[cfg(not(unix))]
pub fn import_server1(_home: &Path, _cfg: &mut Config) -> Result<bool, String> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_parsing() {
        let s = "#!/bin/bash\ncd x\n./start-server.sh -ADMINPASSWORD s3cret! -servername servertest\n";
        assert_eq!(parse_admin_password(s).as_deref(), Some("s3cret!"));
        let s = "./start-server.sh -servername a -adminpassword \"con espacio\" -x";
        assert_eq!(parse_admin_password(s).as_deref(), Some("con espacio"));
        assert_eq!(parse_admin_password("echo hola"), None);
    }

    #[cfg(unix)]
    #[test]
    fn import_from_fake_home() {
        let h = tempfile::tempdir().unwrap();
        let sd = h.path().join(".local/share/Steam/steamapps/common/Project Zomboid Dedicated Server/steamapps");
        std::fs::create_dir_all(&sd).unwrap();
        std::fs::write(sd.join("appmanifest_380870.acf"), "\"AppState\"\n{\n\"buildid\" \"5\"\n\"UserConfig\"\n{\n\"BetaKey\" \"unstable\"\n}\n}\n").unwrap();
        std::fs::create_dir_all(h.path().join(".local/bin")).unwrap();
        std::fs::write(h.path().join(".local/bin/pzserver"), "./start-server.sh -ADMINPASSWORD pw1 -servername servertest").unwrap();
        let mut cfg = Config::default();
        assert!(import_server1(h.path(), &mut cfg).unwrap());
        assert_eq!(cfg.installations[0].branch, "unstable");
        assert_eq!(cfg.installations[0].buildid.as_deref(), Some("5"));
        assert!(!cfg.installations[0].managed);
        assert_eq!(cfg.instances[0].admin_password, "pw1");
        assert!(!import_server1(h.path(), &mut cfg).unwrap());
    }
}
