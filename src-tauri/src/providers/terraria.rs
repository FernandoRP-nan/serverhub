//! Terraria: servidor dedicado oficial y tModLoader (mods). Todo el estado del servidor
//! (configuración y mundo) vive en `data_dir/Worlds/<servidor>`; el programa, en la instalación.

use super::common::*;
use super::*;
use std::fs;
use std::path::Path;

pub struct Terraria;

pub const DEFAULT_PORT: u16 = 7777;

const SECTIONS: &[(&str, &str)] = &[
    ("general", "General"),
    ("players", "Jugadores"),
    ("world", "Mundo"),
    ("net", "Red"),
];

const METAS: &[Meta] = &[
    ("worldname", "world", "Nombre del mundo", "Solo se usa al crear el mundo."),
    ("autocreate", "world", "Tamaño al crear el mundo", "1 = pequeño, 2 = mediano, 3 = grande. Solo si el mundo no existe."),
    ("difficulty", "world", "Dificultad", "0 = clásico, 1 = experto, 2 = maestro, 3 = viaje. Solo al crear el mundo."),
    ("seed", "world", "Semilla", "Solo se aplica al crear el mundo."),
    ("motd", "general", "Mensaje de bienvenida", "Se muestra al entrar."),
    ("language", "general", "Idioma del servidor", "Ej.: en-US, es-ES."),
    ("maxplayers", "players", "Jugadores máximos", ""),
    ("password", "players", "Contraseña del servidor", "Vacía = sin contraseña."),
    ("secure", "players", "Protección anti-trampas", "1 = activada."),
    ("npcstream", "players", "Frames de reducción de «lag» de NPC", ""),
    ("port", "net", "Puerto (TCP)", "Puerto de conexión de los jugadores."),
    ("upnp", "net", "UPnP (abrir puertos solo)", "1 = intenta abrir el puerto en tu router."),
    ("priority", "net", "Prioridad del proceso", ""),
];

pub fn is_tml(install: &Installation) -> bool {
    install.branch == "tmodloader"
}

impl Terraria {
    fn config(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join("serverconfig.txt")
    }

    fn world_file(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join(format!("{}.wld", inst.server_name))
    }

    pub fn parse_connection(content: &str) -> ConnectionInfo {
        ConnectionInfo {
            port: ini::get(content, "port").and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_PORT),
            udp_port: 0,
            password: ini::get(content, "password").unwrap_or_default(),
            public_name: ini::get(content, "motd").filter(|m| !m.is_empty()).or_else(|| ini::get(content, "worldname")).unwrap_or_default(),
            upnp: ini::get(content, "upnp").and_then(|v| parse_bool(&v)),
        }
    }
}

