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

/// Ejecutable de Java incluido en la instalación del servidor.
pub fn java_path(install: &Path) -> PathBuf {
    install.join("jre64").join("bin").join(if cfg!(windows) { "java.exe" } else { "java" })
}

/// Quita `-statistic <n>` (opción desconocida en 42.23) de una lista de argumentos.
pub fn strip_statistic(args: &mut Vec<String>) {
    while let Some(i) = args.iter().position(|a| a == "-statistic") {
        let end = if args.get(i + 1).is_some_and(|v| !v.starts_with('-')) { i + 2 } else { i + 1 };
        args.drain(i..end);
    }
}

impl Zomboid {
    fn ini_path(inst: &ServerInstance) -> PathBuf {
        inst.data_dir
            .join("Server")
            .join(format!("{}.ini", inst.server_name))
    }

    pub fn parse_connection(content: &str) -> ConnectionInfo {
        ConnectionInfo {
            port: Self::port_from_ini(content, "DefaultPort", DEFAULT_PORT),
            udp_port: Self::port_from_ini(content, "UDPPort", DEFAULT_UDP),
            password: ini::get(content, "Password").unwrap_or_default(),
            public_name: ini::get(content, "PublicName").unwrap_or_default(),
            upnp: ini::get(content, "UPnP").and_then(|v| match v.to_ascii_lowercase().as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            }),
        }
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
    /// Dos puertos UDP consecutivos (DefaultPort y UDPPort deben coincidir con los públicos).
    fn tunnel_spec(&self) -> Option<TunnelSpec> {
        Some(TunnelSpec { proto: Protocol::Udp, count: 2 })
    }
    fn tunnel_port_values(&self, port: u16) -> HashMap<String, String> {
        HashMap::from([("DefaultPort".to_string(), port.to_string()), ("UDPPort".to_string(), port.saturating_add(1).to_string())])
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

    fn program_path(&self, install: &Installation) -> String {
        java_path(&install.path).display().to_string()
    }

    /// Siempre lanzamiento directo de Java: el script oficial reenvía solo %1 %2 y perdería
    /// `-adminpassword` y `-cachedir`. Si falta Java es un error (nunca se cae a otro modo).
    fn build_launch(&self, inst: &ServerInstance, install: &Installation) -> Result<LaunchSpec, String> {
        let total = crate::memory::total_bytes();
        let gb = crate::memory::effective_gb(inst.memory_gb, total);
        let java = java_path(&install.path);
        if !java.is_file() {
            return Err(format!(
                "No se encontró Java en la instalación ({}). Usa «Reparar instalación» en la pestaña Versión.",
                java.display()
            ));
        }
        let windows = cfg!(windows);
        let mut warns: Vec<String> = Vec::new();
        let parsed = if windows {
            fs::read_to_string(install.path.join("StartServer64.bat")).ok().and_then(|b| parse_bat_in(&b, &install.path, &mut warns))
        } else {
            fs::read_to_string(install.path.join("ProjectZomboid64.json")).ok().and_then(|j| parse_json(&j))
        };
        if parsed.is_none() {
            warns.push("no se pudo leer la línea de Java del script oficial; se usan los argumentos por defecto".into());
        }
        let spec = finalize_spec(parsed.unwrap_or_else(|| default_java_spec(windows)), &install.path, windows, &mut warns);
        let ld = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
        let pre = std::env::var("LD_PRELOAD").unwrap_or_default();
        let mut l = build_direct(inst, &install.path, windows, &spec, gb, &ld, &pre, self.default_data_dir() != inst.data_dir);
        l.notes.extend(warns.iter().map(|w| format!("[ServerHub] Aviso: {w}.")));
        l.notes.push(format!("[ServerHub] Memoria: {gb} GB de {} GB", crate::memory::total_gb(total)));
        l.notes.push(format!("[ServerHub] Comando: {}", format_command(&l)));
        if crate::memory::over_limit(gb, total) {
            l.notes.push("[ServerHub] Aviso: es más del 75 % de la RAM del equipo; puede fallar al arrancar.".into());
        }
        Ok(l)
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
            st("UPnP", "UPnP (abrir puertos solo)", Bool, "Intenta abrir los puertos en tu router automáticamente. Necesario para que entren amigos de fuera de tu red."),
            st("PVP", "PVP", Bool, "Permite el daño entre jugadores."),
            st("Public", "Visible en la lista pública", Bool, "Aparece en la lista de servidores."),
            st("Open", "Abierto (sin lista blanca)", Bool, "Si está desactivado hay que registrar a los jugadores."),
            st("PauseEmpty", "Pausar sin jugadores", Bool, "El mundo se detiene cuando no hay nadie."),
            st("Map", "Mapa", Text, "Mapas separados por ';' (el último suele ser Muldraugh, KY)."),
            st("Mods", "Mods", Text, "IDs de mod separados por ';'."),
            st("WorkshopItems", "Elementos del Workshop", Text, "IDs del Workshop separados por ';'."),
        ]
    }

