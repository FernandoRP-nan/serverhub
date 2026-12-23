//! Valheim: servidor dedicado de Steam (app 896660). No tiene fichero de configuración propio:
//! todo va por argumentos, así que ServerHub guarda los ajustes en `serverhub.ini` y los traduce
//! al arrancar. Mundo, listas de admin y ajustes viven en `Worlds/<servidor>` (`-savedir`).

use super::common::*;
use super::*;
use std::fs;
use std::path::Path;

pub struct Valheim;

pub const DEFAULT_PORT: u16 = 2456;

const SECTIONS: &[(&str, &str)] = &[("general", "General"), ("world", "Mundo"), ("net", "Red")];

const METAS: &[Meta] = &[
    ("name", "general", "Nombre del servidor", "Nombre que aparece en la lista de servidores."),
    ("password", "general", "Contraseña", "Mínimo 5 caracteres y no puede estar contenida en el nombre."),
    ("world", "world", "Mundo", "Nombre del mundo (y de sus archivos). Si no existe, se crea al iniciar."),
    ("preset", "world", "Dificultad (preajuste)", "normal, casual, easy, hard, hardcore, immersive o hammock. Vacío = normal."),
    ("port", "net", "Puerto (UDP)", "Usa también los dos siguientes (puerto + 1 y + 2)."),
    ("public", "net", "Visible en la lista pública", "Si está desactivado solo se entra por IP."),
    ("crossplay", "net", "Juego cruzado (Xbox/Microsoft Store)", "Activa el servicio de juego cruzado de Valheim."),
];

fn exe(install: &Installation) -> PathBuf {
    install.path.join(if cfg!(windows) { "valheim_server.exe" } else { "valheim_server.x86_64" })
}

impl Valheim {
    fn config(inst: &ServerInstance) -> PathBuf {
        world_dir(inst).join("serverhub.ini")
    }

    pub fn read(inst: &ServerInstance) -> Settings {
        Settings::parse(&fs::read_to_string(Self::config(inst)).unwrap_or_default(), inst)
    }
}

/// Ajustes de `serverhub.ini` con sus valores por defecto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub name: String,
    pub world: String,
    pub password: String,
    pub port: u16,
    pub public: bool,
    pub crossplay: bool,
    pub preset: String,
}

