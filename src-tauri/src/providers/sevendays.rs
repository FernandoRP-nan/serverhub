//! 7 Days to Die: servidor dedicado de Steam (app 294420). Configuración en `serverconfig.xml`
//! (propiedades `<property name=".." value=".."/>`). Puerto TCP 26900 y UDP 26900-26903. Los comandos
//! (guardar, avisar, cerrar) van por la consola telnet, que ServerHub activa solo para este equipo.
//! Partidas y mundos generados viven en `Worlds/<servidor>/world_data` (`-UserDataFolder`).

use super::common::*;
use super::kv;
use super::*;
use std::fs;

pub struct SevenDays;

pub const DEFAULT_PORT: u16 = 26900;
pub const DEFAULT_TELNET: u16 = 8081;

const SECTIONS: &[(&str, &str)] = &[
    ("general", "General"),
    ("players", "Jugadores"),
    ("world", "Mundo"),
    ("rules", "Reglas"),
    ("net", "Red"),
];

const METAS: &[Meta] = &[
    ("ServerName", "general", "Nombre del servidor", "Nombre que ve la gente en la lista."),
    ("ServerDescription", "general", "Descripción", ""),
    ("ServerWebsiteURL", "general", "Página web", ""),
    ("ServerPassword", "players", "Contraseña del servidor", "Vacía = sin contraseña."),
    ("ServerMaxPlayerCount", "players", "Jugadores máximos", ""),
    ("ServerVisibility", "players", "Visibilidad", "2 = pública, 1 = solo amigos, 0 = no listada."),
    ("EACEnabled", "players", "Protección anti-trampas (EAC)", "Los jugadores sin EAC no podrán entrar si está activada."),
    ("GameWorld", "world", "Mapa", "Navezgane o RWG (mundo aleatorio)."),
    ("WorldGenSeed", "world", "Semilla (RWG)", "Solo para mundos aleatorios."),
    ("WorldGenSize", "world", "Tamaño (RWG)", "Entre 6144 y 10240 en pasos de 2048."),
    ("GameName", "world", "Nombre de la partida", "Es la carpeta de guardado; cambiarlo empieza una partida nueva."),
    ("GameDifficulty", "rules", "Dificultad", "0 = la más fácil, 5 = la más difícil."),
    ("DayNightLength", "rules", "Minutos por día", "Duración de un día completo en minutos reales."),
    ("DayLightLength", "rules", "Horas de luz", "Horas de luz de cada día del juego."),
    ("BloodMoonFrequency", "rules", "Luna de sangre cada N días", "0 = nunca."),
    ("PlayerKillingMode", "rules", "Daño entre jugadores", "0 = no, 1 = solo aliados, 2 = solo extraños, 3 = todos."),
    ("DropOnDeath", "rules", "Qué se suelta al morir", "0 = nada, 1 = todo, 2 = mochila, 3 = borrar todo."),
    ("ServerPort", "net", "Puerto (TCP y UDP)", "Usa también los tres UDP siguientes."),
    ("TelnetEnabled", "net", "Consola telnet (comandos de ServerHub)", "Déjala activada: ServerHub la usa para guardar y detener sin perder el mundo."),
    ("TelnetPort", "net", "Puerto de telnet", "Solo local; no hace falta abrirlo en el router."),
];

fn exe(install: &Installation) -> PathBuf {
    install.path.join(if cfg!(windows) { "7DaysToDieServer.exe" } else { "7DaysToDieServer.x86_64" })
}

fn exe_windows_fallback(install: &Installation) -> PathBuf {
    install.path.join("7DaysToDie.exe")
}

impl SevenDays {
    fn config(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join("serverconfig.xml")
    }

    fn data(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join("world_data")
    }

    fn text(inst: &ServerInstance) -> String {
        fs::read_to_string(Self::config(inst)).unwrap_or_default()
    }

    fn num(text: &str, key: &str, d: u16) -> u16 {
        kv::xml_get(text, key).and_then(|v| v.trim().parse().ok()).unwrap_or(d)
    }