    fn config_schema(&self, inst: &ServerInstance) -> Vec<crate::config::ConfigDoc> {
        use crate::config as c;
        let files = self.config_files(inst);
        [("server", "Servidor", "ini"), ("world", "Mundo", "sandbox")]
            .iter()
            .map(|(id, label, fid)| {
                let path = files.iter().find(|f| f.id == *fid).map(|f| f.path.clone()).unwrap_or_default();
                match fs::read_to_string(&path) {
                    Ok(t) if *fid == "ini" => c::build_ini_doc(id, label, fid, &t),
                    Ok(t) => c::build_lua_doc(id, label, fid, &t),
                    Err(_) => c::ConfigDoc::empty(id, label, fid, "El archivo aún no existe: se crea al iniciar el servidor una vez."),
                }
            })
            .collect()
    }

    fn apply_config_changes(
        &self,
        inst: &ServerInstance,
        doc_id: &str,
        changes: &HashMap<String, serde_json::Value>,
        write: bool,
    ) -> Result<(), String> {
        let (fid, fmt) = match doc_id {
            "server" => ("ini", crate::config::Fmt::Ini),
            "world" => ("sandbox", crate::config::Fmt::Lua),
            _ => return Err(format!("Documento desconocido: {doc_id}")),
        };
        let path = self
            .config_files(inst)
            .into_iter()
            .find(|f| f.id == fid)
            .map(|f| f.path)
            .ok_or("Fichero desconocido")?;
        let text = fs::read_to_string(&path).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?;
        let out = crate::config::apply_changes(fmt, &text, changes)?;
        if !write || out == text {
            return Ok(());
        }
        let mut bak = path.clone().into_os_string();
        bak.push(".bak");
        fs::copy(&path, PathBuf::from(bak)).map_err(|e| format!("No se pudo crear la copia .bak: {e}"))?;
        let mut tmp = path.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        fs::write(&tmp, out).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    fn ports(&self, inst: &ServerInstance) -> Vec<u16> {
        let content = fs::read_to_string(Self::ini_path(inst)).unwrap_or_default();
        vec![
            Self::port_from_ini(&content, "DefaultPort", DEFAULT_PORT),
            Self::port_from_ini(&content, "UDPPort", DEFAULT_UDP),
            Self::port_from_ini(&content, "RCONPort", DEFAULT_RCON),
        ]
    }

    fn connection_info(&self, inst: &ServerInstance) -> Option<ConnectionInfo> {
        let content = fs::read_to_string(Self::ini_path(inst)).unwrap_or_default();
        Some(Self::parse_connection(&content))
    }

    fn broadcast_command(&self, message: &str) -> Option<String> {
        let clean: String = message.chars().filter(|c| *c != '"' && *c != '\n' && *c != '\r').collect();
        Some(format!("servermsg \"{clean}\""))
    }

    fn player_count_command(&self) -> Option<&'static str> {
        Some("players")
    }

    fn player_count_parser(&self) -> Option<fn(&str) -> Option<u32>> {
        Some(parse_player_count)
    }

    fn ready_line_pattern(&self) -> Option<&'static str> {
        Some("SERVER STARTED")
    }

    fn fatal_line_patterns(&self) -> Vec<&'static str> {
        vec![
            "Server Terminated.",
            "GameServer.main> Exception thrown",
            "Could not create the Java Virtual Machine",
            "Failed to allocate initial Java heap",
            "Error occurred during initialization of VM",
            "ClassNotFoundException: zombie.network.GameServer",
            "no se ha encontrado o cargado la clase principal",
            "Could not find or load main class",
            "Presione una tecla para continuar",
            "Press any key to continue",
        ]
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