impl Settings {
    pub fn parse(text: &str, inst: &ServerInstance) -> Settings {
        let get = |k: &str| ini::get(text, k).unwrap_or_default();
        let flag = |k: &str, d: bool| match get(k).to_ascii_lowercase().as_str() {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => d,
        };
        Settings {
            name: Some(get("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| inst.name.clone()),
            world: Some(get("world")).filter(|n| !n.is_empty()).unwrap_or_else(|| inst.server_name.clone()),
            password: get("password"),
            port: get("port").parse().unwrap_or(DEFAULT_PORT),
            public: flag("public", false),
            crossplay: flag("crossplay", false),
            preset: get("preset"),
        }
    }

    /// Mensaje en español si Valheim se negaría a arrancar con estos ajustes.
    pub fn problem(&self) -> Option<String> {
        if self.password.chars().count() < 5 {
            return Some("La contraseña de Valheim debe tener al menos 5 caracteres (Ajustes → Contraseña).".into());
        }
        if self.name.to_lowercase().contains(&self.password.to_lowercase()) {
            return Some("La contraseña de Valheim no puede estar contenida en el nombre del servidor.".into());
        }
        if self.world.trim().is_empty() {
            return Some("Falta el nombre del mundo.".into());
        }
        None
    }

    /// Argumentos de `valheim_server` (sin `-savedir`, que depende de la instancia).
    pub fn args(&self, savedir: &Path) -> Vec<String> {
        let mut a: Vec<String> = ["-nographics", "-batchmode"].iter().map(|s| s.to_string()).collect();
        a.extend([
            "-name".into(),
            self.name.clone(),
            "-port".into(),
            self.port.to_string(),
            "-world".into(),
            self.world.clone(),
            "-password".into(),
            self.password.clone(),
            "-savedir".into(),
            savedir.display().to_string(),
            "-public".into(),
            if self.public { "1" } else { "0" }.into(),
            "-logFile".into(),
            "-".into(),
        ]);
        if self.crossplay {
            a.push("-crossplay".into());
        }
        if !self.preset.trim().is_empty() {
            a.extend(["-preset".into(), self.preset.trim().to_lowercase()]);
        }
        a
    }
}

impl GameProvider for Valheim {
    fn id(&self) -> &'static str {
        "valheim"
    }
    fn display_name(&self) -> &'static str {
        "Valheim"
    }
    fn data_dir_name(&self) -> &'static str {
        "Valheim"
    }
    fn steam_app_id(&self) -> Option<u32> {
        Some(896660)
    }
    fn uses_admin_password(&self) -> bool {
        false
    }
    fn uses_memory(&self) -> bool {
        false
    }
    fn tunnel_spec(&self) -> Option<TunnelSpec> {
        Some(TunnelSpec { proto: Protocol::Udp, count: 2 })
    }
    fn tunnel_port_values(&self, port: u16) -> HashMap<String, String> {
        HashMap::from([("port".to_string(), port.to_string())])
    }
    fn join_hint(&self) -> &'static str {
        "En Valheim: Unirse a la partida → pestaña «Unirse por IP» → escribe la dirección y el puerto (por ejemplo 1.2.3.4:2456) y la contraseña del servidor."
    }
    fn known_branches(&self) -> Vec<BranchInfo> {
        vec![BranchInfo { key: "public".into(), label: "Estable".into() }]
    }

    fn program_path(&self, install: &Installation) -> String {
        exe(install).display().to_string()
    }

    fn build_launch(&self, inst: &ServerInstance, install: &Installation) -> Result<LaunchSpec, String> {
        let program = exe(install);
        if !program.is_file() {
            return Err("Falta el programa del servidor de Valheim. Usa «Reparar instalación» en la pestaña Versión.".into());
        }
        let cfg = Self::config(inst);
        if !cfg.is_file() {
            return Err(format!("Falta {}. Crea el servidor de nuevo o restaura el archivo.", cfg.display()));
        }
        let s = Self::read(inst);
        if let Some(p) = s.problem() {
            return Err(p);
        }
        let dir = world_dir(inst);
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut args = s.args(&dir);
        args.extend(inst.extra_args.iter().cloned());
        let mut env = vec![("SteamAppId".to_string(), "892970".to_string())];
        if !cfg!(windows) {
            let old = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
            env.push(("LD_LIBRARY_PATH".into(), format!("./linux64:{old}")));
        }
        Ok(LaunchSpec {
            program: program.display().to_string(),
            args,
            cwd: install.path.clone(),
            env,
            notes: vec![format!("[ServerHub] Valheim: mundo «{}», puerto UDP {}.", s.world, s.port)],
        })
    }

    /// Valheim no tiene consola: guarda y cierra al recibir una interrupción (Ctrl+C).
    fn graceful_stop_commands(&self) -> Vec<String> {
        vec!["interrupt".into()]
    }

    fn remote_console(&self, _inst: &ServerInstance) -> Option<crate::remote_console::Remote> {
        Some(crate::remote_console::Remote::Interrupt)
    }

    fn config_files(&self, inst: &ServerInstance) -> Vec<ConfigFile> {
        let d = world_dir(inst);
        let f = |id: &str, label: &str, name: &str, kind| ConfigFile { id: id.into(), label: label.into(), path: d.join(name), kind };
        vec![
            f("ini", "Ajustes del servidor (serverhub.ini)", "serverhub.ini", ConfigKind::Ini),
            f("admins", "Administradores (adminlist.txt)", "adminlist.txt", ConfigKind::Text),
            f("banned", "Jugadores vetados (bannedlist.txt)", "bannedlist.txt", ConfigKind::Text),
            f("permitted", "Lista blanca (permittedlist.txt)", "permittedlist.txt", ConfigKind::Text),
        ]
    }

    fn common_settings(&self) -> Vec<SettingDef> {
        use SettingKind::*;
        let s = |k: &str, l: &str, kind, h: &str| SettingDef { key: k.into(), label: l.into(), kind, file_id: "ini".into(), help: h.into() };
        let opt = |v: &str, l: &str| SelectOption { value: v.into(), label: l.into() };
        vec![
            s("name", "Nombre del servidor", Text, "Nombre que aparece en la lista de servidores."),
            s("password", "Contraseña", Password, "Mínimo 5 caracteres y no puede estar contenida en el nombre."),
            s("world", "Mundo", Text, "Si no existe, se crea al iniciar."),
            s(
                "preset",
                "Dificultad",
                Select {
                    options: vec![
                        opt("", "Normal"),
                        opt("casual", "Casual"),
                        opt("easy", "Fácil"),
                        opt("hard", "Difícil"),
                        opt("hardcore", "Hardcore"),
                        opt("immersive", "Inmersivo"),
                        opt("hammock", "Hamaca"),
                    ],
                },
                "Preajuste de dificultad del mundo.",
            ),
            s("port", "Puerto (UDP)", Number, "Usa también puerto + 1 y puerto + 2."),
            s("public", "Visible en la lista pública", Bool, "Si está desactivado solo se entra por IP."),
            s("crossplay", "Juego cruzado", Bool, "Permite jugadores de Xbox y Microsoft Store."),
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
        let p = Self::read(inst).port;
        vec![p, p.saturating_add(1), p.saturating_add(2)]
    }

    fn extra_ports(&self, inst: &ServerInstance) -> Vec<(u16, Protocol)> {
        vec![(Self::read(inst).port.saturating_add(2), Protocol::Udp)]
    }

    fn connection_info(&self, inst: &ServerInstance) -> Option<ConnectionInfo> {
        let s = Self::read(inst);
        Some(ConnectionInfo { port: s.port, udp_port: s.port.saturating_add(1), password: s.password, public_name: s.name, upnp: None })
    }

    fn ready_line_pattern(&self) -> Option<&'static str> {
        Some("Game server connected")
    }

    fn fatal_line_patterns(&self) -> Vec<&'static str> {
        vec!["Address already in use"]
    }

    fn allocate_ports(&self, used: &HashSet<u16>) -> Vec<PortAssign> {
        for k in 0u16..600 {
            let p = DEFAULT_PORT + k * 3;
            if (0..3).all(|i| !used.contains(&(p + i))) {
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
            let name = inst.name.replace(['\n', '\r', '"'], " ");
            fs::write(
                &path,
                format!(
                    "# Ajustes de Valheim (ServerHub): se convierten en argumentos al arrancar\nname={name}\nworld={}\npassword={}\npublic=false\ncrossplay=false\npreset=\n",
                    inst.server_name,
                    crate::util::random_password()
                ),
            )
            .map_err(|e| e.to_string())?;
        }
        self.apply_ports(inst, ports)
    }

    fn clone_data(&self, src: &ServerInstance, dst: &ServerInstance, new_name: &str) -> Result<(), String> {
        let (s, d) = (world_dir(src), world_dir(dst));
        fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        for f in ["serverhub.ini", "adminlist.txt", "bannedlist.txt", "permittedlist.txt"] {
            if s.join(f).is_file() {
                fs::copy(s.join(f), d.join(f)).map_err(|e| e.to_string())?;
            }
        }
        // El mundo se llama como el servidor: la copia lleva el nombre nuevo.
        let old_world = Self::read(src).world;
        let ini_path = Self::config(dst);
        let content = fs::read_to_string(&ini_path).unwrap_or_default();
        let content = ini::set(&ini::set(&content, "world", new_name), "name", &dst.name.replace(['\n', '\r', '"'], " "));
        fs::write(&ini_path, content).map_err(|e| e.to_string())?;
        let (sw, dw) = (s.join("worlds_local"), d.join("worlds_local"));
        if sw.is_dir() {
            fs::create_dir_all(&dw).map_err(|e| e.to_string())?;
            for ext in ["fwl", "db", "fwl.old", "db.old"] {
                let from = sw.join(format!("{old_world}.{ext}"));
                if from.is_file() {
                    fs::copy(&from, dw.join(format!("{new_name}.{ext}"))).map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }

    fn default_data_dir(&self) -> PathBuf {
        crate::util::home_dir().join("Valheim")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inst(dir: &Path, n: &str) -> ServerInstance {
        ServerInstance {
            id: "x".into(), name: n.into(), provider: "valheim".into(), installation_id: "i".into(), server_name: crate::util::slugify(n),
            data_dir: dir.to_path_buf(), admin_password: String::new(), auto_update_on_start: false, extra_args: vec![],
            memory_gb: None, upnp_off: false, created_at: chrono::Utc::now(), shared: None,
        }
    }

    #[test]
    fn arguments_and_validation() {
        let i = inst(Path::new("/x"), "Mi Valheim");
        let mut s = Settings::parse("password=secreto\nport=2460\npublic=true\npreset=Hard\n", &i);
        assert_eq!((s.name.as_str(), s.world.as_str(), s.port, s.public), ("Mi Valheim", "mi_valheim", 2460, true));
        assert!(s.problem().is_none());
        let a = s.args(Path::new("/save"));
        let at = |k: &str| a.iter().position(|x| x == k).map(|p| a[p + 1].clone());
        assert_eq!(at("-port").as_deref(), Some("2460"));
        assert_eq!(at("-public").as_deref(), Some("1"));
        assert_eq!(at("-preset").as_deref(), Some("hard"));
        assert_eq!(at("-savedir").as_deref(), Some("/save"));
        s.password = "abc".into();
        assert!(s.problem().unwrap().contains("5 caracteres"));
        s.password = "valheim".into();
        s.name = "Mi Valheim".into();
        assert!(s.problem().unwrap().contains("contenida"));
    }

    #[test]
    fn create_clone_ports() {
        let d = tempfile::tempdir().unwrap();
        let a = inst(&d.path().join("a"), "Mundo A");
        let v = Valheim;
        v.create_data(&a, &v.allocate_ports(&HashSet::from([2456, 2457]))).unwrap();
        assert_eq!(v.ports(&a), vec![2459, 2460, 2461]);
        assert!(Valheim::read(&a).problem().is_none());
        let wl = world_dir(&a).join("worlds_local");
        fs::create_dir_all(&wl).unwrap();
        fs::write(wl.join("mundo_a.fwl"), "f").unwrap();
        fs::write(wl.join("mundo_a.db"), "d").unwrap();
        let b = inst(&d.path().join("b"), "Copia");
        v.clone_data(&a, &b, "copia").unwrap();
        assert!(world_dir(&b).join("worlds_local/copia.db").is_file());
        assert_eq!(Valheim::read(&b).world, "copia");
        // Lanzamiento con un programa falso.
        let ins_dir = d.path().join("ins");
        fs::create_dir_all(&ins_dir).unwrap();
        let ins = Installation { id: "i".into(), provider: "valheim".into(), app_id: 896660, branch: "public".into(), path: ins_dir, buildid: None, managed: true };
        assert!(v.build_launch(&a, &ins).is_err());
        fs::write(v.program_path(&ins), "x").unwrap();
        let l = v.build_launch(&a, &ins).unwrap();
        assert!(l.args.contains(&"-batchmode".to_string()) && l.args.iter().any(|x| x.contains("mundo_a")));
        assert!(l.env.iter().any(|(k, _)| k == "SteamAppId"));
    }
}