    pub fn parse_connection(text: &str) -> ConnectionInfo {
        let p = Self::num(text, "ServerPort", DEFAULT_PORT);
        ConnectionInfo {
            port: p,
            udp_port: p,
            password: kv::xml_get(text, "ServerPassword").unwrap_or_default(),
            public_name: kv::xml_get(text, "ServerName").unwrap_or_default(),
            upnp: None,
        }
    }

    /// Plantilla inicial: lo que no se escribe toma el valor por defecto del juego.
    fn initial(inst: &ServerInstance, ports: &[PortAssign]) -> String {
        let port = |k: &str, d: u16| ports.iter().find(|p| p.key == k).map(|p| p.port).unwrap_or(d);
        let name = kv::xml_escape(&inst.name.replace(['\n', '\r'], " "));
        let admin = if inst.admin_password.is_empty() { crate::util::random_password() } else { inst.admin_password.clone() };
        let props = [
            ("ServerName", name),
            ("ServerDescription", String::new()),
            ("ServerPort", port("ServerPort", DEFAULT_PORT).to_string()),
            ("ServerVisibility", "0".into()),
            ("ServerPassword", String::new()),
            ("ServerMaxPlayerCount", "8".into()),
            ("EACEnabled", "true".into()),
            ("GameWorld", "Navezgane".into()),
            ("WorldGenSeed", "asdf".into()),
            ("WorldGenSize", "6144".into()),
            ("GameName", kv::xml_escape(&inst.server_name)),
            ("GameDifficulty", "2".into()),
            ("DayNightLength", "60".into()),
            ("DayLightLength", "18".into()),
            ("BloodMoonFrequency", "7".into()),
            ("TelnetEnabled", "true".into()),
            ("TelnetPort", port("TelnetPort", DEFAULT_TELNET).to_string()),
            ("TelnetPassword", kv::xml_escape(&admin)),
            ("ControlPanelEnabled", "false".into()),
            ("WebDashboardEnabled", "false".into()),
        ];
        let body: String = props.iter().map(|(k, v)| format!("  <property name=\"{k}\" value=\"{v}\" />\n")).collect();
        format!("<?xml version=\"1.0\"?>\n<ServerSettings>\n{body}</ServerSettings>\n")
    }
}

