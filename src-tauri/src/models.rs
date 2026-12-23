use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installation {
    pub id: String,
    pub provider: String,
    pub app_id: u32,
    pub branch: String,
    pub path: PathBuf,
    /// buildid cacheado (último conocido).
    pub buildid: Option<String>,
    /// true si ServerHub creó/gestiona el directorio (se puede borrar).
    pub managed: bool,
}

impl Installation {
    /// Las instalaciones de Steam llevan el id de la app; el resto (Minecraft, Terraria) usa 0.
    pub fn is_steam(&self) -> bool {
        self.app_id != 0
    }

    /// ¿Está el servidor descargado por completo?
    pub fn is_installed(&self) -> bool {
        if self.is_steam() {
            crate::steam::read_manifest(&self.path, self.app_id).is_some()
        } else {
            crate::installer::installed_version(&self.path).is_some()
        }
    }

    /// Versión instalada (build de Steam o versión del juego).
    pub fn installed_build(&self) -> Option<String> {
        if self.is_steam() {
            crate::steam::read_manifest(&self.path, self.app_id).and_then(|m| m.buildid)
        } else {
            crate::installer::installed_version(&self.path)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInstance {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub installation_id: String,
    pub server_name: String,
    pub data_dir: PathBuf,
    pub admin_password: String,
    pub auto_update_on_start: bool,
    #[serde(default)]
    pub extra_args: Vec<String>,
    /// Memoria del servidor en GB solo para este PC (`None` = automática). No se sincroniza.
    #[serde(default)]
    pub memory_gb: Option<u32>,
    /// ServerHub no abre los puertos por UPnP (solo juegos distintos de Project Zomboid, que lo hace él mismo).
    #[serde(default)]
    pub upnp_off: bool,
    pub created_at: DateTime<Utc>,
    /// Presente si el servidor se comparte con amigos (carpeta de Syncthing).
    #[serde(default)]
    pub shared: Option<SharedInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SharedRole {
    Owner,
    Member,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Peer {
    pub device_id: String,
    pub name: String,
}

/// Cómo se sincroniza un grupo compartido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncMode {
    /// Cubo S3 (Cloudflare R2, Backblaze B2…) como fuente de verdad.
    Cloud,
    /// Syncthing embebido (modo original).
    #[default]
    Syncthing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedInfo {
    pub group_id: String,
    pub folder_id: String,
    pub role: SharedRole,
    #[serde(default)]
    pub peers: Vec<Peer>,
    #[serde(default)]
    pub sync_mode: SyncMode,
    /// Nube: descargar solas las versiones nuevas cuando el servidor está parado.
    #[serde(default = "yes")]
    pub auto_pull: bool,
}

fn yes() -> bool {
    true
}

/// Ajustes del Syncthing embebido.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSettings {
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub gui_port: Option<u16>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub installations: Vec<Installation>,
    #[serde(default)]
    pub instances: Vec<ServerInstance>,
    /// Ya se intentó la importación automática de "Servidor 1".
    #[serde(default)]
    pub import_attempted: bool,
    /// Nombre con el que te ven tus amigos ("Tu nombre").
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub sync: SyncSettings,
    /// Identificador aleatorio de esta instalación (bloqueo en la nube).
    #[serde(default)]
    pub device_id: Option<String>,
    /// Credenciales de la nube por grupo (`group_id`). Nunca se envían a la interfaz.
    #[serde(default)]
    pub cloud: std::collections::HashMap<String, crate::cloud::s3::CloudConfig>,
    /// Túnel de playit.gg por grupo (`group_id`). Contiene el secreto del agente; nunca se envía a la interfaz.
    #[serde(default)]
    pub tunnels: std::collections::HashMap<String, crate::tunnel::TunnelConf>,
    /// Reglas de apagado por servidor (`instance id`). Solo de esta PC.
    #[serde(default)]
    pub shutdown: std::collections::HashMap<String, crate::autoshutdown::ShutdownPolicy>,
    /// Cuántos registros de sesión se conservan por servidor (None = valor por defecto).
    #[serde(default)]
    pub session_logs_keep: Option<u32>,
    /// Aviso en Discord por servidor (`instance id`). Contiene el webhook; nunca se envía completo a la interfaz.
    #[serde(default)]
    pub discord: std::collections::HashMap<String, crate::discord::DiscordConf>,
}

impl Config {
    pub fn instance(&self, id: &str) -> Result<&ServerInstance, String> {
        self.instances
            .iter()
            .find(|i| i.id == id)
            .ok_or_else(|| format!("Servidor no encontrado: {id}"))
    }
    pub fn installation(&self, id: &str) -> Result<&Installation, String> {
        self.installations
            .iter()
            .find(|i| i.id == id)
            .ok_or_else(|| format!("Instalación no encontrada: {id}"))
    }
}
