//! Cliente REST mínimo de Syncthing (solo localhost).

use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

#[derive(Clone)]
pub struct SyncClient {
    http: reqwest::Client,
    base: String,
    key: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FolderStatus {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub need_files: u64,
    #[serde(default)]
    pub need_directories: u64,
    #[serde(default)]
    pub need_deletes: u64,
    #[serde(default)]
    pub error: String,
}

impl FolderStatus {
    pub fn need_items(&self) -> u64 {
        self.need_files + self.need_directories + self.need_deletes
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Completion {
    #[serde(default)]
    pub completion: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PendingDeviceRaw {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub time: String,
}

fn err<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> String + '_ {
    move |e| format!("Sincronización ({what}): {e}")
}

impl SyncClient {
    pub fn new(port: u16, key: &str) -> Self {
        SyncClient {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .no_proxy()
                .build()
                .expect("cliente http"),
            base: format!("http://127.0.0.1:{port}"),
            key: key.to_string(),
        }
    }

    async fn send(&self, rb: reqwest::RequestBuilder, what: &str) -> Result<reqwest::Response, String> {
        let r = rb.header("X-API-Key", &self.key).send().await.map_err(err(what))?;
        if r.status().is_success() {
            Ok(r)
        } else {
            let st = r.status();
            let body = r.text().await.unwrap_or_default();
            Err(format!("Sincronización ({what}): HTTP {st} {}", body.trim()))
        }
    }

    pub async fn get(&self, path: &str) -> Result<Value, String> {
        let r = self.send(self.http.get(format!("{}{path}", self.base)), path).await?;
        r.json().await.map_err(err(path))
    }
    pub async fn put(&self, path: &str, body: &Value) -> Result<(), String> {
        self.send(self.http.put(format!("{}{path}", self.base)).json(body), path).await.map(|_| ())
    }
    pub async fn patch(&self, path: &str, body: &Value) -> Result<(), String> {
        self.send(self.http.patch(format!("{}{path}", self.base)).json(body), path).await.map(|_| ())
    }
    pub async fn post(&self, path: &str) -> Result<(), String> {
        self.send(self.http.post(format!("{}{path}", self.base)), path).await.map(|_| ())
    }
    pub async fn delete(&self, path: &str) -> Result<(), String> {
        self.send(self.http.delete(format!("{}{path}", self.base)), path).await.map(|_| ())
    }

    pub async fn ping(&self) -> bool {
        self.get("/rest/system/ping").await.is_ok()
    }

    pub async fn my_id(&self) -> Result<String, String> {
        let v = self.get("/rest/system/status").await?;
        v["myID"].as_str().map(str::to_string).ok_or_else(|| "Syncthing no devolvió su ID".into())
    }

    pub async fn devices(&self) -> Result<Vec<Value>, String> {
        Ok(self.get("/rest/config/devices").await?.as_array().cloned().unwrap_or_default())
    }
    pub async fn folders(&self) -> Result<Vec<Value>, String> {
        Ok(self.get("/rest/config/folders").await?.as_array().cloned().unwrap_or_default())
    }

    pub async fn put_device(&self, dev: &Value) -> Result<(), String> {
        let id = dev["deviceID"].as_str().ok_or("dispositivo sin ID")?;
        self.put(&format!("/rest/config/devices/{id}"), dev).await
    }
    pub async fn delete_device(&self, id: &str) -> Result<(), String> {
        self.delete(&format!("/rest/config/devices/{id}")).await
    }
    pub async fn put_folder(&self, f: &Value) -> Result<(), String> {
        let id = f["id"].as_str().ok_or("carpeta sin ID")?;
        self.put(&format!("/rest/config/folders/{id}"), f).await
    }
    pub async fn delete_folder(&self, id: &str) -> Result<(), String> {
        self.delete(&format!("/rest/config/folders/{id}")).await
    }

    pub async fn folder_status(&self, folder: &str) -> Result<FolderStatus, String> {
        let v = self.get(&format!("/rest/db/status?folder={folder}")).await?;
        serde_json::from_value(v).map_err(err("db/status"))
    }

    /// Completitud de un dispositivo (o de nosotros si `device` es None) para la carpeta.
    pub async fn completion(&self, folder: &str, device: Option<&str>) -> Result<Completion, String> {
        let q = match device {
            Some(d) => format!("/rest/db/completion?folder={folder}&device={d}"),
            None => format!("/rest/db/completion?folder={folder}"),
        };
        serde_json::from_value(self.get(&q).await?).map_err(err("db/completion"))
    }

    /// device id -> conectado
    pub async fn connections(&self) -> Result<HashMap<String, bool>, String> {
        let v = self.get("/rest/system/connections").await?;
        Ok(v["connections"]
            .as_object()
            .map(|m| m.iter().map(|(k, c)| (k.clone(), c["connected"].as_bool().unwrap_or(false))).collect())
            .unwrap_or_default())
    }

    pub async fn pending_devices(&self) -> Result<HashMap<String, PendingDeviceRaw>, String> {
        let v = self.get("/rest/cluster/pending/devices").await?;
        serde_json::from_value(v).map_err(err("pending/devices"))
    }
    pub async fn dismiss_pending_device(&self, id: &str) -> Result<(), String> {
        self.delete(&format!("/rest/cluster/pending/devices?device={id}")).await
    }

    pub async fn scan(&self, folder: &str) -> Result<(), String> {
        self.post(&format!("/rest/db/scan?folder={folder}")).await
    }

    pub async fn shutdown(&self) -> Result<(), String> {
        self.post("/rest/system/shutdown").await
    }

    /// Opciones que ServerHub impone siempre (sin telemetría ni autoactualización; se mantienen
    /// descubrimiento global y relays para atravesar NAT).
    pub async fn apply_options(&self) -> Result<(), String> {
        self.patch(
            "/rest/config/options",
            &json!({
                "urAccepted": -1,
                "crashReportingEnabled": false,
                "autoUpgradeIntervalH": 0,
                "startBrowser": false,
                "globalAnnounceEnabled": true,
                "localAnnounceEnabled": true,
                "relaysEnabled": true,
                "natEnabled": true,
            }),
        )
        .await
    }

    pub async fn set_device_name(&self, id: &str, name: &str) -> Result<(), String> {
        self.patch(&format!("/rest/config/devices/{id}"), &json!({ "name": name })).await
    }
}