impl GameProvider for SevenDays {
    fn id(&self) -> &'static str {
        "sevendays"
    }
    fn display_name(&self) -> &'static str {
        "7 Days to Die"
    }
    fn data_dir_name(&self) -> &'static str {
        "7DaysToDie"
    }
    fn steam_app_id(&self) -> Option<u32> {
        Some(294420)
    }
    /// Puerto principal TCP (y UDP 26900-26903, ver `extra_ports`).
    fn protocol(&self) -> Protocol {
        Protocol::Tcp
    }
    fn uses_admin_password(&self) -> bool {
        false
    }
    fn uses_memory(&self) -> bool {
        false
    }
    fn join_hint(&self) -> &'static str {
        "En 7 Days to Die: Unirse a un juego → Conectar a IP → escribe la dirección, el puerto (26900) y la contraseña del servidor."
    }
    fn known_branches(&self) -> Vec<BranchInfo> {
        vec![
            BranchInfo { key: "public".into(), label: "Estable".into() },
            BranchInfo { key: "latest_experimental".into(), label: "Experimental".into() },
        ]
    }

    fn program_path(&self, install: &Installation) -> String {
        let p = exe(install);
        if cfg!(windows) && !p.is_file() {
            return exe_windows_fallback(install).display().to_string();
        }
        p.display().to_string()
    }

    fn build_launch(&self, inst: &ServerInstance, install: &Installation) -> Result<LaunchSpec, String> {
        let program = PathBuf::from(self.program_path(install));
        if !program.is_file() {
            return Err("Falta el programa del servidor de 7 Days to Die. Usa «Reparar instalación» en la pestaña Versión.".into());
        }
        let cfg = Self::config(inst);
        if !cfg.is_file() {
            return Err(format!("Falta {}. Crea el servidor de nuevo o restaura el archivo.", cfg.display()));
        }
        // ServerHub necesita la consola telnet (con contraseña) para guardar y detener sin perder el mundo.
        let mut text = Self::text(inst);
        let mut fixed = false;
        let mut want = |k: &str, v: &str, only_if_empty: bool| {
            let cur = kv::xml_get(&text, k);
            if cur.as_deref() != Some(v) && (!only_if_empty || cur.as_deref().unwrap_or("").is_empty()) {
                text = kv::xml_set(&text, k, v);
                fixed = true;
            }
        };
        want("TelnetEnabled", "true", false);
        let pw = if inst.admin_password.is_empty() { crate::util::random_password() } else { inst.admin_password.clone() };
        want("TelnetPassword", &kv::xml_escape(&pw), true);
        if fixed {
            write_config_atomic(&cfg, &text)?;
        }
        let data = Self::data(inst);
        fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
        let mut args: Vec<String> = vec![
            "-logfile".into(),
            "-".into(),
            "-quit".into(),
            "-batchmode".into(),
            "-nographics".into(),
            "-dedicated".into(),
            format!("-configfile={}", cfg.display()),
            format!("-UserDataFolder={}", data.display()),
        ];
        args.extend(inst.extra_args.iter().cloned());
        let mut env = vec![];
        if !cfg!(windows) {
            env.push(("LD_LIBRARY_PATH".to_string(), format!(".:{}", std::env::var("LD_LIBRARY_PATH").unwrap_or_default())));
        }
        let port = Self::num(&text, "ServerPort", DEFAULT_PORT);
        Ok(LaunchSpec {
            program: program.display().to_string(),
            args,
            cwd: install.path.clone(),
            env,
            notes: vec![format!("[ServerHub] 7 Days to Die: puerto {port} (TCP) y {port}-{} (UDP). Partidas en {}", port + 3, data.display())],
        })
    }

    fn graceful_stop_commands(&self) -> Vec<String> {
        vec!["saveworld".into(), "shutdown".into()]
    }

    fn remote_console(&self, inst: &ServerInstance) -> Option<crate::remote_console::Remote> {
        let t = Self::text(inst);
        Some(crate::remote_console::Remote::Telnet {
            port: Self::num(&t, "TelnetPort", DEFAULT_TELNET),
            password: kv::xml_get(&t, "TelnetPassword").unwrap_or_default(),
        })
    }

    fn config_files(&self, inst: &ServerInstance) -> Vec<ConfigFile> {
        vec![
            ConfigFile { id: "xml".into(), label: "Configuración (serverconfig.xml)".into(), path: Self::config(inst), kind: ConfigKind::Text },
            ConfigFile { id: "admin".into(), label: "Administradores y permisos (serveradmin.xml)".into(), path: Self::data(inst).join("Saves").join("serveradmin.xml"), kind: ConfigKind::Text },
        ]
    }

    fn common_settings(&self) -> Vec<SettingDef> {
        Vec::new()
    }

    fn config_schema(&self, inst: &ServerInstance) -> Vec<crate::config::ConfigDoc> {
        vec![match fs::read_to_string(Self::config(inst)) {
            Ok(t) => kv::doc_from_pairs("server", "Servidor", "xml", &kv::xml_props(&t), SECTIONS, METAS, false),
            Err(_) => crate::config::ConfigDoc::empty("server", "Servidor", "xml", "El archivo aún no existe."),
        }]
    }

    fn apply_config_changes(&self, inst: &ServerInstance, doc_id: &str, changes: &HashMap<String, serde_json::Value>, write: bool) -> Result<(), String> {
        if doc_id != "server" {
            return Err(format!("Documento desconocido: {doc_id}"));
        }
        let path = Self::config(inst);
        let text = fs::read_to_string(&path).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?;
        let out = kv::apply_xml(&text, changes)?;
        if !write || out == text {
            return Ok(());
        }
        write_config_atomic(&path, &out)
    }

    fn ports(&self, inst: &ServerInstance) -> Vec<u16> {
        let t = Self::text(inst);
        let p = Self::num(&t, "ServerPort", DEFAULT_PORT);
        vec![p, p.saturating_add(1), p.saturating_add(2), p.saturating_add(3), Self::num(&t, "TelnetPort", DEFAULT_TELNET)]
    }

    fn extra_ports(&self, inst: &ServerInstance) -> Vec<(u16, Protocol)> {
        let p = Self::num(&Self::text(inst), "ServerPort", DEFAULT_PORT);
        (1..=3).map(|i| (p.saturating_add(i), Protocol::Udp)).collect()
    }

    fn connection_info(&self, inst: &ServerInstance) -> Option<ConnectionInfo> {
        Some(Self::parse_connection(&Self::text(inst)))
    }

    fn broadcast_command(&self, message: &str) -> Option<String> {
        let clean: String = message.chars().filter(|c| !matches!(c, '"' | '\n' | '\r')).collect();
        Some(format!("say \"{clean}\""))
    }

    fn player_count_command(&self) -> Option<&'static str> {
        Some("listplayers")
    }

    fn player_count_parser(&self) -> Option<fn(&str) -> Option<u32>> {
        Some(parse_player_count)
    }

    fn ready_line_pattern(&self) -> Option<&'static str> {
        Some("GameServer.Init successful")
    }

    fn fatal_line_patterns(&self) -> Vec<&'static str> {
        vec!["Address already in use", "Could not bind"]
    }

    fn allocate_ports(&self, used: &HashSet<u16>) -> Vec<PortAssign> {
        for k in 0u16..500 {
            let (g, t) = (DEFAULT_PORT + k * 4, DEFAULT_TELNET + k);
            if (0..4).all(|i| !used.contains(&(g + i))) && !used.contains(&t) {
                return vec![PortAssign { key: "ServerPort".into(), port: g }, PortAssign { key: "TelnetPort".into(), port: t }];
            }
        }
        vec![]
    }

    fn apply_ports(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String> {
        let path = Self::config(inst);
        let mut text = fs::read_to_string(&path).unwrap_or_default();
        for p in ports {
            text = kv::xml_set(&text, &p.key, &p.port.to_string());
        }
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::write(&path, text).map_err(|e| e.to_string())
    }

    fn create_data(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String> {
        fs::create_dir_all(world_dir(inst)).map_err(|e| e.to_string())?;
        let path = Self::config(inst);
        if !path.exists() {
            fs::write(&path, Self::initial(inst, ports)).map_err(|e| e.to_string())?;
        }
        self.apply_ports(inst, ports)
    }

    fn clone_data(&self, src: &ServerInstance, dst: &ServerInstance, new_name: &str) -> Result<(), String> {
        let (s, d) = (world_dir(src), world_dir(dst));
        fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        if s.join("serverconfig.xml").is_file() {
            let t = fs::read_to_string(s.join("serverconfig.xml")).map_err(|e| e.to_string())?;
            let old_game = kv::xml_get(&t, "GameName").unwrap_or_else(|| src.server_name.clone());
            let t = kv::xml_set(&t, "ServerName", &kv::xml_escape(&dst.name.replace(['\n', '\r'], " ")));
            let t = kv::xml_set(&t, "GameName", &kv::xml_escape(new_name));
            fs::write(d.join("serverconfig.xml"), t).map_err(|e| e.to_string())?;
            // La carpeta de guardado se llama como la partida: la copia lleva el nombre nuevo.
            let saves = s.join("world_data").join("Saves");
            if saves.is_dir() {
                copy_dir_except(&s.join("world_data"), &d.join("world_data"), &["Logs", "Crashes", "Saves"]).map_err(|e| e.to_string())?;
                for world in fs::read_dir(&saves).map_err(|e| e.to_string())?.flatten() {
                    let name = world.file_name();
                    if world.path().is_dir() {
                        let from = world.path().join(&old_game);
                        if from.is_dir() {
                            crate::util::copy_dir_all(&from, &d.join("world_data").join("Saves").join(&name).join(new_name)).map_err(|e| e.to_string())?;
                        }
                    } else {
                        fs::create_dir_all(d.join("world_data").join("Saves")).map_err(|e| e.to_string())?;
                        fs::copy(world.path(), d.join("world_data").join("Saves").join(&name)).map_err(|e| e.to_string())?;
                    }
                }
            } else if s.join("world_data").is_dir() {
                copy_dir_except(&s.join("world_data"), &d.join("world_data"), &["Logs", "Crashes"]).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    fn default_data_dir(&self) -> PathBuf {
        crate::util::home_dir().join("7DaysToDie")
    }
}

/// «Total of 2 in the game» (respuesta de `listplayers`).
pub fn parse_player_count(line: &str) -> Option<u32> {
    let l = line.trim().to_lowercase();
    let i = l.find("total of ")? + "total of ".len();
    let digits: String = l[i..].chars().take_while(|c| c.is_ascii_digit()).collect();
    if l[i + digits.len()..].trim_start().starts_with("in the game") { digits.parse().ok() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn inst(dir: &Path, n: &str) -> ServerInstance {
        ServerInstance {
            id: "x".into(), name: n.into(), provider: "sevendays".into(), installation_id: "i".into(), server_name: n.into(),
            data_dir: dir.to_path_buf(), admin_password: "pw123".into(), auto_update_on_start: false, extra_args: vec![],
            memory_gb: None, upnp_off: false, created_at: chrono::Utc::now(), shared: None,
        }
    }

    #[test]
    fn counts() {
        assert_eq!(parse_player_count("Total of 2 in the game"), Some(2));
        assert_eq!(parse_player_count("Total of 0 in the game"), Some(0));
        assert_eq!(parse_player_count("Total of 3 Zombies"), None);
    }

    #[test]
    fn create_ports_launch_and_clone() {
        let d = tempfile::tempdir().unwrap();
        let a = inst(&d.path().join("a"), "zombis");
        let s = SevenDays;
        s.create_data(&a, &s.allocate_ports(&HashSet::from([26900]))).unwrap();
        assert_eq!(s.ports(&a), vec![26904, 26905, 26906, 26907, 8082]);
        assert_eq!(s.extra_ports(&a).len(), 3);
        let c = s.connection_info(&a).unwrap();
        assert_eq!((c.port, c.public_name.as_str()), (26904, "zombis"));
        assert_eq!(s.remote_console(&a), Some(crate::remote_console::Remote::Telnet { port: 8082, password: "pw123".into() }));
        let doc = &s.config_schema(&a)[0];
        assert!(doc.sections.iter().any(|x| x.fields.iter().any(|f| f.path == "ServerMaxPlayerCount")));
        s.apply_config_changes(&a, "server", &HashMap::from([("ServerMaxPlayerCount".to_string(), serde_json::json!(4))]), true).unwrap();
        assert_eq!(kv::xml_get(&SevenDays::text(&a), "ServerMaxPlayerCount").as_deref(), Some("4"));
        let ins_dir = d.path().join("ins");
        fs::create_dir_all(&ins_dir).unwrap();
        let ins = Installation { id: "i".into(), provider: "sevendays".into(), app_id: 294420, branch: "public".into(), path: ins_dir, buildid: None, managed: true };
        assert!(s.build_launch(&a, &ins).is_err());
        fs::write(s.program_path(&ins), "x").unwrap();
        let l = s.build_launch(&a, &ins).unwrap();
        assert!(l.args.contains(&"-dedicated".to_string()) && l.args.iter().any(|x| x.starts_with("-UserDataFolder=")));
        // Mundo guardado y copia.
        let save = SevenDays::data(&a).join("Saves/Navezgane/zombis");
        fs::create_dir_all(&save).unwrap();
        fs::write(save.join("main.ttw"), "w").unwrap();
        let b = inst(&d.path().join("b"), "copia");
        s.clone_data(&a, &b, "copia").unwrap();
        assert!(SevenDays::data(&b).join("Saves/Navezgane/copia/main.ttw").is_file());
        assert_eq!(kv::xml_get(&SevenDays::text(&b), "GameName").as_deref(), Some("copia"));
    }
}
