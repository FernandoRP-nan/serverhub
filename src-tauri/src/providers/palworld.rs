//! Palworld: servidor dedicado de Steam (app 2394010). La configuración es una sola línea
//! `OptionSettings=(...)`. El servidor guarda todo en `<instalación>/Pal/Saved`; ServerHub enlaza esa
//! carpeta con `Worlds/<servidor>/world_data` al arrancar para que cada servidor tenga su mundo.
//! Los comandos (guardar, avisar, cerrar) van por RCON, que ServerHub activa y deja solo en este equipo.

use super::common::*;
use super::kv;
use super::*;
use std::fs;
use std::path::Path;

pub struct Palworld;

pub const DEFAULT_PORT: u16 = 8211;
pub const DEFAULT_RCON: u16 = 25575;

const SECTIONS: &[(&str, &str)] = &[
    ("general", "General"),
    ("players", "Jugadores"),
    ("rates", "Ritmo del juego"),
    ("world", "Mundo"),
    ("net", "Red"),
];

const METAS: &[Meta] = &[
    ("ServerName", "general", "Nombre del servidor", "Nombre que ve la gente."),
    ("ServerDescription", "general", "Descripción", ""),
    ("ServerPassword", "players", "Contraseña del servidor", "Vacía = sin contraseña."),
    ("AdminPassword", "players", "Contraseña de administrador", "Se usa en el juego con /AdminPassword y para los comandos de ServerHub."),
    ("ServerPlayerMaxNum", "players", "Jugadores máximos", ""),
    ("bIsPvP", "players", "PvP", "Permite el daño entre jugadores."),
    ("bEnablePlayerToPlayerDamage", "players", "Daño entre jugadores", ""),
    ("bEnableFriendlyFire", "players", "Fuego amigo", ""),
    ("Difficulty", "world", "Dificultad", "None, Casual, Normal o Hard."),
    ("DeathPenalty", "world", "Pérdida al morir", "None, Item, ItemAndEquipment o All."),
    ("bIsUseBackupSaveData", "world", "Copias automáticas del mundo", "El juego guarda copias de seguridad por su cuenta."),
    ("ExpRate", "rates", "Experiencia", "1 = normal."),
    ("PalCaptureRate", "rates", "Captura de Pals", "1 = normal."),
    ("PalSpawnNumRate", "rates", "Aparición de Pals", "1 = normal."),
    ("DayTimeSpeedRate", "rates", "Velocidad del día", "1 = normal."),
    ("NightTimeSpeedRate", "rates", "Velocidad de la noche", "1 = normal."),
    ("CollectionDropRate", "rates", "Recursos recolectados", "1 = normal."),
    ("PublicPort", "net", "Puerto (UDP)", "Puerto de conexión de los jugadores."),
    ("RCONEnabled", "net", "RCON (comandos de ServerHub)", "Déjalo activado: ServerHub lo usa para guardar y detener sin perder el mundo."),
    ("RCONPort", "net", "Puerto de RCON", "Solo local; no hace falta abrirlo en el router."),
];

fn script(install: &Installation) -> PathBuf {
    install.path.join(if cfg!(windows) { "PalServer.exe" } else { "PalServer.sh" })
}

fn platform_dir() -> &'static str {
    if cfg!(windows) { "WindowsServer" } else { "LinuxServer" }
}

impl Palworld {
    /// Configuración propia de ServerHub (viaja con el mundo y vale en cualquier sistema).
    fn config(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join("PalWorldSettings.ini")
    }

    /// Carpeta que el servidor ve como `Pal/Saved`.
    fn saved(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join("world_data")
    }

    fn text(inst: &ServerInstance) -> String {
        fs::read_to_string(Self::config(inst)).unwrap_or_default()
    }

    fn num(text: &str, key: &str, d: u16) -> u16 {
        kv::option_get(text, key).and_then(|v| v.parse().ok()).unwrap_or(d)
    }

    pub fn parse_connection(text: &str) -> ConnectionInfo {
        ConnectionInfo {
            port: Self::num(text, "PublicPort", DEFAULT_PORT),
            udp_port: 0,
            password: kv::option_get(text, "ServerPassword").unwrap_or_default(),
            public_name: kv::option_get(text, "ServerName").unwrap_or_default(),
            upnp: None,
        }
    }

