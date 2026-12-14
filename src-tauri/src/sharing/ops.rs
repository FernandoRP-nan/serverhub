//! Operaciones de alto nivel sobre Syncthing (independientes de Tauri, para poder probarlas).

use super::api::SyncClient;
use super::invite::Invite;
use super::lock;
use serde_json::{json, Value};
use std::path::Path;

async fn device_template(c: &SyncClient, id: &str, name: &str, introducer: bool) -> Result<Value, String> {
    let mut d = c.get("/rest/config/defaults/device").await?;
    d["deviceID"] = json!(id);
    d["name"] = json!(name);
    d["introducer"] = json!(introducer);
    d["autoAcceptFolders"] = json!(false);
    Ok(d)
}

async fn folder_template(c: &SyncClient, id: &str, label: &str, path: &Path, device_ids: &[&str]) -> Result<Value, String> {
    let mut f = c.get("/rest/config/defaults/folder").await?;
    f["id"] = json!(id);
    f["label"] = json!(label);
    f["path"] = json!(path.to_string_lossy());
    f["type"] = json!("sendreceive");
    f["fsWatcherEnabled"] = json!(true);
    f["fsWatcherDelayS"] = json!(5);
    f["rescanIntervalS"] = json!(1800);
    f["versioning"] = json!({
        "type": "simple",
        "params": { "keep": "5" },
        "cleanupIntervalS": 3600,
        "fsPath": "",
        "fsType": "basic"
    });
    f["devices"] = json!(device_ids.iter().map(|d| json!({"deviceID": d, "introducedBy": "", "encryptionPassword": ""})).collect::<Vec<_>>());
    Ok(f)
}

/// Prepara el directorio (marcas de ServerHub y .stignore) antes de dárselo a Syncthing.
pub fn prepare_dir(path: &Path, server_name: &str) -> Result<(), String> {
    std::fs::create_dir_all(lock::meta_dir(path)).map_err(|e| e.to_string())?;
    std::fs::write(path.join(".stignore"), lock::stignore(server_name)).map_err(|e| e.to_string())?;
    if !lock::meta_dir(path).join("state.json").exists() {
        lock::write_state(path, &lock::SyncState::default())?;
    }
    Ok(())
}

/// Dueño: registra la carpeta (solo con nuestro dispositivo; los amigos se añaden al aceptarlos).
pub async fn add_owner_folder(c: &SyncClient, folder_id: &str, label: &str, path: &Path, my_id: &str) -> Result<(), String> {
    let f = folder_template(c, folder_id, label, path, &[my_id]).await?;
    c.put_folder(&f).await
}

/// Amigo: añade al dueño como dispositivo introductor y la carpeta compartida con él.
pub async fn join_folder(c: &SyncClient, inv: &Invite, path: &Path, my_id: &str) -> Result<(), String> {
    if inv.owner_device_id == my_id {
        return Err("Este código es de un servidor tuyo: pégalo en el PC de tu amigo".into());
    }
    let devs = c.devices().await?;
    if !devs.iter().any(|d| d["deviceID"] == json!(inv.owner_device_id)) {
        c.put_device(&device_template(c, &inv.owner_device_id, &inv.owner_name, true).await?).await?;
    } else {
        c.patch(&format!("/rest/config/devices/{}", inv.owner_device_id), &json!({"introducer": true})).await?;
    }
    if c.folders().await?.iter().any(|f| f["id"] == json!(inv.folder_id)) {
        return Err("Ya perteneces a este grupo".into());
    }
    let f = folder_template(c, &inv.folder_id, &inv.folder_label, path, &[my_id, &inv.owner_device_id]).await?;
    c.put_folder(&f).await
}

/// Dueño: acepta a un dispositivo pendiente y le comparte la carpeta.
pub async fn accept_device(c: &SyncClient, device_id: &str, name: &str, folder_id: &str) -> Result<(), String> {
    let devs = c.devices().await?;
    if !devs.iter().any(|d| d["deviceID"] == json!(device_id)) {
        c.put_device(&device_template(c, device_id, name, false).await?).await?;
    }
    let mut folder = c
        .folders()
        .await?
        .into_iter()
        .find(|f| f["id"] == json!(folder_id))
        .ok_or("La carpeta compartida no existe en Syncthing")?;
    let arr = folder["devices"].as_array_mut().ok_or("carpeta sin dispositivos")?;
    if !arr.iter().any(|d| d["deviceID"] == json!(device_id)) {
        arr.push(json!({"deviceID": device_id, "introducedBy": "", "encryptionPassword": ""}));
        c.put_folder(&folder).await?;
    }
    c.dismiss_pending_device(device_id).await.ok();
    Ok(())
}

/// Quita la carpeta de Syncthing (no toca los ficheros) y los dispositivos que ya no comparten nada.
pub async fn remove_folder(c: &SyncClient, folder_id: &str, my_id: &str) -> Result<(), String> {
    let before = c.folders().await?;
    let removed_devs: Vec<String> = before
        .iter()
        .find(|f| f["id"] == json!(folder_id))
        .map(device_ids)
        .unwrap_or_default();
    if before.iter().any(|f| f["id"] == json!(folder_id)) {
        c.delete_folder(folder_id).await?;
    }
    let remaining = c.folders().await?;
    for d in removed_devs {
        if d == my_id {
            continue;
        }
        if !remaining.iter().any(|f| device_ids(f).contains(&d)) {
            c.delete_device(&d).await.ok();
        }
    }
    Ok(())
}

pub fn device_ids(folder: &Value) -> Vec<String> {
    folder["devices"]
        .as_array()
        .map(|a| a.iter().filter_map(|d| d["deviceID"].as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Compañeros (id, nombre) de una carpeta, sin contarnos a nosotros.
pub fn peers_from(folders: &[Value], devs: &[Value], folder_id: &str, my_id: &str) -> Vec<(String, String)> {
    let Some(f) = folders.iter().find(|f| f["id"] == json!(folder_id)) else { return vec![] };
    device_ids(f)
        .into_iter()
        .filter(|d| d != my_id)
        .map(|id| {
            let name = devs
                .iter()
                .find(|d| d["deviceID"] == json!(id))
                .and_then(|d| d["name"].as_str())
                .filter(|n| !n.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| id.chars().take(7).collect());
            (id, name)
        })
        .collect()
}
