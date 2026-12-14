use super::*;
use crate::util::{copy_dir_all, home_dir};
use std::fs;
use std::path::Path;

pub struct Zomboid;

const DEFAULT_PORT: u16 = 16261;
const DEFAULT_UDP: u16 = 16262;
const DEFAULT_RCON: u16 = 27015;

fn st(key: &str, label: &str, kind: SettingKind, help: &str) -> SettingDef {
    SettingDef {
        key: key.into(),
        label: label.into(),
        kind,
        file_id: "ini".into(),
        help: help.into(),
    }
}

impl Zomboid {
    fn ini_path(inst: &ServerInstance) -> PathBuf {
        inst.data_dir
            .join("Server")
            .join(format!("{}.ini", inst.server_name))
    }

    fn port_from_ini(content: &str, key: &str, default: u16) -> u16 {
        ini::get(content, key)
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    }
}

impl GameProvider for Zomboid {
    fn id(&self) -> &'static str {
        "zomboid"
    }
    fn display_name(&self) -> &'static str {
        "Project Zomboid"
    }
    fn steam_app_id(&self) -> Option<u32> {
        Some(380870)
    }
    fn known_branches(&self) -> Vec<BranchInfo> {
        vec![
            BranchInfo {
                key: "public".into(),
                label: "Estable".into(),
            },
            BranchInfo {
                key: "unstable".into(),
                label: "Inestable (beta)".into(),
            },
        ]
    }

    fn build_launch(&self, inst: &ServerInstance, install: &Installation) -> LaunchSpec {
        let mut args: Vec<String> = Vec::new();
        let program;
        if cfg!(windows) {
            program = "cmd";
            args.extend(["/C".to_string(), "StartServer64.bat".to_string()]);
        } else {
            program = "bash";
            args.push("start-server.sh".to_string());
        }
        args.extend([
            "-servername".to_string(),
            inst.server_name.clone(),
            "-adminpassword".into(),
            inst.admin_password.clone(),
        ]);
        if inst.data_dir != self.default_data_dir() {
            args.push(format!("-cachedir={}", inst.data_dir.display()));
        }
        args.extend(inst.extra_args.iter().cloned());
        LaunchSpec {
            program: program.into(),
            args,
            cwd: install.path.clone(),
            env: vec![],
        }
    }

    fn graceful_stop_commands(&self) -> Vec<String> {
        vec!["save".into(), "quit".into()]
    }

    fn console_log_path(&self, inst: &ServerInstance) -> Option<PathBuf> {
        Some(inst.data_dir.join("server-console.txt"))
    }

    fn config_files(&self, inst: &ServerInstance) -> Vec<ConfigFile> {
        let dir = inst.data_dir.join("Server");
        let n = &inst.server_name;
        let f = |id: &str, label: &str, suffix: &str, kind| ConfigFile {
            id: id.into(),
            label: label.into(),
            path: dir.join(format!("{n}{suffix}")),
            kind,
        };
        vec![
            f("ini", "Configuración del servidor (.ini)", ".ini", ConfigKind::Ini),
            f("sandbox", "Opciones del mundo (SandboxVars)", "_SandboxVars.lua", ConfigKind::Lua),
            f("spawnpoints", "Puntos de aparición", "_spawnpoints.lua", ConfigKind::Lua),
            f("spawnregions", "Regiones de aparición", "_spawnregions.lua", ConfigKind::Lua),
        ]
    }

    fn common_settings(&self) -> Vec<SettingDef> {
        use SettingKind::*;
        vec![
            st("PublicName", "Nombre público", Text, "Nombre que ve la gente en la lista de servidores."),
            st("PublicDescription", "Descripción", Text, "Descripción en la lista de servidores."),
            st("ServerWelcomeMessage", "Mensaje de bienvenida", Text, "Se muestra al entrar. Admite <LINE> para saltos de línea."),
            st("Password", "Contraseña del servidor", Password, "Vacía = sin contraseña."),
            st("MaxPlayers", "Jugadores máximos", Number, "Número máximo de jugadores conectados."),
            st("DefaultPort", "Puerto principal (UDP)", Number, "Puerto de conexión de los jugadores."),
            st("UDPPort", "Puerto UDP secundario", Number, "Segundo puerto UDP del servidor."),
            st("PVP", "PVP", Bool, "Permite el daño entre jugadores."),
            st("Public", "Visible en la lista pública", Bool, "Aparece en la lista de servidores."),
            st("Open", "Abierto (sin lista blanca)", Bool, "Si está desactivado hay que registrar a los jugadores."),
            st("PauseEmpty", "Pausar sin jugadores", Bool, "El mundo se detiene cuando no hay nadie."),
            st("Map", "Mapa", Text, "Mapas separados por ';' (el último suele ser Muldraugh, KY)."),
            st("Mods", "Mods", Text, "IDs de mod separados por ';'."),
            st("WorkshopItems", "Elementos del Workshop", Text, "IDs del Workshop separados por ';'."),
        ]
    }

    fn ports(&self, inst: &ServerInstance) -> Vec<u16> {
        let content = fs::read_to_string(Self::ini_path(inst)).unwrap_or_default();
        vec![
            Self::port_from_ini(&content, "DefaultPort", DEFAULT_PORT),
            Self::port_from_ini(&content, "UDPPort", DEFAULT_UDP),
            Self::port_from_ini(&content, "RCONPort", DEFAULT_RCON),
        ]
    }

    fn ready_line_pattern(&self) -> Option<&'static str> {
        Some("SERVER STARTED")
    }

    fn fatal_line_patterns(&self) -> Vec<&'static str> {
        vec!["Server Terminated.", "GameServer.main> Exception thrown"]
    }

    fn allocate_ports(&self, used: &HashSet<u16>) -> Vec<PortAssign> {
        for k in 0u16..2000 {
            let d = DEFAULT_PORT + 10 * k;
            let u = DEFAULT_UDP + 10 * k;
            let r = DEFAULT_RCON + k;
            if ![d, u, r].iter().any(|p| used.contains(p)) {
                return vec![
                    PortAssign { key: "DefaultPort".into(), port: d },
                    PortAssign { key: "UDPPort".into(), port: u },
                    PortAssign { key: "RCONPort".into(), port: r },
                ];
            }
        }
        vec![]
    }

    fn apply_ports(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String> {
        let path = Self::ini_path(inst);
        let mut content = fs::read_to_string(&path).unwrap_or_default();
        for p in ports {
            content = ini::set(&content, &p.key, &p.port.to_string());
        }
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::write(&path, content).map_err(|e| e.to_string())
    }

    fn create_data(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String> {
        fs::create_dir_all(inst.data_dir.join("Server")).map_err(|e| e.to_string())?;
        self.apply_ports(inst, ports)
    }

    fn clone_data(
        &self,
        src: &ServerInstance,
        dst: &ServerInstance,
        new_name: &str,
    ) -> Result<(), String> {
        let old = &src.server_name;
        let e = |e: std::io::Error| e.to_string();
        let sdir = src.data_dir.join("Server");
        let ddir = dst.data_dir.join("Server");
        fs::create_dir_all(&ddir).map_err(e)?;
        for suffix in [".ini", "_SandboxVars.lua", "_spawnpoints.lua", "_spawnregions.lua"] {
            let from = sdir.join(format!("{old}{suffix}"));
            if from.is_file() {
                fs::copy(&from, ddir.join(format!("{new_name}{suffix}"))).map_err(e)?;
            }
        }
        let mp_s = src.data_dir.join("Saves/Multiplayer");
        let mp_d = dst.data_dir.join("Saves/Multiplayer");
        for (a, b) in [
            (old.to_string(), new_name.to_string()),
            (format!("{old}_player"), format!("{new_name}_player")),
        ] {
            let from = mp_s.join(&a);
            if from.is_dir() {
                copy_dir_all(&from, &mp_d.join(&b)).map_err(e)?;
            }
        }
        // Base de datos de usuarios/lista blanca.
        let db_s = src.data_dir.join("db").join(format!("{old}.db"));
        if db_s.is_file() {
            let db_d = dst.data_dir.join("db");
            fs::create_dir_all(&db_d).map_err(e)?;
            fs::copy(&db_s, db_d.join(format!("{new_name}.db"))).map_err(e)?;
        }
        Ok(())
    }

    fn default_data_dir(&self) -> PathBuf {
        home_dir().join("Zomboid")
    }
}

#[allow(dead_code)]
fn _assert_path(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn inst(dir: &Path, name: &str) -> ServerInstance {
        ServerInstance {
            id: "x".into(),
            name: name.into(),
            provider: "zomboid".into(),
            installation_id: "i".into(),
            server_name: name.into(),
            data_dir: dir.to_path_buf(),
            admin_password: "pw".into(),
            auto_update_on_start: false,
            extra_args: vec![],
            created_at: Utc::now(),
            shared: None,
        }
    }

    #[test]
    fn fatal_patterns_present() {
        let p = Zomboid.fatal_line_patterns();
        assert!(p.contains(&"Server Terminated."));
        assert!(p.contains(&"GameServer.main> Exception thrown"));
    }

    #[test]
    fn port_allocation_skips_used() {
        let z = Zomboid;
        let none = z.allocate_ports(&HashSet::new());
        assert_eq!(none[0].port, 16261);
        assert_eq!(none[1].port, 16262);
        let used: HashSet<u16> = [16261, 16262, 27015].into_iter().collect();
        let a = z.allocate_ports(&used);
        assert_eq!((a[0].port, a[1].port, a[2].port), (16271, 16272, 27016));
        // un puerto UDP ocupado también descarta el bloque
        let used: HashSet<u16> = [16272].into_iter().collect();
        assert_eq!(z.allocate_ports(&used)[0].port, 16261);
        let used: HashSet<u16> = [16262, 16272].into_iter().collect();
        assert_eq!(z.allocate_ports(&used)[0].port, 16281);
    }

    #[test]
    fn clone_copies_and_renames() {
        let t = tempfile::tempdir().unwrap();
        let src_dir = t.path().join("src");
        let dst_dir = t.path().join("dst");
        fs::create_dir_all(src_dir.join("Server")).unwrap();
        fs::create_dir_all(src_dir.join("Saves/Multiplayer/old/chunks")).unwrap();
        fs::create_dir_all(src_dir.join("Saves/Multiplayer/old_player")).unwrap();
        fs::write(src_dir.join("Server/old.ini"), "# c\nDefaultPort=16261\nFoo=bar\n").unwrap();
        fs::write(src_dir.join("Server/old_SandboxVars.lua"), "return {}").unwrap();
        fs::write(src_dir.join("Saves/Multiplayer/old/chunks/a.bin"), "1").unwrap();
        let s = inst(&src_dir, "old");
        let d = inst(&dst_dir, "new");
        let z = Zomboid;
        z.clone_data(&s, &d, "new").unwrap();
        z.apply_ports(&d, &[PortAssign { key: "DefaultPort".into(), port: 16271 }]).unwrap();
        let ini = fs::read_to_string(dst_dir.join("Server/new.ini")).unwrap();
        assert_eq!(ini, "# c\nDefaultPort=16271\nFoo=bar\n");
        assert!(dst_dir.join("Server/new_SandboxVars.lua").is_file());
        assert!(dst_dir.join("Saves/Multiplayer/new/chunks/a.bin").is_file());
        assert!(dst_dir.join("Saves/Multiplayer/new_player").is_dir());
        assert_eq!(z.ports(&d)[0], 16271);
    }

    #[test]
    fn settings_read_write() {
        let t = tempfile::tempdir().unwrap();
        let i = inst(t.path(), "s");
        let z = Zomboid;
        z.create_data(&i, &z.allocate_ports(&HashSet::new())).unwrap();
        let mut m = HashMap::new();
        m.insert("PVP".to_string(), "false".to_string());
        write_settings(&z, &i, &m).unwrap();
        let v = read_settings(&z, &i);
        assert_eq!(v["PVP"], "false");
        assert_eq!(v["DefaultPort"], "16261");
        assert_eq!(v["Mods"], "");
    }
}