    /// Plantilla mínima: el resto de opciones toma los valores del juego.
    fn initial(inst: &ServerInstance, ports: &[PortAssign]) -> String {
        let port = |k: &str, d: u16| ports.iter().find(|p| p.key == k).map(|p| p.port).unwrap_or(d);
        let name = inst.name.replace(['\n', '\r', '"', ','], " ");
        let admin = if inst.admin_password.is_empty() { crate::util::random_password() } else { inst.admin_password.clone() };
        let body = format!(
            "ServerName=\"{name}\",ServerDescription=\"\",ServerPassword=\"\",AdminPassword=\"{admin}\",ServerPlayerMaxNum=16,PublicPort={},RCONEnabled=True,RCONPort={},RESTAPIEnabled=False,bIsUseBackupSaveData=True",
            port("PublicPort", DEFAULT_PORT),
            port("RCONPort", DEFAULT_RCON)
        );
        format!("[/Script/Pal.PalGameWorldSettings]\nOptionSettings=({body})\n")
    }
}

/// Enlaza `link` con `target` (enlace simbólico en Unix, unión de directorios en Windows).
fn make_link(link: &Path, target: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).map_err(|e| format!("No se pudo enlazar {}: {e}", link.display()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let st = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| e.to_string())?;
        if st.status.success() { Ok(()) } else { Err(format!("No se pudo enlazar {}", link.display())) }
    }
}

fn remove_link(link: &Path) -> Result<(), String> {
    // Un enlace de directorio se quita con remove_dir en Windows y con remove_file en Unix.
    fs::remove_file(link).or_else(|_| fs::remove_dir(link)).map_err(|e| format!("No se pudo quitar el enlace {}: {e}", link.display()))
}

/// Deja `link` apuntando a `target` sin perder lo que hubiera en una carpeta real.
pub fn ensure_link(link: &Path, target: &Path) -> Result<(), String> {
    fs::create_dir_all(target).map_err(|e| format!("{}: {e}", target.display()))?;
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if let Ok(cur) = fs::read_link(link) {
        if cur == target {
            return Ok(());
        }
        remove_link(link)?;
    } else if link.is_dir() {
        // Carpeta real (primer arranque anterior): su contenido pasa al mundo si este aún está vacío.
        let target_empty = fs::read_dir(target).map(|mut d| d.next().is_none()).unwrap_or(true);
        if target_empty {
            crate::util::copy_dir_all(link, target).map_err(|e| e.to_string())?;
            fs::remove_dir_all(link).map_err(|e| e.to_string())?;
        } else {
            let mut old = link.to_path_buf().into_os_string();
            old.push(".serverhub-old");
            let old = PathBuf::from(old);
            let _ = fs::remove_dir_all(&old);
            fs::rename(link, &old).map_err(|e| e.to_string())?;
        }
    } else if link.exists() {
        return Err(format!("{} no es una carpeta", link.display()));
    }
    make_link(link, target)
}

