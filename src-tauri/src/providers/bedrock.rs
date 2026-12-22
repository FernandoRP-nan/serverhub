//! Minecraft: Bedrock (servidor dedicado oficial de Mojang). El programa se queda en la instalación y
//! se enlaza dentro de `data_dir/Worlds/<servidor>`, que es donde el servidor busca y guarda todo.

use super::common::*;
use super::*;
use std::path::Path;
use std::fs;

pub struct Bedrock;

pub const DEFAULT_PORT: u16 = 19132;
pub const DEFAULT_PORT_V6: u16 = 19133;

const SECTIONS: &[(&str, &str)] = &[
    ("general", "General"),
    ("players", "Jugadores y acceso"),
    ("rules", "Reglas del juego"),
    ("world", "Mundo"),
    ("net", "Red"),
];

const METAS: &[Meta] = &[
    ("server-name", "general", "Nombre del servidor", "Se muestra en la lista de amigos y servidores LAN."),
    ("max-players", "players", "Jugadores máximos", ""),
    ("online-mode", "players", "Verificar cuentas Xbox", "Solo entran jugadores con cuenta Xbox válida."),
    ("allow-list", "players", "Lista de permitidos", "Solo entran los jugadores de allowlist.json."),
    ("default-player-permission-level", "players", "Permiso de los jugadores nuevos", "visitor, member u operator."),
    ("gamemode", "rules", "Modo de juego", "survival, creative o adventure."),
    ("force-gamemode", "rules", "Forzar el modo de juego", ""),
    ("difficulty", "rules", "Dificultad", "peaceful, easy, normal o hard."),
    ("allow-cheats", "rules", "Permitir trampas (comandos)", ""),
    ("level-name", "world", "Nombre del mundo", "Carpeta dentro de «worlds»."),
    ("level-seed", "world", "Semilla", "Solo se aplica al crear el mundo."),
    ("view-distance", "world", "Distancia de visión (chunks)", ""),
    ("tick-distance", "world", "Distancia de simulación", ""),
    ("server-port", "net", "Puerto IPv4 (UDP)", "Puerto de conexión de los jugadores."),
    ("server-portv6", "net", "Puerto IPv6 (UDP)", ""),
];

impl Bedrock {
    fn props(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join("server.properties")
    }

    pub fn parse_connection(content: &str) -> ConnectionInfo {
        let port = |k: &str, d: u16| ini::get(content, k).and_then(|v| v.parse().ok()).unwrap_or(d);
        ConnectionInfo {
            port: port("server-port", DEFAULT_PORT),
            udp_port: 0,
            password: String::new(),
            public_name: ini::get(content, "server-name").unwrap_or_default(),
            upnp: None,
        }
    }
}

/// Lleva el programa de la instalación a la carpeta del servidor. Solo se tocan los ficheros del propio
/// programa: la configuración y los mundos son del servidor y nunca se sobrescriben.
pub fn stage_program(install: &Path, cwd: &Path, version: &str) -> Result<(), String> {
    const OWN: &[&str] = &["server.properties", "allowlist.json", "permissions.json", "worlds", crate::installer::MARKER];
    fs::create_dir_all(cwd).map_err(|e| e.to_string())?;
    let stamp = cwd.join(".serverhub-staged");
    let up_to_date = fs::read_to_string(&stamp).map(|v| v == version).unwrap_or(false);
    for e in fs::read_dir(install).map_err(|e| e.to_string())?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let from = e.path();
        let to = cwd.join(&name);
        if OWN.contains(&name.as_str()) || name == "config" {
            // Valores por defecto del paquete: solo si el servidor aún no tiene los suyos.
            if !to.exists() && name != crate::installer::MARKER && name != "worlds" {
                if from.is_dir() {
                    crate::util::copy_dir_all(&from, &to).map_err(|e| e.to_string())?;
                } else {
                    fs::copy(&from, &to).map_err(|e| e.to_string())?;
                }
            }
            continue;
        }
        if up_to_date && to.exists() {
            continue;
        }
        remove_any(&to);
        link_or_copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    fs::write(&stamp, version).map_err(|e| e.to_string())
}

fn remove_any(p: &Path) {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => {
            let _ = fs::remove_dir_all(p);
        }
        Ok(_) => {
            let _ = fs::remove_file(p);
        }
        Err(_) => {}
    }
}

fn link_or_copy(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(from, to)
    }
    #[cfg(not(unix))]
    {
        if from.is_dir() {
            crate::util::copy_dir_all(from, to)
        } else {
            fs::hard_link(from, to).or_else(|_| fs::copy(from, to).map(|_| ()))
        }
    }
}

