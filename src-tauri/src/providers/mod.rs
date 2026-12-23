pub mod bedrock;
pub mod common;
pub mod ini;
pub mod kv;
pub mod minecraft;
pub mod palworld;
pub mod satisfactory;
pub mod sevendays;
pub mod terraria;
pub mod valheim;
pub mod zomboid;

use crate::models::{Installation, ServerInstance};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchInfo {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    /// Líneas informativas que se escriben en la consola antes de arrancar.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub enum ConfigKind {
    Ini,
    Lua,
    Text,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFile {
    pub id: String,
    pub label: String,
    pub path: PathBuf,
    pub kind: ConfigKind,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
#[allow(dead_code)]
pub enum SettingKind {
    Text,
    Number,
    Bool,
    Password,
    Select { options: Vec<SelectOption> },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingDef {
    pub key: String,
    pub label: String,
    pub kind: SettingKind,
    pub file_id: String,
    pub help: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PortAssign {
    pub key: String,
    pub port: u16,
}

/// Datos de conexión de un servidor, leídos de su configuración.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionInfo {
    pub port: u16,
    pub udp_port: u16,
    pub password: String,
    pub public_name: String,
    /// `None` si la configuración no lo dice (se usa el valor por defecto del juego).
    pub upnp: Option<bool>,
}

/// Protocolo de red de los puertos del juego (para el firewall).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Protocol {
    Udp,
    Tcp,
}

/// Túnel de playit: protocolo y cuántos puertos consecutivos usa el juego.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TunnelSpec {
    pub proto: Protocol,
    pub count: u16,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::Udp => "udp",
            Protocol::Tcp => "tcp",
        }
    }
}

pub trait GameProvider: Send + Sync {
    fn id(&self) -> &'static str;
    /// Nombre de la carpeta de datos de una instancia nueva (`instances/<id>/<nombre>`).
    fn data_dir_name(&self) -> &'static str {
        "Zomboid"
    }
    /// Protocolo de los puertos que abre el servidor.
    fn protocol(&self) -> Protocol {
        Protocol::Udp
    }
    /// ¿El servidor es de Java con memoria configurable (-Xmx)?
    fn uses_memory(&self) -> bool {
        true
    }
    /// Forma del túnel de playit.gg que necesita el juego (`None` = no admite túnel).
    fn tunnel_spec(&self) -> Option<TunnelSpec> {
        None
    }
    /// ¿Puede usar el túnel de playit.gg?
    fn supports_tunnel(&self) -> bool {
        self.tunnel_spec().is_some()
    }
    /// Ajustes del servidor que deben valer el puerto público `port` del túnel (`clave -> valor`).
    fn tunnel_port_values(&self, _port: u16) -> HashMap<String, String> {
        HashMap::new()
    }
    /// ¿Tiene contraseña de administrador (la que se pasa al arrancar)?
    fn uses_admin_password(&self) -> bool {
        true
    }
    /// ¿Hay que aceptar un EULA al crear el servidor?
    fn needs_eula(&self) -> bool {
        false
    }
    /// Rama que se usa si no se elige ninguna.
    fn default_branch(&self) -> &'static str {
        "public"
    }
    /// Frase para la tarjeta «Cómo unirse» (cómo entra el jugador).
    fn join_hint(&self) -> &'static str {
        ""
    }
    fn display_name(&self) -> &'static str;
    fn steam_app_id(&self) -> Option<u32>;
    fn known_branches(&self) -> Vec<BranchInfo>;
    /// Programa que lanza el servidor (para reglas de firewall), exista ya o no.
    fn program_path(&self, install: &Installation) -> String;
    /// Resuelve el lanzamiento con lo que hay en disco AHORA (llamar tras actualizar, nunca antes).
    fn build_launch(&self, inst: &ServerInstance, install: &Installation) -> Result<LaunchSpec, String>;
    /// Comandos escritos en stdin para una parada limpia (en orden).
    fn graceful_stop_commands(&self) -> Vec<String>;
    /// Fichero de log del juego que se sigue si el servidor se recupera sin stdin.
    fn console_log_path(&self, _inst: &ServerInstance) -> Option<PathBuf> {
        None
    }
    fn config_files(&self, inst: &ServerInstance) -> Vec<ConfigFile>;
    fn common_settings(&self) -> Vec<SettingDef>;
    /// Esquema del editor visual (generado a partir de los propios ficheros de configuración).
    fn config_schema(&self, _inst: &ServerInstance) -> Vec<crate::config::ConfigDoc> {
        Vec::new()
    }
    /// Valida y (si `write`) aplica cambios `ruta -> valor` al documento `doc_id`.
    fn apply_config_changes(
        &self,
        _inst: &ServerInstance,
        _doc_id: &str,
        _changes: &HashMap<String, serde_json::Value>,
        _write: bool,
    ) -> Result<(), String> {
        Err("Este juego no admite el editor visual".into())
    }
    /// Puertos que usa la instancia (según su configuración o los valores por defecto).
    fn ports(&self, inst: &ServerInstance) -> Vec<u16>;
    /// Datos para que otros jugadores se conecten (no todos los juegos los tienen).
    fn connection_info(&self, _inst: &ServerInstance) -> Option<ConnectionInfo> {
        None
    }
    /// Consola remota (RCON, telnet o señal) para los juegos que no leen comandos por stdin.
    fn remote_console(&self, _inst: &ServerInstance) -> Option<crate::remote_console::Remote> {
        None
    }
    /// Puertos de red además de `port`/`udp_port` de `connection_info` (para firewall y router).
    fn extra_ports(&self, _inst: &ServerInstance) -> Vec<(u16, Protocol)> {
        Vec::new()
    }
    /// Comando de consola que lista a los jugadores conectados (para el apagado por inactividad).
    fn player_count_command(&self) -> Option<&'static str> {
        None
    }
    /// Extrae el número de jugadores de una línea de la respuesta de `player_count_command`.
    fn player_count_parser(&self) -> Option<fn(&str) -> Option<u32>> {
        None
    }
    /// Comando de consola que envía un mensaje a todos los jugadores.
    fn broadcast_command(&self, _message: &str) -> Option<String> {
        None
    }
    /// Subcadena de una línea de log que indica "servidor listo".
    fn ready_line_pattern(&self) -> Option<&'static str>;
    /// Subcadenas de líneas de log que indican un fallo fatal (el proceso puede quedar colgado).
    fn fatal_line_patterns(&self) -> Vec<&'static str> {
        Vec::new()
    }
    /// Elige puertos libres (ninguno en `used`).
    fn allocate_ports(&self, used: &HashSet<u16>) -> Vec<PortAssign>;
    fn apply_ports(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String>;
    /// Datos iniciales de una instancia nueva (no clon).
    fn create_data(&self, inst: &ServerInstance, ports: &[PortAssign]) -> Result<(), String>;
    /// Copia los datos de `src` a `dst` (cuyo server_name es `new_name`).
    fn clone_data(
        &self,
        src: &ServerInstance,
        dst: &ServerInstance,
        new_name: &str,
    ) -> Result<(), String>;
    /// Datos que se pueden borrar sin riesgo al eliminar (nombre de ficheros/carpetas).
    fn default_data_dir(&self) -> PathBuf;
}

