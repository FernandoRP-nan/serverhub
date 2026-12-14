//! Modo amigos: un mundo compartido entre varios PCs con traspaso de anfitrión,
//! sincronizado con un Syncthing embebido (sidecar oculto).

pub mod api;
pub mod eval;
#[cfg(test)]
mod integration;
pub mod invite;
pub mod lock;
pub mod manager;
pub mod ops;
pub mod proc;

pub use manager::SyncManager;

use crate::commands::{self, AppState, InstanceInfo};
use manager::Snapshot;
use tauri::State;

type Res<T> = Result<T, String>;

fn cloud_mode(s: &AppState, id: &str) -> bool {
    s.store.read(|c| c.instance(id).map(crate::cloud::manager::is_cloud).unwrap_or(false))
}

#[tauri::command]
pub fn sharing_status(s: State<'_, AppState>) -> Snapshot {
    s.sync.snapshot()
}

#[tauri::command]
pub async fn sharing_refresh(s: State<'_, AppState>) -> Res<Snapshot> {
    Ok(s.sync.refresh().await)
}

#[tauri::command]
pub async fn set_device_name(s: State<'_, AppState>, name: String) -> Res<()> {
    s.sync.set_device_name(&name).await
}

#[tauri::command]
pub async fn share_instance(s: State<'_, AppState>, id: String) -> Res<InstanceInfo> {
    let new_id = s.sync.share_instance(&id).await?;
    commands::get_instance(s, new_id)
}

#[tauri::command]
pub async fn create_invite(s: State<'_, AppState>, id: String) -> Res<String> {
    if cloud_mode(&s, &id) {
        return s.cloud.create_invite(&id);
    }
    s.sync.create_invite(&id).await
}

#[tauri::command]
pub async fn join_group(s: State<'_, AppState>, code: String) -> Res<InstanceInfo> {
    let id = match invite::AnyInvite::decode(&code)? {
        invite::AnyInvite::V2(inv) => s.cloud.join(&inv).await?,
        invite::AnyInvite::V1(_) => s.sync.join(&code).await?,
    };
    commands::get_instance(s, id)
}

#[tauri::command]
pub async fn leave_group(s: State<'_, AppState>, id: String) -> Res<()> {
    if cloud_mode(&s, &id) {
        return s.cloud.leave(&id).await;
    }
    s.sync.leave(&id).await
}

#[tauri::command]
pub async fn accept_peer(s: State<'_, AppState>, instance_id: String, device_id: String) -> Res<()> {
    s.sync.accept_peer(&instance_id, &device_id).await
}

#[tauri::command]
pub async fn reject_peer(s: State<'_, AppState>, device_id: String) -> Res<()> {
    s.sync.reject_peer(&device_id).await
}

/// IP pública (solo cuando el usuario lo pide).
#[tauri::command]
pub async fn get_public_ip() -> Res<String> {
    let c = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .map_err(|e| e.to_string())?;
    let t = c
        .get("http://api.ipify.org")
        .send()
        .await
        .map_err(|e| format!("No se pudo consultar la IP: {e}"))?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    let t = t.trim().to_string();
    if t.parse::<std::net::IpAddr>().is_err() {
        return Err("Respuesta inesperada al consultar la IP".into());
    }
    Ok(t)
}