impl GameProvider for Bedrock {
    fn id(&self) -> &'static str {
        "minecraft-bedrock"
    }
    fn display_name(&self) -> &'static str {
        "Minecraft: Bedrock"
    }
    fn data_dir_name(&self) -> &'static str {
        "Bedrock"
    }
    fn uses_admin_password(&self) -> bool {
        false
    }
    fn uses_memory(&self) -> bool {
        false
    }
    fn tunnel_spec(&self) -> Option<TunnelSpec> {
        Some(TunnelSpec { proto: Protocol::Udp, count: 1 })
    }
    fn tunnel_port_values(&self, port: u16) -> HashMap<String, String> {
        HashMap::from([("server-port".to_string(), port.to_string())])
    }
    fn needs_eula(&self) -> bool {
        true
    }
    fn join_hint(&self) -> &'static str {
        "En Minecraft Bedrock: Jugar → Servidores → Añadir servidor → pega la dirección y el puerto."
    }
    fn steam_app_id(&self) -> Option<u32> {
        None
    }
    fn known_branches(&self) -> Vec<BranchInfo> {
        vec![
            BranchInfo { key: "public".into(), label: "Estable".into() },
            BranchInfo { key: "preview".into(), label: "Preview (beta)".into() },
        ]
    }

    fn program_path(&self, install: &Installation) -> String {
        install.path.join(if cfg!(windows) { "bedrock_server.exe" } else { "bedrock_server" }).display().to_string()
    }

    fn build_launch(&self, inst: &ServerInstance, install: &Installation) -> Result<LaunchSpec, String> {
        let exe = install.path.join(if cfg!(windows) { "bedrock_server.exe" } else { "bedrock_server" });
        if !exe.is_file() {
            return Err("Falta el programa del servidor de Bedrock. Usa «Reparar instalación» en la pestaña Versión.".into());
        }
        let cwd = world_dir(inst);
        let version = crate::installer::installed_version(&install.path).unwrap_or_default();
        stage_program(&install.path, &cwd, &version)?;
        let name = &inst.server_name;
        let notes = vec!["[ServerHub] Al crear este servidor aceptas el EULA y la política de privacidad de Minecraft (https://minecraft.net/eula).".to_string()];
        // El nombre del servidor va en la línea de comandos para poder reconocer el proceso tras reiniciar ServerHub.
        #[cfg(windows)]
        let (program, args) = ("cmd".to_string(), vec!["/c".to_string(), format!("title serverhub-{name} & bedrock_server.exe")]);
        #[cfg(not(windows))]
        let (program, args) = (
            "sh".to_string(),
            vec!["-c".to_string(), "LD_LIBRARY_PATH=. ./bedrock_server; ec=$?; exit $ec".to_string(), format!("serverhub-{name}")],
        );
        Ok(LaunchSpec { program, args, cwd, env: vec![], notes })
    }

    fn graceful_stop_commands(&self) -> Vec<String> {
        vec!["stop".into()]
    }

    fn config_files(&self, inst: &ServerInstance) -> Vec<ConfigFile> {
        let d = world_dir(inst);
        let f = |id: &str, label: &str, name: &str, kind| ConfigFile { id: id.into(), label: label.into(), path: d.join(name), kind };
        vec![
            f("ini", "Configuración del servidor (server.properties)", "server.properties", ConfigKind::Ini),
            f("allowlist", "Lista de permitidos (allowlist.json)", "allowlist.json", ConfigKind::Text),
            f("permissions", "Permisos (permissions.json)", "permissions.json", ConfigKind::Text),
        ]
    }

    fn common_settings(&self) -> Vec<SettingDef> {
        use SettingKind::*;
        let s = |k: &str, l: &str, kind, h: &str| SettingDef { key: k.into(), label: l.into(), kind, file_id: "ini".into(), help: h.into() };
        vec![
            s("server-name", "Nombre del servidor", Text, "Se muestra en la lista de servidores."),
            s("max-players", "Jugadores máximos", Number, "Número máximo de jugadores conectados."),
            s("server-port", "Puerto (UDP)", Number, "Puerto de conexión de los jugadores."),
            s("online-mode", "Verificar cuentas Xbox", Bool, "Solo entran jugadores con cuenta Xbox."),
            s("allow-list", "Lista de permitidos", Bool, "Solo entran los jugadores de allowlist.json."),
            s("gamemode", "Modo de juego", Text, "survival, creative o adventure."),
            s("difficulty", "Dificultad", Text, "peaceful, easy, normal o hard."),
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
        let c = fs::read_to_string(Self::props(inst)).unwrap_or_default();
        let g = |k: &str, d: u16| ini::get(&c, k).and_then(|v| v.parse().ok()).unwrap_or(d);
        vec![g("server-port", DEFAULT_PORT), g("server-portv6", DEFAULT_PORT_V6)]
    }

    fn connection_info(&self, inst: &ServerInstance) -> Option<ConnectionInfo> {
        Some(Self::parse_connection(&fs::read_to_string(Self::props(inst)).unwrap_or_default()))
    }

    fn broadcast_command(&self, message: &str) -> Option<String> {
        let clean: String = message.chars().filter(|c| *c != '\n' && *c != '\r').collect();
        Some(format!("say {clean}"))
    }

    fn player_count_command(&self) -> Option<&'static str> {
        Some("list")
    }

    fn player_count_parser(&self) -> Option<fn(&str) -> Option<u32>> {
        Some(super::minecraft::parse_player_count)
    }

    fn ready_line_pattern(&self) -> Option<&'static str> {
        Some("Server started.")
    }

    fn fatal_line_patterns(&self) -> Vec<&'static str> {
        vec!["Address already in use", "Segmentation fault", "error while loading shared libraries"]
    }

    fn allocate_ports(&self, used: &HashSet<u16>) -> Vec<PortAssign> {
        for k in 0u16..2000 {
            let (a, b) = (DEFAULT_PORT + 2 * k, DEFAULT_PORT_V6 + 2 * k);
            if !used.contains(&a) && !used.contains(&b) {
                return vec![PortAssign { key: "server-port".into(), port: a }, PortAssign { key: "server-portv6".into(), port: b }];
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
            fs::write(&path, format!("server-name={}\nlevel-name=Bedrock level\n", inst.name.replace(['\n', '\r'], " "))).map_err(|e| e.to_string())?;
        }
        self.apply_ports(inst, ports)
    }

    fn clone_data(&self, src: &ServerInstance, dst: &ServerInstance, _new_name: &str) -> Result<(), String> {
        // Solo lo propio del servidor: el programa se vuelve a enlazar al iniciar.
        let (s, d) = (world_dir(src), world_dir(dst));
        fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        for f in ["server.properties", "allowlist.json", "permissions.json"] {
            if s.join(f).is_file() {
                fs::copy(s.join(f), d.join(f)).map_err(|e| e.to_string())?;
            }
        }
        for dir in ["worlds", "config"] {
            if s.join(dir).is_dir() {
                crate::util::copy_dir_all(&s.join(dir), &d.join(dir)).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    fn default_data_dir(&self) -> PathBuf {
        crate::util::home_dir().join("Bedrock")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_reads_port_and_name() {
        let c = Bedrock::parse_connection("server-name=Casa\nserver-port=19140\n");
        assert_eq!((c.port, c.public_name.as_str()), (19140, "Casa"));
        assert_eq!(Bedrock::parse_connection("").port, 19132);
    }

    #[test]
    fn staging_links_program_and_keeps_data() {
        let d = tempfile::tempdir().unwrap();
        let ins = d.path().join("install");
        fs::create_dir_all(ins.join("behavior_packs")).unwrap();
        fs::create_dir_all(ins.join("config")).unwrap();
        fs::write(ins.join("bedrock_server"), "bin").unwrap();
        fs::write(ins.join("server.properties"), "server-name=Default\n").unwrap();
        fs::write(ins.join("behavior_packs/a"), "x").unwrap();
        fs::write(ins.join("config/c"), "c").unwrap();
        let cwd = d.path().join("srv");
        fs::create_dir_all(&cwd).unwrap();
        fs::write(cwd.join("server.properties"), "server-name=Mio\n").unwrap();
        stage_program(&ins, &cwd, "1.0").unwrap();
        assert_eq!(fs::read_to_string(cwd.join("bedrock_server")).unwrap(), "bin");
        assert_eq!(fs::read_to_string(cwd.join("behavior_packs/a")).unwrap(), "x");
        assert_eq!(fs::read_to_string(cwd.join("server.properties")).unwrap(), "server-name=Mio\n");
        assert!(cwd.join("config/c").is_file());
        // Nueva versión: se vuelve a enlazar.
        fs::write(ins.join("bedrock_server"), "bin2").unwrap();
        stage_program(&ins, &cwd, "2.0").unwrap();
        assert_eq!(fs::read_to_string(cwd.join("bedrock_server")).unwrap(), "bin2");
    }

    #[test]
    fn ports_allocation_pairs() {
        let b = Bedrock;
        let p = b.allocate_ports(&HashSet::from([19132]));
        assert_eq!((p[0].port, p[1].port), (19134, 19135));
    }
}