/// Parámetros de Java extraídos de los ficheros oficiales (sin memoria: la ponemos nosotros).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaSpec {
    pub vm_args: Vec<String>,
    pub classpath: String,
    pub main_class: String,
}

const MAIN_CLASS: &str = "zombie.network.GameServer";

fn is_mem_arg(a: &str) -> bool {
    a.starts_with("-Xmx") || a.starts_with("-Xms")
}

pub fn default_java_spec(windows: bool) -> JavaSpec {
    JavaSpec {
        vm_args: [
            "-Djava.awt.headless=true",
            "-Dzomboid.steam=1",
            "-Dzomboid.znetlog=1",
            "-XX:+UseZGC",
            "-XX:-CreateCoredumpOnCrash",
            "-XX:-OmitStackTraceInFastThrow",
            if windows { "-Djava.library.path=natives/" } else { "-Djava.library.path=linux64/:natives/" },
        ]
        .iter()
        .map(|s| s.to_string())
        .collect(),
        classpath: if windows { "java/;java/projectzomboid.jar" } else { "java/.:java/projectzomboid.jar" }.into(),
        main_class: MAIN_CLASS.into(),
    }
}

/// Separa por espacios respetando comillas dobles (sin tratar la barra invertida como escape: son rutas de Windows).
fn split_bat_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Valor de `SET NAME=value` (admite `set "NAME=value"`); `None` si la línea no es un SET de texto.
fn parse_set_line(line: &str) -> Option<(String, String)> {
    let l = line.trim().trim_start_matches('@').trim();
    if l.len() < 4 || !l[..4].eq_ignore_ascii_case("set ") {
        return None;
    }
    let rest = l[4..].trim();
    if rest.starts_with('/') {
        return None;
    }
    let rest = match rest.strip_prefix('"') {
        Some(r) => r.rsplit_once('"').map_or(r, |(a, _)| a),
        None => rest,
    };
    let (name, value) = rest.split_once('=')?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    Some((name.to_uppercase(), value.trim().trim_matches('"').to_string()))
}

