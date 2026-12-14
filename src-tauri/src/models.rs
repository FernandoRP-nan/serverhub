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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedInfo {
    pub group_id: String,
    pub folder_id: String,
    pub role: SharedRole,
    #[serde(default)]
    pub peers: Vec<Peer>,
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
