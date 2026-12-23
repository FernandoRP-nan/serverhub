//! Minecraft: Java. Vanilla, Paper y «mixto» (Paper + Geyser + Floodgate, para que entren también
//! jugadores de Bedrock). El servidor se ejecuta dentro de `data_dir/Worlds/<servidor>`.

use super::common::*;
use super::*;
use std::fs;

pub struct Minecraft;

pub const DEFAULT_PORT: u16 = 25565;

const SECTIONS: &[(&str, &str)] = &[
    ("general", "General"),
    ("players", "Jugadores y acceso"),
    ("rules", "Reglas del juego"),
    ("world", "Mundo"),
    ("net", "Red"),
    ("admin", "Administración"),
];

const METAS: &[Meta] = &[
    ("motd", "general", "Mensaje del servidor (MOTD)", "Se muestra en la lista de servidores."),
    ("max-players", "players", "Jugadores máximos", ""),
    ("white-list", "players", "Lista blanca", "Solo entran los jugadores de whitelist.json."),
    ("enforce-whitelist", "players", "Expulsar a quien no esté en la lista blanca", ""),
    ("online-mode", "players", "Verificar cuentas (online-mode)", "Con false entran cuentas no oficiales (menos seguro). Con Geyser/Floodgate déjalo en true."),
    ("op-permission-level", "players", "Nivel de permisos de operador", ""),
    ("gamemode", "rules", "Modo de juego", "survival, creative, adventure o spectator."),
    ("force-gamemode", "rules", "Forzar el modo de juego al entrar", ""),
    ("difficulty", "rules", "Dificultad", "peaceful, easy, normal o hard."),
    ("hardcore", "rules", "Hardcore", ""),
    ("pvp", "rules", "PvP", "Permite el daño entre jugadores."),
    ("allow-flight", "rules", "Permitir volar", ""),
    ("spawn-protection", "rules", "Protección del punto de aparición (bloques)", ""),
    ("level-name", "world", "Carpeta del mundo", "Si la cambias, también hay que mover la carpeta del mundo."),
    ("level-seed", "world", "Semilla", "Solo se aplica al crear el mundo."),
    ("level-type", "world", "Tipo de mundo", ""),
    ("generate-structures", "world", "Generar estructuras", ""),
    ("allow-nether", "world", "Permitir el Nether", ""),
    ("spawn-monsters", "world", "Monstruos", ""),
    ("spawn-animals", "world", "Animales", ""),
    ("spawn-npcs", "world", "Aldeanos", ""),
    ("view-distance", "world", "Distancia de visión (chunks)", "Más alto = más RAM y CPU."),
    ("simulation-distance", "world", "Distancia de simulación (chunks)", ""),
    ("server-port", "net", "Puerto (TCP)", "Puerto de conexión de los jugadores de Java."),
    ("server-ip", "net", "IP en la que escuchar", "Déjalo vacío salvo que sepas lo que haces."),
    ("network-compression-threshold", "net", "Compresión de red", ""),
    ("enable-rcon", "admin", "Activar RCON", ""),
    ("rcon.port", "admin", "Puerto de RCON", ""),
    ("rcon.password", "admin", "Contraseña de RCON", ""),
    ("enable-command-block", "admin", "Bloques de comandos", ""),
    ("enable-query", "admin", "Activar query", ""),
];

impl Minecraft {
    fn props(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join("server.properties")
    }

    /// Puerto de Bedrock de Geyser (`bedrock: port:` de su config), si el plugin ya la creó.
    pub fn geyser_port(inst: &ServerInstance) -> Option<u16> {
        let t = fs::read_to_string(world_dir(inst).join("plugins/Geyser-Spigot/config.yml")).ok()?;
        parse_geyser_port(&t)
    }

    pub fn parse_connection(content: &str, geyser: Option<u16>) -> ConnectionInfo {
        ConnectionInfo {
            port: ini::get(content, "server-port").and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_PORT),
            udp_port: geyser.unwrap_or(0),
            // Minecraft no tiene contraseña de servidor: se entra con cuenta (y lista blanca).
            password: String::new(),
            public_name: ini::get(content, "motd").unwrap_or_default(),
            upnp: None,
        }
    }
}

/// `bedrock:` → `port: 19132` en el YAML de Geyser.
pub fn parse_geyser_port(yaml: &str) -> Option<u16> {
    let mut in_bedrock = false;
    for l in yaml.lines() {
        let t = l.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if !l.starts_with(' ') && !l.starts_with('\t') {
            in_bedrock = t.starts_with("bedrock:");
            continue;
        }
        if in_bedrock {
            if let Some(v) = t.strip_prefix("port:") {
                return v.split('#').next()?.trim().parse().ok();
            }
        }
    }
    None
}