/// Expande `%VAR%` estilo cmd (sin distinguir mayúsculas). `None` si queda algo sin resolver o es un argumento posicional.
fn expand_vars(s: &str, vars: &std::collections::HashMap<String, String>, dir: &str) -> Option<String> {
    let mut s = s.to_string();
    for k in ["%~dp0", "%~DP0", "%~Dp0"] {
        s = s.replace(k, &format!("{dir}/"));
    }
    let mut out = String::new();
    let mut rest = s.as_str();
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let j = after.find('%');
        // %1..%9 y %*
        if after.starts_with('*') || after.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return None;
        }
        let j = j?;
        let name = after[..j].to_uppercase();
        if name == "CD" {
            out.push_str(dir);
        } else {
            out.push_str(vars.get(&name)?);
        }
        rest = &after[j + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Lee la línea de `java.exe` de StartServer64.bat (así seguimos los cambios de la versión oficial).
#[cfg(test)]
pub fn parse_bat(bat: &str) -> Option<JavaSpec> {
    parse_bat_in(bat, Path::new("."), &mut Vec::new())
}

/// Como `parse_bat`, expandiendo los `SET` previos, `%~dp0`/`%CD%` (= `install`) y descartando `%1`, `%*` y lo no resuelto.
pub fn parse_bat_in(bat: &str, install: &Path, warns: &mut Vec<String>) -> Option<JavaSpec> {
    let is_java_line = |l: &str| {
        let low = l.to_lowercase();
        low.contains("java.exe") && !low.starts_with("rem ") && !low.starts_with("::") && parse_set_line(l).is_none()
    };
    let lines: Vec<&str> = bat.lines().map(str::trim).collect();
    let idx = lines.iter().position(|l| is_java_line(l))?;
    let dir = install.display().to_string();
    let mut vars = std::collections::HashMap::new();
    for l in &lines[..idx] {
        if let Some((k, v)) = parse_set_line(l) {
            let v = expand_vars(&v, &vars, &dir).unwrap_or(v);
            vars.insert(k, v);
        }
    }
    let toks = split_bat_tokens(lines[idx].trim_start_matches('@'));
    let start = toks.iter().position(|t| t.to_lowercase().ends_with("java.exe"))?;
    let mut expanded: Vec<String> = Vec::new();
    for t in &toks[start + 1..] {
        if !t.contains('%') {
            expanded.push(t.clone());
            continue;
        }
        match expand_vars(t, &vars, &dir) {
            Some(v) if !v.contains('%') => expanded.push(v),
            _ => {
                if matches!(expanded.last().map(String::as_str), Some("-cp" | "-classpath" | "--class-path")) {
                    expanded.push(String::new());
                }
                if !(t.starts_with("%*") || (t.len() == 2 && t.starts_with('%'))) {
                    warns.push(format!("variable sin resolver en el script oficial, se descarta `{t}`"));
                }
            }
        }
    }
    strip_statistic(&mut expanded);
    let mut vm_args = Vec::new();
    let mut classpath = String::new();
    let mut main_class = String::new();
    let mut i = 0;
    while i < expanded.len() {
        let t = &expanded[i];
        if t == "-cp" || t == "-classpath" || t == "--class-path" {
            classpath = expanded.get(i + 1).cloned().unwrap_or_default();
            i += 2;
            continue;
        }
        if t.starts_with('-') {
            if !is_mem_arg(t) {
                vm_args.push(t.clone());
            }
            i += 1;
            continue;
        }
        main_class = t.clone();
        break;
    }
    if main_class.is_empty() {
        return None;
    }
    if classpath.is_empty() {
        warns.push("el script oficial no trae classpath utilizable; se usa el de por defecto".into());
        classpath = default_java_spec(true).classpath;
    }
    Some(JavaSpec { vm_args, classpath, main_class })
}

/// ¿El classpath apunta a algo que existe (projectzomboid.jar o la carpeta java/) dentro de la instalación?
pub fn classpath_valid(cp: &str, install: &Path, windows: bool) -> bool {
    if cp.is_empty() || cp.contains('%') {
        return false;
    }
    let sep = if windows { ';' } else { ':' };
    cp.split(sep).filter(|e| !e.is_empty()).any(|e| {
        let p = install.join(e.replace('\\', "/"));
        let lower = e.to_lowercase();
        (lower.ends_with("projectzomboid.jar") && p.is_file()) || (p.is_dir() && lower.trim_end_matches(['/', '.']).ends_with("java"))
    })
}

/// Si el classpath no es válido, lo cambia por el de por defecto (con el separador del sistema).
pub fn finalize_spec(mut spec: JavaSpec, install: &Path, windows: bool, warns: &mut Vec<String>) -> JavaSpec {
    if !classpath_valid(&spec.classpath, install, windows) {
        let def = default_java_spec(windows).classpath;
        warns.push(format!("classpath no válido (`{}`); se usa `{def}`", spec.classpath));
        spec.classpath = def;
    }
    spec
}

/// Comando efectivo en una línea, con la contraseña de administrador enmascarada.
pub fn format_command(l: &LaunchSpec) -> String {
    let mut parts = vec![l.program.clone()];
    let mut mask = false;
    for a in &l.args {
        let v = if mask { "***".to_string() } else { a.clone() };
        mask = a == "-adminpassword";
        parts.push(if v.contains(' ') { format!("\"{v}\"") } else { v });
    }
    parts.join(" ")
}

/// Lee ProjectZomboid64.json (mainClass, classpath y vmArgs).
pub fn parse_json(json: &str) -> Option<JavaSpec> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let main = v.get("mainClass")?.as_str()?.replace('/', ".");
    let cp: Vec<&str> = v.get("classpath")?.as_array()?.iter().filter_map(|x| x.as_str()).collect();
    let vm_args = v
        .get("vmArgs")
        .and_then(|a| a.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str()).filter(|a| !is_mem_arg(a)).map(str::to_string).collect())
        .unwrap_or_default();
    if main.is_empty() || cp.is_empty() {
        return None;
    }
    Some(JavaSpec { vm_args, classpath: cp.join(":"), main_class: main })
}

