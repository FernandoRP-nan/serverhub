//! Satisfactory: servidor dedicado de Steam (app 1690800). Puerto 7777 (TCP y UDP) y 8888 (TCP,
//! mensajería). El servidor guarda partidas y ajustes bajo la carpeta de configuración del usuario;
//! ServerHub la redirige a `Worlds/<servidor>/world_config` (XDG_CONFIG_HOME en Linux, LOCALAPPDATA en Windows).
//! La contraseña de administrador y la partida se reclaman desde el propio juego («Server Manager»).

use super::common::*;
use super::*;
use std::fs;

pub struct Satisfactory;

pub const DEFAULT_PORT: u16 = 7777;
pub const DEFAULT_RELIABLE: u16 = 8888;

const SECTIONS: &[(&str, &str)] = &[("players", "Jugadores"), ("net", "Red")];

const METAS: &[Meta] = &[
    ("max_players", "players", "Jugadores máximos", "Número máximo de jugadores conectados."),
    ("port", "net", "Puerto del juego (TCP y UDP)", ""),
    ("reliable_port", "net", "Puerto de mensajería (TCP)", "Lo usa el «Server Manager» del juego."),
];

fn script(install: &Installation) -> PathBuf {
    install.path.join(if cfg!(windows) { "FactoryServer.exe" } else { "FactoryServer.sh" })
}

impl Satisfactory {
    fn config(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join("serverhub.ini")
    }

    fn base(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join("world_config")
    }

    /// `Epic/FactoryGame/Saved` dentro de la carpeta redirigida (igual en Linux y Windows).
    fn saved(inst: &ServerInstance) -> PathBuf {
        Self::base(inst).join("Epic").join("FactoryGame").join("Saved")
    }

    fn read(inst: &ServerInstance) -> (u16, u16, u32) {
        let t = fs::read_to_string(Self::config(inst)).unwrap_or_default();
        let n = |k: &str| ini::get(&t, k).and_then(|v| v.parse::<u32>().ok());
        (
            n("port").map(|v| v as u16).unwrap_or(DEFAULT_PORT),
            n("reliable_port").map(|v| v as u16).unwrap_or(DEFAULT_RELIABLE),
            n("max_players").unwrap_or(4),
        )
    }
}

/// Escribe `MaxPlayers` en la sección `[/Script/Engine.GameSession]` de `Game.ini`.
pub fn set_max_players(game_ini: &str, n: u32) -> String {
    const SEC: &str = "[/Script/Engine.GameSession]";
    let mut out = String::new();
    let (mut in_sec, mut done) = (false, false);
    for line in game_ini.split_inclusive('\n') {
        let t = line.trim();
        if t.starts_with('[') {
            if in_sec && !done {
                out.push_str(&format!("MaxPlayers={n}\n"));
                done = true;
            }
            in_sec = t == SEC;
        } else if in_sec && t.to_lowercase().starts_with("maxplayers=") {
            out.push_str(&format!("MaxPlayers={n}\n"));
            done = true;
            continue;
        }
        out.push_str(line);
    }
    if !done {
        if in_sec {
            if !out.ends_with('\n') {
                out.push('\n');
            }
        } else {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(SEC);
            out.push('\n');
        }
        out.push_str(&format!("MaxPlayers={n}\n"));
    }
    out
}