/// Cambia `auth-type` de Geyser a floodgate (así los de Bedrock entran sin cuenta de Java).
pub fn patch_geyser_auth(yaml: &str) -> Option<String> {
    let mut changed = false;
    let out: Vec<String> = yaml
        .lines()
        .map(|l| {
            let t = l.trim_start();
            if t.starts_with("auth-type:") && !t.contains("floodgate") {
                changed = true;
                let indent = &l[..l.len() - t.len()];
                format!("{indent}auth-type: floodgate")
            } else {
                l.to_string()
            }
        })
        .collect();
    changed.then(|| out.join("\n") + "\n")
}

/// «There are 2 of a max of 20 players online: Ana, Beto» (Java) o «There are 2/20 players online:» (Bedrock) → 2.
pub fn parse_player_count(line: &str) -> Option<u32> {
    let l = line.to_lowercase();
    if !l.contains("players online") {
        return None;
    }
    int_after(line, "There are")
}

/// Para el historial: nombres tras «players online:» en la misma línea.
pub fn names_in_list(line: &str) -> Vec<String> {
    let Some(i) = line.to_lowercase().find("players online:") else { return vec![] };
    line[i + "players online:".len()..].split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

impl GameProvider for Minecraft {
    fn id(&self) -> &'static str {
        "minecraft"
    }
    fn display_name(&self) -> &'static str {
        "Minecraft: Java"
    }
    fn data_dir_name(&self) -> &'static str {
        "Minecraft"
    }
    fn uses_admin_password(&self) -> bool {
        false
    }
    fn protocol(&self) -> Protocol {
        Protocol::Tcp
    }
    fn tunnel_spec(&self) -> Option<TunnelSpec> {
        Some(TunnelSpec { proto: Protocol::Tcp, count: 1 })
    }
    fn tunnel_port_values(&self, port: u16) -> HashMap<String, String> {
        HashMap::from([("server-port".to_string(), port.to_string())])
    }
    fn needs_eula(&self) -> bool {
        true
    }
    fn join_hint(&self) -> &'static str {
        "En Minecraft: Multijugador → Añadir servidor → pega la dirección. Los jugadores de Bedrock usan el puerto UDP de Geyser (solo en «Java + Bedrock»). Con Fabric, Forge o NeoForge, los jugadores necesitan el mismo cargador, la misma versión de Minecraft y los mismos mods."
    }
    fn steam_app_id(&self) -> Option<u32> {
        None
    }
    fn known_branches(&self) -> Vec<BranchInfo> {
        vec![
            BranchInfo { key: "public".into(), label: "Vanilla (última versión)".into() },
            BranchInfo { key: "mixed".into(), label: "Java + Bedrock (Paper, Geyser y Floodgate)".into() },
            BranchInfo { key: "paper".into(), label: "Paper (plugins)".into() },
            BranchInfo { key: "snapshot".into(), label: "Vanilla (instantánea)".into() },
            BranchInfo { key: "fabric".into(), label: "Fabric (mods)".into() },
            BranchInfo { key: "forge".into(), label: "Forge (mods)".into() },
            BranchInfo { key: "neoforge".into(), label: "NeoForge (mods)".into() },
        ]
    }

    fn program_path(&self, _install: &Installation) -> String {
        crate::installer::find_java_min(17).map(|p| p.display().to_string()).unwrap_or_else(|| "java".into())
    }

    fn build_launch(&self, inst: &ServerInstance, install: &Installation) -> Result<LaunchSpec, String> {
        let jar = install.path.join("server.jar");
        let base = crate::installer::split_branch(&install.branch).0;
        let loader_args = matches!(base, "forge" | "neoforge");
        let args_src = if loader_args {
            Some(crate::installer::find_loader_args(&install.path).ok_or("Falta el archivo de arranque de Forge/NeoForge. Usa «Reparar instalación» en la pestaña Versión.")?)
        } else {
            if !jar.is_file() {
                return Err("Falta server.jar en la instalación. Usa «Reparar instalación» en la pestaña Versión.".into());
            }
            None
        };
        let need = crate::installer::read_marker(&install.path).map(|m| m.java_major).filter(|m| *m > 0).unwrap_or(21);
        let mut notes = Vec::new();
        let java = match crate::installer::find_java(need) {
            Some(j) => j,
            None => {
                let j = crate::installer::find_java_min(need)
                    .ok_or_else(|| format!("No se encontró Java {need}. Usa «Reparar instalación» en la pestaña Versión para descargarlo."))?;
                notes.push(format!("[ServerHub] Aviso: no hay Java {need} exacto; se usa uno más nuevo y esta versión de Minecraft puede fallar. «Reparar instalación» descarga el adecuado."));
                j
            }
        };
        let cwd = world_dir(inst);
        fs::create_dir_all(&cwd).map_err(|e| format!("{}: {e}", cwd.display()))?;
        // Aceptar el EULA es parte de crear el servidor (el diálogo lo avisa).
        let eula = cwd.join("eula.txt");
        if !fs::read_to_string(&eula).map(|t| t.contains("eula=true")).unwrap_or(false) {
            fs::write(&eula, "# https://aka.ms/MinecraftEULA (aceptado al crear el servidor en ServerHub)\neula=true\n").map_err(|e| e.to_string())?;
        }
        // Plugins de Geyser/Floodgate (solo en la instalación «mixta»): se copian a cada servidor.
        let src = install.path.join("plugins");
        if src.is_dir() {
            let dst = cwd.join("plugins");
            fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
            for e in fs::read_dir(&src).map_err(|e| e.to_string())?.flatten() {
                // Si el usuario lo desactivó (.jar.disabled), no se vuelve a copiar.
                let mut off = e.file_name();
                off.push(".disabled");
                if e.path().extension().map(|x| x == "jar").unwrap_or(false) && !dst.join(off).exists() {
                    fs::copy(e.path(), dst.join(e.file_name())).map_err(|e| e.to_string())?;
                }
            }
            let gc = dst.join("Geyser-Spigot/config.yml");
            match fs::read_to_string(&gc) {
                Ok(t) => {
                    if let Some(n) = patch_geyser_auth(&t) {
                        fs::write(&gc, n).map_err(|e| e.to_string())?;
                        notes.push("[ServerHub] Geyser: autenticación cambiada a Floodgate (los jugadores de Bedrock entran sin cuenta de Java).".into());
                    }
                }
                Err(_) => notes.push("[ServerHub] Primer inicio con Geyser: al terminar de arrancar, detén y vuelve a iniciar el servidor una vez para que los jugadores de Bedrock entren sin cuenta de Java.".into()),
            }
        }
        let total = crate::memory::total_bytes();
        let gb = crate::memory::effective_gb(inst.memory_gb, total);
        let mut args = vec![format!("-Xms{}G", crate::memory::xms_gb(gb)), format!("-Xmx{gb}G")];
        args.extend(inst.extra_args.iter().filter(|a| !a.starts_with("-Xmx") && !a.starts_with("-Xms")).filter(|a| a.starts_with("-X") || a.starts_with("-D")).cloned());
        // Sirve para reconocer el proceso si ServerHub se reinicia.
        args.push(format!("-Dserverhub.server={}", inst.server_name));
        if let Some(src) = &args_src {
            // Forge y NeoForge: sus argumentos usan rutas relativas a la instalación; se reescriben como absolutas.
            let text = fs::read_to_string(src).map_err(|e| format!("{}: {e}", src.display()))?;
            let out = cwd.join("serverhub-launch.args");
            fs::write(&out, crate::installer::absolutize_args(&text, &install.path)).map_err(|e| e.to_string())?;
            args.extend([format!("@{}", out.display()), "nogui".into()]);
        } else {
            args.extend(["-jar".into(), jar.display().to_string(), "nogui".into()]);
        }
        args.extend(inst.extra_args.iter().filter(|a| !a.starts_with("-X") && !a.starts_with("-D")).cloned());
        notes.push(format!("[ServerHub] Memoria: {gb} GB de {} GB", crate::memory::total_gb(total)));
        if crate::memory::over_limit(gb, total) {
            notes.push("[ServerHub] Aviso: es más del 75 % de la RAM del equipo; puede fallar al arrancar.".into());
        }
        Ok(LaunchSpec { program: java.display().to_string(), args, cwd, env: vec![], notes })
    }

    fn graceful_stop_commands(&self) -> Vec<String> {
        vec!["stop".into()]
    }

    fn console_log_path(&self, inst: &ServerInstance) -> Option<PathBuf> {
        Some(world_dir(inst).join("logs/latest.log"))
    }

    fn config_files(&self, inst: &ServerInstance) -> Vec<ConfigFile> {
        let d = world_dir(inst);
        let f = |id: &str, label: &str, name: &str, kind| ConfigFile { id: id.into(), label: label.into(), path: d.join(name), kind };
        vec![
            f("ini", "Configuración del servidor (server.properties)", "server.properties", ConfigKind::Ini),
            f("ops", "Operadores (ops.json)", "ops.json", ConfigKind::Text),
            f("whitelist", "Lista blanca (whitelist.json)", "whitelist.json", ConfigKind::Text),
            f("bans", "Jugadores expulsados (banned-players.json)", "banned-players.json", ConfigKind::Text),
        ]
    }

    fn common_settings(&self) -> Vec<SettingDef> {
        use SettingKind::*;
        let s = |k: &str, l: &str, kind, h: &str| SettingDef { key: k.into(), label: l.into(), kind, file_id: "ini".into(), help: h.into() };
        vec![
            s("motd", "Mensaje del servidor", Text, "Se muestra en la lista de servidores."),
            s("max-players", "Jugadores máximos", Number, "Número máximo de jugadores conectados."),
            s("server-port", "Puerto (TCP)", Number, "Puerto de conexión de los jugadores de Java."),
            s("online-mode", "Verificar cuentas", Bool, "Solo entran cuentas oficiales de Minecraft."),
            s("white-list", "Lista blanca", Bool, "Solo entran los jugadores de la lista blanca."),
            s("pvp", "PvP", Bool, "Permite el daño entre jugadores."),
            s("difficulty", "Dificultad", Text, "peaceful, easy, normal o hard."),
            s("gamemode", "Modo de juego", Text, "survival, creative, adventure o spectator."),
        ]
    }

    fn config_schema(&self, inst: &ServerInstance) -> Vec<crate::config::ConfigDoc> {
        vec![ini_doc(&Self::props(inst), "server", "Servidor", SECTIONS, METAS)]
    }

    fn apply_config_changes(&self, inst: &ServerInstance, doc_id: &str, changes: &HashMap<String, serde_json::Value>, write: bool) -> Result<(), String> {
        if doc_id != "server" {
            return Err(format!("Documento desconocido: {doc_id}"));
        }
        apply_ini_file(&Self::props(inst), changes, write)
    }

    fn ports(&self, inst: &ServerInstance) -> Vec<u16> {
        let content = fs::read_to_string(Self::props(inst)).unwrap_or_default();
        let mut v = vec![ini::get(&content, "server-port").and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_PORT)];
        if let Some(g) = Self::geyser_port(inst) {
            v.push(g);
        }
        v
    }

    fn connection_info(&self, inst: &ServerInstance) -> Option<ConnectionInfo> {
        let content = fs::read_to_string(Self::props(inst)).unwrap_or_default();
        Some(Self::parse_connection(&content, Self::geyser_port(inst)))
    }

    fn broadcast_command(&self, message: &str) -> Option<String> {
        let clean: String = message.chars().filter(|c| *c != '\n' && *c != '\r').collect();
        Some(format!("say {clean}"))
    }

    fn player_count_command(&self) -> Option<&'static str> {
        Some("list")
    }

    fn player_count_parser(&self) -> Option<fn(&str) -> Option<u32>> {
        Some(parse_player_count)
    }

    fn ready_line_pattern(&self) -> Option<&'static str> {
        Some("For help, type \"help\"")
    }

    fn fatal_line_patterns(&self) -> Vec<&'static str> {
        vec![
            "Failed to start the minecraft server",
            "FAILED TO BIND TO PORT",
            "Could not create the Java Virtual Machine",
            "Failed to allocate initial Java heap",
            "Error occurred during initialization of VM",
            "UnsupportedClassVersionError",
            "Unable to access jarfile",
            "You need to agree to the EULA",
        ]
    }

    fn allocate_ports(&self, used: &HashSet<u16>) -> Vec<PortAssign> {
        for k in 0u16..2000 {
            let p = DEFAULT_PORT + k;
            if !used.contains(&p) {
                return vec![PortAssign { key: "server-port".into(), port: p }];
            }
        }
        vec![]
    }

    fn apply_ports(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String> {
        let path = Self::props(inst);
        let mut content = fs::read_to_string(&path).unwrap_or_default();
        for p in ports {
            content = ini::set(&content, &p.key, &p.port.to_string());
        }
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::write(&path, content).map_err(|e| e.to_string())
    }

    fn create_data(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String> {
        fs::create_dir_all(world_dir(inst)).map_err(|e| e.to_string())?;
        let path = Self::props(inst);
        if !path.exists() {
            fs::write(&path, format!("#Minecraft server properties (ServerHub)\nmotd={}\nlevel-name=world\n", inst.name.replace(['\n', '\r'], " "))).map_err(|e| e.to_string())?;
        }
        self.apply_ports(inst, ports)
    }

    fn clone_data(&self, src: &ServerInstance, dst: &ServerInstance, _new_name: &str) -> Result<(), String> {
        copy_dir_except(&world_dir(src), &world_dir(dst), &["logs", "cache", "libraries", "versions", "crash-reports"]).map_err(|e| e.to_string())
    }

    fn default_data_dir(&self) -> PathBuf {
        crate::util::home_dir().join("Minecraft")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn count_java_and_bedrock() {
        assert_eq!(parse_player_count("[12:00:01 INFO]: There are 2 of a max of 20 players online: Ana, Beto"), Some(2));
        assert_eq!(parse_player_count("There are 0 of a max of 20 players online:"), Some(0));
        assert_eq!(parse_player_count("There are 3/10 players online:"), Some(3));
        assert_eq!(parse_player_count("[INFO]: Ana joined the game"), None);
        assert_eq!(names_in_list("[12:00:01 INFO]: There are 2 of a max of 20 players online: Ana, Beto"), vec!["Ana", "Beto"]);
        assert!(names_in_list("There are 0 of a max of 20 players online:").is_empty());
    }

    #[test]
    fn connection_defaults_and_values() {
        let c = Minecraft::parse_connection("motd=Hola\nserver-port=25570\n", Some(19133));
        assert_eq!((c.port, c.udp_port, c.public_name.as_str()), (25570, 19133, "Hola"));
        let d = Minecraft::parse_connection("", None);
        assert_eq!((d.port, d.udp_port), (25565, 0));
        assert!(d.password.is_empty());
    }

    #[test]
    fn geyser_yaml() {
        let y = "bedrock:\n  address: 0.0.0.0\n  port: 19140 # udp\nremote:\n  port: 25565\n  auth-type: online\n";
        assert_eq!(parse_geyser_port(y), Some(19140));
        assert_eq!(parse_geyser_port("remote:\n  port: 25565\n"), None);
        let p = patch_geyser_auth(y).unwrap();
        assert!(p.contains("  auth-type: floodgate"));
        assert!(patch_geyser_auth(&p).is_none());
    }

    fn inst(dir: &Path) -> ServerInstance {
        ServerInstance {
            id: "x".into(), name: "Mi mundo".into(), provider: "minecraft".into(), installation_id: "i".into(),
            server_name: "mi_mundo".into(), data_dir: dir.to_path_buf(), admin_password: "pw".into(), auto_update_on_start: false,
            extra_args: vec![], memory_gb: None, upnp_off: false, created_at: chrono::Utc::now(), shared: None,
        }
    }

    #[test]
    fn create_ports_and_clone() {
        let d = tempfile::tempdir().unwrap();
        let a = inst(&d.path().join("a"));
        let p = Minecraft;
        let ports = p.allocate_ports(&HashSet::from([25565]));
        assert_eq!(ports[0].port, 25566);
        p.create_data(&a, &ports).unwrap();
        assert_eq!(p.ports(&a), vec![25566]);
        assert!(p.connection_info(&a).unwrap().public_name.contains("Mi mundo"));
        fs::create_dir_all(world_dir(&a).join("world")).unwrap();
        fs::write(world_dir(&a).join("world/level.dat"), "x").unwrap();
        fs::create_dir_all(world_dir(&a).join("logs")).unwrap();
        fs::write(world_dir(&a).join("logs/latest.log"), "log").unwrap();
        let mut b = inst(&d.path().join("b"));
        b.server_name = "copia".into();
        p.clone_data(&a, &b, "copia").unwrap();
        assert!(world_dir(&b).join("world/level.dat").is_file());
        assert!(!world_dir(&b).join("logs").exists());
        let doc = &p.config_schema(&a)[0];
        assert!(doc.sections.iter().any(|s| s.fields.iter().any(|f| f.path == "server-port")));
        let mut ch = HashMap::new();
        ch.insert("server-port".to_string(), serde_json::json!(25570));
        p.apply_config_changes(&a, "server", &ch, true).unwrap();
        assert_eq!(p.ports(&a), vec![25570]);
    }
}