impl GameProvider for Palworld {
    fn id(&self) -> &'static str {
        "palworld"
    }
    fn display_name(&self) -> &'static str {
        "Palworld"
    }
    fn data_dir_name(&self) -> &'static str {
        "Palworld"
    }
    fn steam_app_id(&self) -> Option<u32> {
        Some(2394010)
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
        HashMap::from([("PublicPort".to_string(), port.to_string())])
    }
    fn join_hint(&self) -> &'static str {
        "En Palworld: Unirse a un mundo multijugador → escribe la dirección y el puerto (por ejemplo 1.2.3.4:8211) en el campo de abajo y la contraseña del servidor."
    }
    fn known_branches(&self) -> Vec<BranchInfo> {
        vec![BranchInfo { key: "public".into(), label: "Estable".into() }]
    }

    fn program_path(&self, install: &Installation) -> String {
        script(install).display().to_string()
    }

    fn build_launch(&self, inst: &ServerInstance, install: &Installation) -> Result<LaunchSpec, String> {
        let program = script(install);
        if !program.is_file() {
            return Err("Falta el programa del servidor de Palworld. Usa «Reparar instalación» en la pestaña Versión.".into());
        }
        let text = Self::text(inst);
        if text.trim().is_empty() {
            return Err(format!("Falta {}. Crea el servidor de nuevo o restaura el archivo.", Self::config(inst).display()));
        }
        // Un solo servidor de Palworld por instalación a la vez: comparten la carpeta Pal/Saved.
        let owner_file = install.path.join("Pal").join(".serverhub-owner");
        if let Ok(owner) = fs::read_to_string(&owner_file) {
            let owner = owner.trim();
            if owner != inst.id && crate::orphan::load().iter().any(|e| e.id == owner) {
                return Err("Otro servidor de Palworld está en marcha con esta misma instalación. Detenlo antes de iniciar este.".into());
            }
        }
        ensure_link(&install.path.join("Pal").join("Saved"), &Self::saved(inst))?;
        let _ = fs::write(&owner_file, &inst.id);
        // El servidor lee su configuración de Saved/Config/<sistema>Server.
        let cfg_dir = Self::saved(inst).join("Config").join(platform_dir());
        fs::create_dir_all(&cfg_dir).map_err(|e| e.to_string())?;
        // RCON activo y contraseña de administrador siempre: ServerHub los necesita para detener sin perder el mundo.
        let mut text = text;
        let admin = kv::option_get(&text, "AdminPassword").unwrap_or_default();
        let mut fix: Vec<(String, String)> = vec![("RCONEnabled".into(), "True".into())];
        if admin.is_empty() {
            let pw = if inst.admin_password.is_empty() { crate::util::random_password() } else { inst.admin_password.clone() };
            fix.push(("AdminPassword".into(), format!("\"{pw}\"")));
        }
        text = kv::write_options(&text, &fix);
        write_config_atomic(&Self::config(inst), &text)?;
        fs::write(cfg_dir.join("PalWorldSettings.ini"), &text).map_err(|e| e.to_string())?;

        let port = Self::num(&text, "PublicPort", DEFAULT_PORT);
        let players = Self::num(&text, "ServerPlayerMaxNum", 16);
        let mut args = vec![
            format!("-port={port}"),
            format!("-players={players}"),
            "-useperfthreads".into(),
            "-NoAsyncLoadingThread".into(),
            "-UseMultithreadForDS".into(),
            "-logformat=text".into(),
            // Marca el proceso con el nombre del servidor (así se reconoce si ServerHub se reinicia).
            format!("-serverhub={}", inst.server_name),
        ];
        args.extend(inst.extra_args.iter().cloned());
        Ok(LaunchSpec {
            program: program.display().to_string(),
            args,
            cwd: install.path.clone(),
            env: vec![],
            notes: vec![format!("[ServerHub] Palworld: puerto UDP {port}, hasta {players} jugadores. Mundo en {}", Self::saved(inst).display())],
        })
    }

    fn graceful_stop_commands(&self) -> Vec<String> {
        vec!["Save".into(), "DoExit".into()]
    }

    fn remote_console(&self, inst: &ServerInstance) -> Option<crate::remote_console::Remote> {
        let t = Self::text(inst);
        Some(crate::remote_console::Remote::Rcon {
            port: Self::num(&t, "RCONPort", DEFAULT_RCON),
            password: kv::option_get(&t, "AdminPassword").unwrap_or_default(),
        })
    }

    fn config_files(&self, inst: &ServerInstance) -> Vec<ConfigFile> {
        vec![ConfigFile { id: "ini".into(), label: "Configuración (PalWorldSettings.ini)".into(), path: Self::config(inst), kind: ConfigKind::Text }]
    }

    /// Los ajustes de Palworld van en una sola línea: se editan con el editor visual.
    fn common_settings(&self) -> Vec<SettingDef> {
        Vec::new()
    }

    fn config_schema(&self, inst: &ServerInstance) -> Vec<crate::config::ConfigDoc> {
        let path = Self::config(inst);
        vec![match fs::read_to_string(&path) {
            Ok(t) => kv::doc_from_pairs("server", "Servidor", "ini", &kv::read_options(&t), SECTIONS, METAS, true),
            Err(_) => crate::config::ConfigDoc::empty("server", "Servidor", "ini", "El archivo aún no existe."),
        }]
    }

    fn apply_config_changes(&self, inst: &ServerInstance, doc_id: &str, changes: &HashMap<String, serde_json::Value>, write: bool) -> Result<(), String> {
        if doc_id != "server" {
            return Err(format!("Documento desconocido: {doc_id}"));
        }
        let path = Self::config(inst);
        let text = fs::read_to_string(&path).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?;
        let out = kv::apply_options(&text, changes)?;
        if !write || out == text {
            return Ok(());
        }
        write_config_atomic(&path, &out)
    }

    fn ports(&self, inst: &ServerInstance) -> Vec<u16> {
        let t = Self::text(inst);
        vec![Self::num(&t, "PublicPort", DEFAULT_PORT), Self::num(&t, "RCONPort", DEFAULT_RCON)]
    }

    fn connection_info(&self, inst: &ServerInstance) -> Option<ConnectionInfo> {
        Some(Self::parse_connection(&Self::text(inst)))
    }

    fn broadcast_command(&self, message: &str) -> Option<String> {
        // Palworld solo toma la primera palabra si hay espacios: se unen con guiones bajos.
        let clean: String = message.chars().filter(|c| !matches!(c, '\n' | '\r')).map(|c| if c == ' ' { '_' } else { c }).collect();
        Some(format!("Broadcast {clean}"))
    }

    fn player_count_command(&self) -> Option<&'static str> {
        Some("ShowPlayers")
    }

    fn player_count_parser(&self) -> Option<fn(&str) -> Option<u32>> {
        Some(parse_player_count)
    }

    fn ready_line_pattern(&self) -> Option<&'static str> {
        Some("Running Palworld dedicated server")
    }

    fn fatal_line_patterns(&self) -> Vec<&'static str> {
        vec!["Address already in use", "Fatal error!"]
    }

    fn allocate_ports(&self, used: &HashSet<u16>) -> Vec<PortAssign> {
        for k in 0u16..2000 {
            let (g, r) = (DEFAULT_PORT + k, DEFAULT_RCON + k);
            if !used.contains(&g) && !used.contains(&r) {
                return vec![PortAssign { key: "PublicPort".into(), port: g }, PortAssign { key: "RCONPort".into(), port: r }];
            }
        }
        vec![]
    }

    fn apply_ports(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String> {
        let path = Self::config(inst);
        let text = fs::read_to_string(&path).unwrap_or_default();
        let ch: Vec<(String, String)> = ports.iter().map(|p| (p.key.clone(), p.port.to_string())).collect();
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::write(&path, kv::write_options(&text, &ch)).map_err(|e| e.to_string())
    }

    fn create_data(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String> {
        fs::create_dir_all(world_dir(inst)).map_err(|e| e.to_string())?;
        let path = Self::config(inst);
        if !path.exists() {
            fs::write(&path, Self::initial(inst, ports)).map_err(|e| e.to_string())?;
        }
        self.apply_ports(inst, ports)
    }

    fn clone_data(&self, src: &ServerInstance, dst: &ServerInstance, _new_name: &str) -> Result<(), String> {
        let (s, d) = (world_dir(src), world_dir(dst));
        fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        if s.join("PalWorldSettings.ini").is_file() {
            let t = fs::read_to_string(s.join("PalWorldSettings.ini")).map_err(|e| e.to_string())?;
            let name = dst.name.replace(['\n', '\r', '"', ','], " ");
            let t = kv::write_options(&t, &[("ServerName".into(), format!("\"{name}\""))]);
            fs::write(d.join("PalWorldSettings.ini"), t).map_err(|e| e.to_string())?;
        }
        if s.join("world_data").is_dir() {
            copy_dir_except(&s.join("world_data"), &d.join("world_data"), &["Logs", "Crashes"]).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn default_data_dir(&self) -> PathBuf {
        crate::util::home_dir().join("Palworld")
    }
}

/// Respuesta de `ShowPlayers` (cabecera `name,playeruid,steamid` y una línea por jugador).
/// ServerHub añade «Jugadores conectados: N» al final de la respuesta (ver `summarize`).
pub fn parse_player_count(line: &str) -> Option<u32> {
    let l = line.trim().to_lowercase();
    l.strip_prefix("jugadores conectados:")?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inst(dir: &Path, n: &str) -> ServerInstance {
        ServerInstance {
            id: "x".into(), name: n.into(), provider: "palworld".into(), installation_id: "i".into(), server_name: n.into(),
            data_dir: dir.to_path_buf(), admin_password: "adminpw".into(), auto_update_on_start: false, extra_args: vec![],
            memory_gb: None, upnp_off: false, created_at: chrono::Utc::now(), shared: None,
        }
    }

    #[test]
    fn create_settings_and_ports() {
        let d = tempfile::tempdir().unwrap();
        let a = inst(&d.path().join("a"), "mundo");
        let p = Palworld;
        p.create_data(&a, &p.allocate_ports(&HashSet::from([8211, 25575]))).unwrap();
        assert_eq!(p.ports(&a), vec![8212, 25576]);
        let c = p.connection_info(&a).unwrap();
        assert_eq!((c.port, c.udp_port, c.public_name.as_str()), (8212, 0, "mundo"));
        assert_eq!(
            p.remote_console(&a),
            Some(crate::remote_console::Remote::Rcon { port: 25576, password: "adminpw".into() })
        );
        let doc = &p.config_schema(&a)[0];
        assert!(doc.sections.iter().any(|s| s.fields.iter().any(|f| f.path == "ServerPlayerMaxNum")));
        p.apply_config_changes(&a, "server", &HashMap::from([("ServerPlayerMaxNum".to_string(), serde_json::json!(8))]), true).unwrap();
        assert_eq!(kv::option_get(&Palworld::text(&a), "ServerPlayerMaxNum").as_deref(), Some("8"));
        assert_eq!(parse_player_count("Jugadores conectados: 3"), Some(3));
        assert_eq!(p.broadcast_command("hola a todos").as_deref(), Some("Broadcast hola_a_todos"));
    }

    #[cfg(unix)]
    #[test]
    fn link_moves_existing_saves_and_repoints() {
        let d = tempfile::tempdir().unwrap();
        let link = d.path().join("ins/Pal/Saved");
        fs::create_dir_all(link.join("SaveGames")).unwrap();
        fs::write(link.join("SaveGames/a.sav"), "1").unwrap();
        let t1 = d.path().join("w1/world_data");
        ensure_link(&link, &t1).unwrap();
        assert_eq!(fs::read_link(&link).unwrap(), t1);
        assert!(t1.join("SaveGames/a.sav").is_file());
        let t2 = d.path().join("w2/world_data");
        ensure_link(&link, &t2).unwrap();
        assert_eq!(fs::read_link(&link).unwrap(), t2);
        assert!(t1.join("SaveGames/a.sav").is_file());
        ensure_link(&link, &t2).unwrap();
    }

    #[test]
    fn launch_writes_platform_config() {
        let d = tempfile::tempdir().unwrap();
        let a = inst(&d.path().join("a"), "mundo");
        let p = Palworld;
        p.create_data(&a, &p.allocate_ports(&HashSet::new())).unwrap();
        let ins_dir = d.path().join("ins");
        fs::create_dir_all(&ins_dir).unwrap();
        let ins = Installation { id: "i".into(), provider: "palworld".into(), app_id: 2394010, branch: "public".into(), path: ins_dir, buildid: None, managed: true };
        assert!(p.build_launch(&a, &ins).is_err());
        fs::write(p.program_path(&ins), "x").unwrap();
        let l = p.build_launch(&a, &ins).unwrap();
        assert!(l.args.contains(&"-port=8211".to_string()));
        let cfg = Palworld::saved(&a).join("Config").join(platform_dir()).join("PalWorldSettings.ini");
        assert!(fs::read_to_string(cfg).unwrap().contains("RCONEnabled=True"));
    }
}