pub struct Registry {
    providers: Vec<Box<dyn GameProvider>>,
}

impl Registry {
    pub fn new() -> Self {
        Registry {
            providers: vec![
                Box::new(zomboid::Zomboid),
                Box::new(minecraft::Minecraft),
                Box::new(bedrock::Bedrock),
                Box::new(terraria::Terraria),
                Box::new(valheim::Valheim),
                Box::new(palworld::Palworld),
                Box::new(satisfactory::Satisfactory),
                Box::new(sevendays::SevenDays),
            ],
        }
    }
    pub fn get(&self, id: &str) -> Result<&dyn GameProvider, String> {
        self.providers
            .iter()
            .find(|p| p.id() == id)
            .map(|b| b.as_ref())
            .ok_or_else(|| format!("Juego no soportado: {id}"))
    }
    pub fn all(&self) -> impl Iterator<Item = &dyn GameProvider> {
        self.providers.iter().map(|b| b.as_ref())
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

/// Lee los valores de los ajustes comunes (cadena vacía si no existen).
pub fn read_settings(
    p: &dyn GameProvider,
    inst: &ServerInstance,
) -> HashMap<String, String> {
    let files = p.config_files(inst);
    let mut cache: HashMap<String, String> = HashMap::new();
    let mut out = HashMap::new();
    for s in p.common_settings() {
        let content = cache.entry(s.file_id.clone()).or_insert_with(|| {
            files
                .iter()
                .find(|f| f.id == s.file_id)
                .and_then(|f| std::fs::read_to_string(&f.path).ok())
                .unwrap_or_default()
        });
        out.insert(s.key.clone(), ini::get(content, &s.key).unwrap_or_default());
    }
    out
}

/// Escribe los ajustes indicados (solo claves conocidas) conservando el resto del fichero.
pub fn write_settings(
    p: &dyn GameProvider,
    inst: &ServerInstance,
    values: &HashMap<String, String>,
) -> Result<(), String> {
    let files = p.config_files(inst);
    let defs = p.common_settings();
    let mut by_file: HashMap<String, Vec<(&str, &str)>> = HashMap::new();
    for (k, v) in values {
        let def = defs
            .iter()
            .find(|d| &d.key == k)
            .ok_or_else(|| format!("Ajuste desconocido: {k}"))?;
        if v.contains('\n') || v.contains('\r') {
            return Err(format!("El valor de {k} no puede tener saltos de línea"));
        }
        by_file
            .entry(def.file_id.clone())
            .or_default()
            .push((k.as_str(), v.as_str()));
    }
    for (fid, kvs) in by_file {
        let f = files
            .iter()
            .find(|f| f.id == fid)
            .ok_or_else(|| format!("Fichero de configuración desconocido: {fid}"))?;
        let mut content = std::fs::read_to_string(&f.path).unwrap_or_default();
        for (k, v) in kvs {
            content = ini::set(&content, k, v);
        }
        if let Some(parent) = f.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&f.path, content).map_err(|e| format!("{}: {e}", f.path.display()))?;
    }
    Ok(())
}