/// Lanzamiento directo de Java: la única memoria que se pasa es `mem_gb` (una sola `-Xmx`).
#[allow(clippy::too_many_arguments)]
pub fn build_direct(
    inst: &ServerInstance,
    install: &Path,
    windows: bool,
    spec: &JavaSpec,
    mem_gb: u32,
    ld_library_path: &str,
    ld_preload: &str,
    custom_cache_dir: bool,
) -> LaunchSpec {
    let java = install.join("jre64").join("bin").join(if windows { "java.exe" } else { "java" });
    let mut args: Vec<String> = spec.vm_args.iter().filter(|a| !is_mem_arg(a)).cloned().collect();
    args.push(format!("-Xms{}g", crate::memory::xms_gb(mem_gb)));
    args.push(format!("-Xmx{mem_gb}g"));
    // Argumentos extra: los de JVM van antes de la clase principal; la memoria no se puede cambiar desde aquí.
    let (jvm_extra, game_extra): (Vec<&String>, Vec<&String>) =
        inst.extra_args.iter().filter(|a| !is_mem_arg(a)).partition(|a| a.starts_with("-X") || a.starts_with("-D"));
    args.extend(jvm_extra.into_iter().cloned());
    args.extend(["-cp".to_string(), spec.classpath.clone(), spec.main_class.clone()]);
    args.extend(["-servername".to_string(), inst.server_name.clone(), "-adminpassword".to_string(), inst.admin_password.clone()]);
    if custom_cache_dir {
        args.push(format!("-cachedir={}", inst.data_dir.display()));
    }
    let mut game_extra: Vec<String> = game_extra.into_iter().cloned().collect();
    strip_statistic(&mut game_extra);
    args.extend(game_extra);
    let mut env = vec![];
    if !windows {
        let i = install.display();
        let mut ld = format!("{i}/linux64:{i}:{i}/jre64/lib/amd64");
        if !ld_library_path.is_empty() {
            ld.push(':');
            ld.push_str(ld_library_path);
        }
        let pre = if ld_preload.is_empty() { "libjsig.so".to_string() } else { format!("{ld_preload}:libjsig.so") };
        env.push(("LD_LIBRARY_PATH".to_string(), ld));
        env.push(("LD_PRELOAD".to_string(), pre));
    }
    LaunchSpec { program: java.display().to_string(), args, cwd: install.to_path_buf(), env, notes: vec![] }
}

#[allow(dead_code)]
fn _assert_path(_: &Path) {}

