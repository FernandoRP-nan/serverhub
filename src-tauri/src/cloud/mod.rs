//! "Nube del grupo": el mundo compartido vive en un bucket S3 (Cloudflare R2, Backblaze B2…).

pub mod engine;
pub mod index;
pub mod lock;
pub mod manager;
pub mod presence;
pub mod probe;
pub mod repo;
pub mod s3;

#[cfg(test)]
mod integration;
#[cfg(test)]
mod tests;

pub use manager::CloudManager;

use crate::commands::{self, AppState, InstanceInfo};
use manager::{CloudStatus, VersionInfo};
use probe::TestReport;
use s3::CloudInput;
use tauri::State;

type Res<T> = Result<T, String>;

#[tauri::command]
pub fn cloud_status(s: State<'_, AppState>) -> Vec<CloudStatus> {
    s.cloud.statuses()
}

#[tauri::command]
pub async fn cloud_refresh(s: State<'_, AppState>, id: Option<String>) -> Res<Vec<CloudStatus>> {
    Ok(s.cloud.refresh(id).await)
}

/// «Comprobar ahora»: mira la nube y descarga la última versión si procede. Devuelve la versión descargada.
#[tauri::command]
pub async fn cloud_check_now(s: State<'_, AppState>, id: String) -> Res<Option<u64>> {
    s.cloud.sync_latest(&id, true).await
}

#[tauri::command]
pub fn cloud_set_auto_pull(s: State<'_, AppState>, id: String, enabled: bool) -> Res<()> {
    s.cloud.set_auto_pull(&id, enabled)
}

#[tauri::command]
pub async fn cloud_test(s: State<'_, AppState>, input: CloudInput) -> Res<TestReport> {
    s.cloud.test(&input).await
}

#[tauri::command]
pub async fn share_instance_cloud(s: State<'_, AppState>, id: String, input: CloudInput) -> Res<InstanceInfo> {
    let new_id = s.cloud.share(&id, &input).await?;
    commands::get_instance(s, new_id)
}

#[tauri::command]
pub async fn cloud_convert(s: State<'_, AppState>, id: String, input: CloudInput) -> Res<InstanceInfo> {
    s.cloud.convert(&id, &input).await?;
    commands::get_instance(s, id)
}

#[tauri::command]
pub async fn cloud_save_config(s: State<'_, AppState>, id: String, input: CloudInput) -> Res<()> {
    s.cloud.save_config(&id, &input).await
}

#[tauri::command]
pub async fn cloud_upload_world(s: State<'_, AppState>, id: String) -> Res<()> {
    s.cloud.upload_world(&id).await
}

#[tauri::command]
pub async fn cloud_retry_push(s: State<'_, AppState>, id: String) -> Res<()> {
    s.cloud.retry_push(&id).await
}

#[tauri::command]
pub async fn cloud_list_versions(s: State<'_, AppState>, id: String) -> Res<Vec<VersionInfo>> {
    s.cloud.list_versions(&id).await
}

#[tauri::command]
pub async fn cloud_restore(s: State<'_, AppState>, id: String, generation: u64) -> Res<()> {
    s.cloud.restore(&id, generation).await
}

#[tauri::command]
pub async fn cloud_refresh_members(s: State<'_, AppState>, id: String) -> Res<Vec<CloudStatus>> {
    s.cloud.refresh_members_ui(&id).await?;
    Ok(s.cloud.statuses())
}

#[tauri::command]
pub async fn cloud_force_release(s: State<'_, AppState>, id: String) -> Res<()> {
    s.cloud.force_release(&id).await
}

#[tauri::command]
pub async fn cloud_remove_member(s: State<'_, AppState>, id: String, device_id: String) -> Res<()> {
    s.cloud.remove_member(&id, &device_id).await
}