impl GameProvider for Satisfactory {
    fn id(&self) -> &'static str {
        "satisfactory"
    }
    fn display_name(&self) -> &'static str {
        "Satisfactory"
    }
    fn data_dir_name(&self) -> &'static str {
        "Satisfactory"
    }
    fn steam_app_id(&self) -> Option<u32> {
        Some(1690800)
    }
    /// Puerto principal TCP (y el mismo número en UDP, ver `connection_info`).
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
        "En Satisfactory: Server Manager → Añadir servidor → escribe la dirección y el puerto 7777. La primera vez, quien entra primero reclama el servidor con una contraseña de administrador y crea o sube la partida."
    }
    fn known_branches(&self) -> Vec<BranchInfo> {
        vec![
            BranchInfo { key: "public".into(), label: "Estable".into() },
            BranchInfo { key: "experimental".into(), label: "Experimental".into() },
        ]
    }

    fn program_path(&self, install: &Installation) -> String {
        script(install).display().to_string()
    }

    fn build_launch(&self, inst: &ServerInstance, install: &Installation) -> Result<LaunchSpec, String> {
        let program = script(install);
        if !program.is_file() {
            return Err("Falta el programa del servidor de Satisfactory. Usa «Reparar instalación» en la pestaña Versión.".into());
        }
        if !Self::config(inst).is_file() {
            return Err(format!("Falta {}. Crea el servidor de nuevo o restaura el archivo.", Self::config(inst).display()));
        }
        let (port, reliable, max) = Self::read(inst);
        let base = Self::base(inst);
        let cfg = Self::saved(inst).join("Config").join(if cfg!(windows) { "WindowsServer" } else { "LinuxServer" });
        fs::create_dir_all(&cfg).map_err(|e| format!("{}: {e}", cfg.display()))?;
        let game_ini = cfg.join("Game.ini");
        let cur = fs::read_to_string(&game_ini).unwrap_or_default();
        let new = set_max_players(&cur, max);
        if new != cur {
            fs::write(&game_ini, new).map_err(|e| e.to_string())?;
        }
        let mut args = vec![
            format!("-Port={port}"),
            format!("-ReliablePort={reliable}"),
            "-log".into(),
            "-unattended".into(),
            // Marca el proceso con el nombre del servidor (así se reconoce si ServerHub se reinicia).
            format!("-serverhub={}", inst.server_name),
        ];
        args.extend(inst.extra_args.iter().cloned());
        let env = if cfg!(windows) {
            vec![("LOCALAPPDATA".to_string(), base.join("Epic").display().to_string())]
        } else {
            vec![("XDG_CONFIG_HOME".to_string(), base.display().to_string())]
        };
        Ok(LaunchSpec {
            program: program.display().to_string(),
            args,
            cwd: install.path.clone(),
            env,
            notes: vec![format!("[ServerHub] Satisfactory: puerto {port} (TCP/UDP) y {reliable} (TCP). Datos en {}", base.display())],
        })
    }

    /// Sin consola: guarda y cierra al recibir una interrupción. La partida también se guarda sola cada pocos minutos.
    fn graceful_stop_commands(&self) -> Vec<String> {
        vec!["interrupt".into()]
    }

    fn remote_console(&self, _inst: &ServerInstance) -> Option<crate::remote_console::Remote> {
        Some(crate::remote_console::Remote::Interrupt)
    }

    fn config_files(&self, inst: &ServerInstance) -> Vec<ConfigFile> {
        let cfg = Self::saved(inst).join("Config").join(if cfg!(windows) { "WindowsServer" } else { "LinuxServer" });
        vec![
            ConfigFile { id: "ini".into(), label: "Ajustes del servidor (serverhub.ini)".into(), path: Self::config(inst), kind: ConfigKind::Ini },
            ConfigFile { id: "game".into(), label: "Game.ini".into(), path: cfg.join("Game.ini"), kind: ConfigKind::Ini },
        ]
    }

    fn common_settings(&self) -> Vec<SettingDef> {
        use SettingKind::*;
        let s = |k: &str, l: &str, kind, h: &str| SettingDef { key: k.into(), label: l.into(), kind, file_id: "ini".into(), help: h.into() };
        vec![
            s("max_players", "Jugadores máximos", Number, "Número máximo de jugadores conectados."),
            s("port", "Puerto del juego (TCP y UDP)", Number, "Los jugadores entran por este puerto."),
            s("reliable_port", "Puerto de mensajería (TCP)", Number, "Lo usa el «Server Manager» del juego."),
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
        let (p, r, _) = Self::read(inst);
        vec![p, r]
    }

    fn extra_ports(&self, inst: &ServerInstance) -> Vec<(u16, Protocol)> {
        vec![(Self::read(inst).1, Protocol::Tcp)]
    }

    /// `port` (TCP) y `udp_port` (el mismo número en UDP).
    fn connection_info(&self, inst: &ServerInstance) -> Option<ConnectionInfo> {
        let (p, _, _) = Self::read(inst);
        Some(ConnectionInfo { port: p, udp_port: p, password: String::new(), public_name: inst.name.clone(), upnp: None })
    }

    fn ready_line_pattern(&self) -> Option<&'static str> {
        Some("listening on port")
    }

    fn fatal_line_patterns(&self) -> Vec<&'static str> {
        vec!["Address already in use"]
    }

    fn allocate_ports(&self, used: &HashSet<u16>) -> Vec<PortAssign> {
        for k in 0u16..2000 {
            let (g, r) = (DEFAULT_PORT + k, DEFAULT_RELIABLE + k);
            if !used.contains(&g) && !used.contains(&r) {
                return vec![PortAssign { key: "port".into(), port: g }, PortAssign { key: "reliable_port".into(), port: r }];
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
            fs::write(&path, "# Ajustes de Satisfactory (ServerHub)\nmax_players=4\n").map_err(|e| e.to_string())?;
        }
        self.apply_ports(inst, ports)
    }

    fn clone_data(&self, src: &ServerInstance, dst: &ServerInstance, _new_name: &str) -> Result<(), String> {
        let (s, d) = (world_dir(src), world_dir(dst));
        fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        if s.join("serverhub.ini").is_file() {
            fs::copy(s.join("serverhub.ini"), d.join("serverhub.ini")).map_err(|e| e.to_string())?;
        }
        if s.join("world_config").is_dir() {
            copy_dir_except(&s.join("world_config"), &d.join("world_config"), &["Logs", "Crashes"]).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn default_data_dir(&self) -> PathBuf {
        crate::util::home_dir().join("Satisfactory")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn inst(dir: &Path, n: &str) -> ServerInstance {
        ServerInstance {
            id: "x".into(), name: n.into(), provider: "satisfactory".into(), installation_id: "i".into(), server_name: n.into(),
            data_dir: dir.to_path_buf(), admin_password: String::new(), auto_update_on_start: false, extra_args: vec![],
            memory_gb: None, upnp_off: false, created_at: chrono::Utc::now(), shared: None,
        }
    }

    #[test]
    fn max_players_in_game_ini() {
        assert_eq!(set_max_players("", 6), "[/Script/Engine.GameSession]\nMaxPlayers=6\n");
        let t = "[/Script/Engine.GameSession]\nMaxPlayers=4\n[Other]\nA=1\n";
        assert_eq!(set_max_players(t, 8), "[/Script/Engine.GameSession]\nMaxPlayers=8\n[Other]\nA=1\n");
        let t = "[/Script/Engine.GameSession]\nFoo=1\n[Other]\nA=1\n";
        assert_eq!(set_max_players(t, 2), "[/Script/Engine.GameSession]\nFoo=1\nMaxPlayers=2\n[Other]\nA=1\n");
        assert_eq!(set_max_players("[X]\nA=1", 3), "[X]\nA=1\n[/Script/Engine.GameSession]\nMaxPlayers=3\n");
    }

    #[test]
    fn ports_launch_and_clone() {
        let d = tempfile::tempdir().unwrap();
        let a = inst(&d.path().join("a"), "fabrica");
        let s = Satisfactory;
        s.create_data(&a, &s.allocate_ports(&HashSet::from([7777]))).unwrap();
        assert_eq!(s.ports(&a), vec![7778, 8889]);
        let c = s.connection_info(&a).unwrap();
        assert_eq!((c.port, c.udp_port), (7778, 7778));
        assert_eq!(s.extra_ports(&a), vec![(8889, Protocol::Tcp)]);
        let ins_dir = d.path().join("ins");
        fs::create_dir_all(&ins_dir).unwrap();
        let ins = Installation { id: "i".into(), provider: "satisfactory".into(), app_id: 1690800, branch: "public".into(), path: ins_dir, buildid: None, managed: true };
        assert!(s.build_launch(&a, &ins).is_err());
        fs::write(s.program_path(&ins), "x").unwrap();
        let l = s.build_launch(&a, &ins).unwrap();
        assert!(l.args.contains(&"-Port=7778".to_string()) && l.args.contains(&"-ReliablePort=8889".to_string()));
        assert!(l.env.iter().any(|(k, v)| (k == "XDG_CONFIG_HOME" || k == "LOCALAPPDATA") && v.contains("world_config")));
        let save = Satisfactory::saved(&a).join("SaveGames/server");
        fs::create_dir_all(&save).unwrap();
        fs::write(save.join("fabrica.sav"), "s").unwrap();
        let b = inst(&d.path().join("b"), "copia");
        s.clone_data(&a, &b, "copia").unwrap();
        assert!(Satisfactory::saved(&b).join("SaveGames/server/fabrica.sav").is_file());
    }
}