/// «2 players connected.» / «No players connected.» → número (respuesta del comando `playing`).
pub fn parse_player_count(line: &str) -> Option<u32> {
    let l = line.trim().to_lowercase();
    if l.starts_with("no players connected") {
        return Some(0);
    }
    if !(l.contains(" player connected") || l.contains(" players connected")) {
        return None;
    }
    let digits: String = l.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

impl GameProvider for Terraria {
    fn id(&self) -> &'static str {
        "terraria"
    }
    fn display_name(&self) -> &'static str {
        "Terraria"
    }
    fn data_dir_name(&self) -> &'static str {
        "Terraria"
    }
    fn uses_admin_password(&self) -> bool {
        false
    }
    fn protocol(&self) -> Protocol {
        Protocol::Tcp
    }
    fn uses_memory(&self) -> bool {
        false
    }
    fn supports_tunnel(&self) -> bool {
        false
    }
    fn join_hint(&self) -> &'static str {
        "En Terraria: Multijugador → Unirse por IP → escribe la dirección, el puerto y la contraseña. Con tModLoader, los jugadores necesitan los mismos mods."
    }
    fn steam_app_id(&self) -> Option<u32> {
        None
    }
    fn known_branches(&self) -> Vec<BranchInfo> {
        vec![
            BranchInfo { key: "public".into(), label: "Normal (vanilla)".into() },
            BranchInfo { key: "tmodloader".into(), label: "tModLoader (con mods)".into() },
        ]
    }

    fn program_path(&self, install: &Installation) -> String {
        let p = if is_tml(install) {
            install.path.join(if cfg!(windows) { "start-tModLoaderServer.bat" } else { "start-tModLoaderServer.sh" })
        } else {
            install.path.join(if cfg!(windows) { "TerrariaServer.exe" } else { "TerrariaServer.bin.x86_64" })
        };
        p.display().to_string()
    }

    fn build_launch(&self, inst: &ServerInstance, install: &Installation) -> Result<LaunchSpec, String> {
        let tml = is_tml(install);
        let program = self.program_path(install);
        if !Path::new(&program).is_file() {
            return Err("Falta el programa del servidor de Terraria. Usa «Reparar instalación» en la pestaña Versión.".into());
        }
        let cwd = world_dir(inst);
        fs::create_dir_all(&cwd).map_err(|e| format!("{}: {e}", cwd.display()))?;
        let cfg = Self::config(inst);
        if !cfg.is_file() {
            return Err(format!("Falta {}. Crea el servidor de nuevo o restaura el archivo.", cfg.display()));
        }
        let mut args: Vec<String> = Vec::new();
        if tml {
            args.push("-server".into());
        }
        args.extend([
            "-config".into(),
            cfg.display().to_string(),
            "-world".into(),
            Self::world_file(inst).display().to_string(),
            "-banlist".into(),
            cwd.join("banlist.txt").display().to_string(),
        ]);
        if tml {
            // Guardado y mods propios del servidor (así viajan con el mundo al compartirlo).
            let save = cwd.join("tml");
            fs::create_dir_all(&save).map_err(|e| e.to_string())?;
            args.extend(["-tmlsavedirectory".into(), save.display().to_string(), "-steamworkshopfolder".into(), "none".into()]);
        }
        args.extend(inst.extra_args.iter().cloned());
        // tModLoader se lanza con su script; en Windows es un .bat.
        let (program, args, cwd) = if tml {
            let cwd = install.path.clone();
            if cfg!(windows) {
                let mut a = vec!["/c".to_string(), program];
                a.extend(args);
                ("cmd".to_string(), a, cwd)
            } else {
                (program, args, cwd)
            }
        } else {
            (program, args, cwd)
        };
        Ok(LaunchSpec { program, args, cwd, env: vec![], notes: vec![] })
    }

    fn graceful_stop_commands(&self) -> Vec<String> {
        vec!["save".into(), "exit".into()]
    }

    fn config_files(&self, inst: &ServerInstance) -> Vec<ConfigFile> {
        let d = world_dir(inst);
        let f = |id: &str, label: &str, name: &str, kind| ConfigFile { id: id.into(), label: label.into(), path: d.join(name), kind };
        vec![
            f("ini", "Configuración del servidor (serverconfig.txt)", "serverconfig.txt", ConfigKind::Ini),
            f("banlist", "Jugadores vetados (banlist.txt)", "banlist.txt", ConfigKind::Text),
        ]
    }

    fn common_settings(&self) -> Vec<SettingDef> {
        use SettingKind::*;
        let s = |k: &str, l: &str, kind, h: &str| SettingDef { key: k.into(), label: l.into(), kind, file_id: "ini".into(), help: h.into() };
        vec![
            s("motd", "Mensaje de bienvenida", Text, "Se muestra al entrar."),
            s("password", "Contraseña del servidor", Password, "Vacía = sin contraseña."),
            s("maxplayers", "Jugadores máximos", Number, "Número máximo de jugadores conectados."),
            s("port", "Puerto (TCP)", Number, "Puerto de conexión de los jugadores."),
            s("upnp", "UPnP (abrir puertos solo)", Text, "1 = intenta abrir el puerto en tu router; 0 = no."),
        ]
    }

    fn config_schema(&self, inst: &ServerInstance) -> Vec<crate::config::ConfigDoc> {
        vec![ini_doc(&Self::config(inst), "server", "Servidor", SECTIONS, METAS)]
    }

    fn apply_config_changes(&self, inst: &ServerInstance, doc_id: &str, changes: &HashMap<String, serde_json::Value>, write: bool) -> Result<(), String> {
        if doc_id != "server" {
            return Err(format!("Documento desconocido: {doc_id}"));
        }
        apply_ini_file(&Self::config(inst), changes, write)
    }

    fn ports(&self, inst: &ServerInstance) -> Vec<u16> {
        let c = fs::read_to_string(Self::config(inst)).unwrap_or_default();
        vec![ini::get(&c, "port").and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_PORT)]
    }

    fn connection_info(&self, inst: &ServerInstance) -> Option<ConnectionInfo> {
        Some(Self::parse_connection(&fs::read_to_string(Self::config(inst)).unwrap_or_default()))
    }

    fn broadcast_command(&self, message: &str) -> Option<String> {
        let clean: String = message.chars().filter(|c| *c != '\n' && *c != '\r').collect();
        Some(format!("say {clean}"))
    }

    fn player_count_command(&self) -> Option<&'static str> {
        Some("playing")
    }

    fn player_count_parser(&self) -> Option<fn(&str) -> Option<u32>> {
        Some(parse_player_count)
    }

    fn ready_line_pattern(&self) -> Option<&'static str> {
        Some("Server started")
    }

    fn fatal_line_patterns(&self) -> Vec<&'static str> {
        vec!["Address already in use", "Unhandled exception", "Unhandled Exception"]
    }

    fn allocate_ports(&self, used: &HashSet<u16>) -> Vec<PortAssign> {
        for k in 0u16..2000 {
            let p = DEFAULT_PORT + k;
            if !used.contains(&p) {
                return vec![PortAssign { key: "port".into(), port: p }];
            }
        }
        vec![]
    }

    fn apply_ports(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String> {
        let path = Self::config(inst);
        let mut content = fs::read_to_string(&path).unwrap_or_default();
        for p in ports {
            content = ini::set(&content, &p.key, &p.port.to_string());
        }
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::write(&path, content).map_err(|e| e.to_string())
    }

    fn create_data(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String> {
        fs::create_dir_all(world_dir(inst)).map_err(|e| e.to_string())?;
        let path = Self::config(inst);
        if !path.exists() {
            // `autocreate` crea el mundo la primera vez; la ruta del mundo la pone ServerHub al arrancar.
            let name = inst.name.replace(['\n', '\r'], " ");
            fs::write(
                &path,
                format!("# Configuración del servidor de Terraria (ServerHub)\nautocreate=2\nworldname={name}\ndifficulty=0\nmaxplayers=8\nmotd=\npassword=\nsecure=1\nupnp=0\nlanguage=es-ES\n"),
            )
            .map_err(|e| e.to_string())?;
        }
        self.apply_ports(inst, ports)
    }

    fn clone_data(&self, src: &ServerInstance, dst: &ServerInstance, _new_name: &str) -> Result<(), String> {
        let (s, d) = (world_dir(src), world_dir(dst));
        fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        for f in ["serverconfig.txt", "banlist.txt"] {
            if s.join(f).is_file() {
                fs::copy(s.join(f), d.join(f)).map_err(|e| e.to_string())?;
            }
        }
        // El mundo se llama como el servidor: la copia lleva el nombre nuevo.
        for suffix in [".wld", ".wld.bak", ".twld"] {
            let from = s.join(format!("{}{suffix}", src.server_name));
            if from.is_file() {
                fs::copy(&from, d.join(format!("{}{suffix}", dst.server_name))).map_err(|e| e.to_string())?;
            }
        }
        if s.join("tml").is_dir() {
            copy_dir_except(&s.join("tml"), &d.join("tml"), &["Logs"]).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn default_data_dir(&self) -> PathBuf {
        crate::util::home_dir().join("Terraria")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts() {
        assert_eq!(parse_player_count("No players connected."), Some(0));
        assert_eq!(parse_player_count("3 players connected."), Some(3));
        assert_eq!(parse_player_count("1 player connected."), Some(1));
        assert_eq!(parse_player_count("Ana (127.0.0.1:5000)"), None);
    }

    #[test]
    fn connection() {
        let c = Terraria::parse_connection("port=7800\npassword=abc\nmotd=Hola\nupnp=1\n");
        assert_eq!((c.port, c.password.as_str(), c.public_name.as_str(), c.upnp), (7800, "abc", "Hola", Some(true)));
        let d = Terraria::parse_connection("worldname=Mundo\n");
        assert_eq!((d.port, d.public_name.as_str(), d.upnp), (7777, "Mundo", None));
    }

    fn inst(dir: &Path, n: &str) -> ServerInstance {
        ServerInstance {
            id: "x".into(), name: n.into(), provider: "terraria".into(), installation_id: "i".into(), server_name: n.into(),
            data_dir: dir.to_path_buf(), admin_password: "pw".into(), auto_update_on_start: false, extra_args: vec![],
            memory_gb: None, created_at: chrono::Utc::now(), shared: None,
        }
    }

    #[test]
    fn create_clone_and_launch_args() {
        let d = tempfile::tempdir().unwrap();
        let a = inst(&d.path().join("a"), "mundo");
        let t = Terraria;
        t.create_data(&a, &t.allocate_ports(&HashSet::from([7777]))).unwrap();
        assert_eq!(t.ports(&a), vec![7778]);
        fs::write(Terraria::world_file(&a), "wld").unwrap();
        let b = inst(&d.path().join("b"), "copia");
        t.clone_data(&a, &b, "copia").unwrap();
        assert!(world_dir(&b).join("copia.wld").is_file());
        assert!(world_dir(&b).join("serverconfig.txt").is_file());
        // Lanzamiento con un programa falso.
        let ins_dir = d.path().join("ins");
        fs::create_dir_all(&ins_dir).unwrap();
        let ins = Installation { id: "i".into(), provider: "terraria".into(), app_id: 0, branch: "public".into(), path: ins_dir.clone(), buildid: None, managed: true };
        assert!(t.build_launch(&a, &ins).is_err());
        fs::write(t.program_path(&ins), "x").unwrap();
        let l = t.build_launch(&a, &ins).unwrap();
        assert!(l.args.iter().any(|x| x.ends_with("mundo.wld")) && l.args.contains(&"-config".to_string()));
        assert_eq!(l.cwd, world_dir(&a));
    }
}