/// «Players connected (3):» → 3 (respuesta del comando `players`).
pub fn parse_player_count(line: &str) -> Option<u32> {
    let rest = &line[line.to_lowercase().find("players connected (")? + "players connected (".len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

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
            memory_gb: None,
            upnp_off: false,
            created_at: Utc::now(),
            shared: None,
        }
    }

    #[test]
    fn connection_info_reads_password_and_upnp() {
        let c = Zomboid::parse_connection("PublicName=Mi Server\nPassword=abc 123\nUPnP=false\nDefaultPort=16300\n");
        assert_eq!((c.port, c.udp_port), (16300, 16262));
        assert_eq!(c.password, "abc 123");
        assert_eq!(c.public_name, "Mi Server");
        assert_eq!(c.upnp, Some(false));
        let d = Zomboid::parse_connection("# vacío\nPassword=\nUPnP=TRUE\n");
        assert_eq!(d.password, "");
        assert_eq!(d.upnp, Some(true));
        assert_eq!(Zomboid::parse_connection("").upnp, None);
        assert_eq!(Zomboid::parse_connection("").port, 16261);
        // UPnP está entre los ajustes comunes
        assert!(Zomboid.common_settings().iter().any(|s| s.key == "UPnP"));
    }


    const BAT: &str = "@setlocal enableextensions\r\n@cd /d \"%~dp0\"\r\nREM java.exe comment\r\n\".\\jre64\\bin\\java.exe\" -Djava.awt.headless=true -Dzomboid.steam=1 -XX:+UseZGC -Xms16g -Xmx16g -Djava.library.path=natives/ -cp java/;java/projectzomboid.jar zombie.network.GameServer %*\r\nPAUSE\r\n";
    const JSON: &str = r#"{"mainClass":"zombie/network/GameServer","classpath":["java/.","java/projectzomboid.jar"],"vmArgs":["-Djava.awt.headless=true","-Xms8g","-Xmx8g","-Djava.library.path=linux64/:natives/","-XX:+UseZGC"]}"#;

    #[test]
    fn parses_bat_and_json() {
        let b = parse_bat(BAT).unwrap();
        assert_eq!(b.main_class, "zombie.network.GameServer");
        assert_eq!(b.classpath, "java/;java/projectzomboid.jar");
        assert_eq!(b.vm_args, ["-Djava.awt.headless=true", "-Dzomboid.steam=1", "-XX:+UseZGC", "-Djava.library.path=natives/"]);
        let j = parse_json(JSON).unwrap();
        assert_eq!(j.main_class, "zombie.network.GameServer");
        assert_eq!(j.classpath, "java/.:java/projectzomboid.jar");
        assert_eq!(j.vm_args, ["-Djava.awt.headless=true", "-Djava.library.path=linux64/:natives/", "-XX:+UseZGC"]);
        assert!(parse_bat("echo hola").is_none());
        assert!(parse_json("{}").is_none());
    }

    fn count(args: &[String], p: &str) -> usize {
        args.iter().filter(|a| a.starts_with(p)).count()
    }

    #[test]
    fn direct_launch_has_exactly_one_xmx_in_both_layouts() {
        let t = tempfile::tempdir().unwrap();
        let mut i = inst(t.path(), "srv");
        i.extra_args = vec!["-Xmx99g".into(), "-Xms99g".into(), "-Dfoo=1".into(), "-debug".into()];
        for (windows, spec) in [(true, parse_bat(BAT).unwrap()), (false, parse_json(JSON).unwrap())] {
            let l = build_direct(&i, Path::new("/inst"), windows, &spec, 6, "/usr/lib", "", true);
            assert_eq!(count(&l.args, "-Xmx"), 1, "{:?}", l.args);
            assert_eq!(count(&l.args, "-Xms"), 1);
            assert!(l.args.contains(&"-Xmx6g".to_string()) && l.args.contains(&"-Xms2g".to_string()));
            assert!(!l.args.iter().any(|a| a.contains("16g") || a.contains("8g") || a.contains("99g")));
            // orden: JVM, -cp, clase, argumentos del juego
            let main = l.args.iter().position(|a| a == "zombie.network.GameServer").unwrap();
            assert!(l.args.iter().position(|a| a == "-Dfoo=1").unwrap() < main);
            assert!(l.args.iter().position(|a| a == "-debug").unwrap() > main);
            assert!(l.args.windows(2).any(|w| w == ["-servername", "srv"]));
            assert!(!l.args.contains(&"-statistic".to_string()));
            assert!(l.args.iter().any(|a| a.starts_with("-cachedir=")));
            assert!(l.program.ends_with(if windows { "java.exe" } else { "java" }));
            assert_eq!(l.env.is_empty(), windows);
        }
        // memoria pequeña: -Xms no supera -Xmx
        let l = build_direct(&i, Path::new("/inst"), false, &default_java_spec(false), 1, "", "", false);
        assert!(l.args.contains(&"-Xms1g".to_string()) && l.args.contains(&"-Xmx1g".to_string()));
        let ld = l.env.iter().find(|e| e.0 == "LD_LIBRARY_PATH").unwrap();
        assert_eq!(ld.1, "/inst/linux64:/inst:/inst/jre64/lib/amd64");
        assert_eq!(l.env.iter().find(|e| e.0 == "LD_PRELOAD").unwrap().1, "libjsig.so");
    }


    const BAT_REAL: &str = "@setlocal enableextensions\r\n@cd /d \"%~dp0\"\r\nSET PZ_CLASSPATH=java/;java/projectzomboid.jar\r\n\".\\jre64\\bin\\java.exe\" -Djava.awt.headless=true -Dzomboid.steam=1 -Dzomboid.znetlog=1 -XX:+UseZGC -XX:-CreateCoredumpOnCrash -XX:-OmitStackTraceInFastThrow -Xms16g -Xmx16g -Djava.library.path=natives/ -cp %PZ_CLASSPATH% zombie.network.GameServer -statistic 0 %1 %2 %3\r\nPAUSE\r\n";

    fn install_with_jar() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("java")).unwrap();
        fs::write(t.path().join("java/projectzomboid.jar"), "x").unwrap();
        t
    }

    fn cp_of(l: &LaunchSpec) -> String {
        let i = l.args.iter().position(|a| a == "-cp").unwrap();
        l.args[i + 1].clone()
    }

    #[test]
    fn bat_set_expands_classpath_and_drops_positionals() {
        let mut w = vec![];
        let s = parse_bat_in(BAT_REAL, Path::new("/inst"), &mut w).unwrap();
        assert_eq!(s.classpath, "java/;java/projectzomboid.jar");
        assert_eq!(s.main_class, "zombie.network.GameServer");
        assert!(s.vm_args.contains(&"-Dzomboid.znetlog=1".to_string()));
        assert!(!s.vm_args.iter().any(|a| a.contains('%')));
        let t = install_with_jar();
        let l = build_direct(&inst(t.path(), "srv"), t.path(), true, &finalize_spec(s, t.path(), true, &mut w), 4, "", "", false);
        assert_eq!(cp_of(&l), "java/;java/projectzomboid.jar");
        assert_eq!(count(&l.args, "-Xmx"), 1);
        assert!(!l.args.iter().any(|a| a.contains('%')));
        assert!(!l.args.contains(&"-statistic".to_string()));
    }

    #[test]
    fn bat_quoted_set_and_case_insensitive() {
        let bat = "set \"PZ_CLASSPATH=java/;java/projectzomboid.jar\"\r\n\".\\jre64\\bin\\java.exe\" -Xmx1g -cp %pz_classpath% zombie.network.GameServer %*\r\n";
        let s = parse_bat(bat).unwrap();
        assert_eq!(s.classpath, "java/;java/projectzomboid.jar");
        let bat2 = "@SET  \"PZ_CLASSPATH=a/;b.jar\" \r\njava.exe -cp %PZ_CLASSPATH% x.Main\r\n";
        assert_eq!(parse_bat(bat2).unwrap().classpath, "a/;b.jar");
    }

    #[test]
    fn bat_without_set_falls_back_to_default_classpath() {
        let t = install_with_jar();
        let bat = "\"jre64\\bin\\java.exe\" -Xmx1g -cp %PZ_CLASSPATH% zombie.network.GameServer\r\n";
        let mut w = vec![];
        let s = parse_bat_in(bat, t.path(), &mut w).unwrap();
        assert!(w.iter().any(|x| x.contains("%PZ_CLASSPATH%")));
        let s = finalize_spec(s, t.path(), true, &mut w);
        assert_eq!(s.classpath, "java/;java/projectzomboid.jar");
        let l = build_direct(&inst(t.path(), "srv"), t.path(), true, &s, 4, "", "", false);
        assert_eq!(cp_of(&l), "java/;java/projectzomboid.jar");
        assert_eq!(count(&l.args, "-Xmx"), 1);
    }

    #[test]
    fn unresolved_vars_dropped() {
        let bat = "java.exe -Dx=%FOO% -Dy=1 -cp java/;java/projectzomboid.jar zombie.network.GameServer %1 %9 %*\r\n";
        let mut w = vec![];
        let s = parse_bat_in(bat, Path::new("/i"), &mut w).unwrap();
        assert_eq!(s.vm_args, ["-Dy=1"]);
        assert_eq!(w.len(), 1);
        let bat = "java.exe -Dd=%~dp0lib -Dc=%CD% -cp a zombie.network.GameServer\r\n";
        let s = parse_bat_in(bat, Path::new("/i"), &mut vec![]).unwrap();
        assert_eq!(s.vm_args, ["-Dd=/i/lib", "-Dc=/i"]);
    }

    #[test]
    fn classpath_validation_against_install() {
        let t = tempfile::tempdir().unwrap();
        assert!(!classpath_valid("java/;java/projectzomboid.jar", t.path(), true));
        let ok = install_with_jar();
        assert!(classpath_valid("java/;java/projectzomboid.jar", ok.path(), true));
        assert!(classpath_valid("java/.:java/projectzomboid.jar", ok.path(), false));
        assert!(!classpath_valid("%PZ_CLASSPATH%", ok.path(), true));
        // sin jar ni carpeta: se sustituye por el de por defecto, con el separador de cada SO
        let mut w = vec![];
        let sp = JavaSpec { vm_args: vec![], classpath: "x/;y.jar".into(), main_class: MAIN_CLASS.into() };
        assert_eq!(finalize_spec(sp.clone(), t.path(), true, &mut w).classpath, "java/;java/projectzomboid.jar");
        assert_eq!(finalize_spec(sp, t.path(), false, &mut w).classpath, "java/.:java/projectzomboid.jar");
        // Linux: ProjectZomboid64.json válido se conserva
        let j = parse_json(JSON).unwrap();
        assert_eq!(finalize_spec(j, ok.path(), false, &mut vec![]).classpath, "java/.:java/projectzomboid.jar");
    }

    #[test]
    fn launch_resolved_after_install_and_fails_without_java() {
        let t = tempfile::tempdir().unwrap();
        let ins = Installation {
            id: "i".into(),
            provider: "zomboid".into(),
            app_id: 380870,
            branch: "public".into(),
            path: t.path().to_path_buf(),
            buildid: None,
            managed: true,
        };
        let i = inst(t.path(), "srv");
        // Antes de actualizar no hay Java: error claro, sin caer al script oficial.
        let e = Zomboid.build_launch(&i, &ins).unwrap_err();
        assert!(e.contains("No se encontró Java"), "{e}");
        // Tras "instalar", la misma llamada ya lo resuelve.
        let j = java_path(t.path());
        fs::create_dir_all(j.parent().unwrap()).unwrap();
        fs::write(&j, "x").unwrap();
        let l = Zomboid.build_launch(&i, &ins).unwrap();
        assert_eq!(l.program, j.display().to_string());
        assert!(!l.args.contains(&"-statistic".to_string()));
        assert!(l.args.windows(2).any(|w| w == ["-adminpassword", "pw"]));
        assert!(!l.notes.iter().any(|n| n.contains("script oficial)")));
    }

    #[test]
    fn statistic_is_stripped() {
        let mut v: Vec<String> = ["-a", "-statistic", "0", "-b"].iter().map(|s| s.to_string()).collect();
        strip_statistic(&mut v);
        assert_eq!(v, ["-a", "-b"]);
        let bat = "java.exe -cp java/;java/projectzomboid.jar zombie.network.GameServer -statistic 0 %1\r\n";
        assert!(parse_bat(bat).unwrap().vm_args.iter().all(|a| a != "-statistic"));
        let mut i = inst(Path::new("/d"), "srv");
        i.extra_args = vec!["-statistic".into(), "5".into()];
        let l = build_direct(&i, Path::new("/inst"), true, &default_java_spec(true), 4, "", "", false);
        assert!(!l.args.contains(&"-statistic".to_string()) && !l.args.contains(&"5".to_string()));
    }

    #[test]
    fn command_masks_admin_password() {
        let t = tempfile::tempdir().unwrap();
        let mut i = inst(t.path(), "srv");
        i.admin_password = "secreto 1".into();
        let l = build_direct(&i, Path::new("/inst"), true, &default_java_spec(true), 4, "", "", false);
        let c = format_command(&l);
        assert!(c.contains("-adminpassword ***") && !c.contains("secreto"), "{c}");
        assert!(c.contains("-cp java/;java/projectzomboid.jar"));
    }

    #[test]
    fn player_count_parsing() {
        assert_eq!(parse_player_count("Players connected (3): "), Some(3));
        assert_eq!(parse_player_count("[22-12-26 10:00:00.000] Players connected (0):"), Some(0));
        assert_eq!(parse_player_count("-Fernando"), None);
        assert_eq!(parse_player_count("Players connected ()"), None);
    }

    #[test]
    fn class_not_found_is_fatal() {
        let p: Vec<String> = Zomboid.fatal_line_patterns().iter().map(|s| s.to_string()).collect();
        for l in [
            "Causado por: java.lang.ClassNotFoundException: zombie.network.GameServer",
            "Error: no se ha encontrado o cargado la clase principal zombie.network.GameServer",
            "Error: Could not find or load main class zombie.network.GameServer",
        ] {
            assert!(crate::process::matches_fatal(l, &p), "{l}");
            assert!(crate::process::fatal_reason(l, 8).contains("Reparar instalación"));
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

    #[test]
    fn tunnel_ports_are_written_to_the_ini() {
        let t = tempfile::tempdir().unwrap();
        let i = inst(t.path(), "s");
        let z = Zomboid;
        z.create_data(&i, &z.allocate_ports(&HashSet::new())).unwrap();
        let m = HashMap::from([("DefaultPort".to_string(), "10233".to_string()), ("UDPPort".to_string(), "10234".to_string())]);
        write_settings(&z, &i, &m).unwrap();
        let c = z.connection_info(&i).unwrap();
        assert_eq!((c.port, c.udp_port), (10233, 10234));
    }
}
