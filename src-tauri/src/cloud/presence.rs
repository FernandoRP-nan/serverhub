//! Miembros del grupo y presencia: cada dispositivo escribe `members/<device_id>.json` en el bucket.
//! Un `members/<device_id>.removed` es la marca con que el dueño quita a alguien de la lista.

use super::repo::MEMBERS_PREFIX;
use super::s3::{CloudError, CloudStore};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Sin latido en este tiempo = desconectado.
pub const ONLINE_WINDOW_SECS: i64 = 300;

pub fn member_key(device_id: &str) -> String {
    format!("{MEMBERS_PREFIX}{device_id}.json")
}
pub fn removed_key(device_id: &str) -> String {
    format!("{MEMBERS_PREFIX}{device_id}.removed")
}

/// Contenido del fichero de cada miembro (en el bucket).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberFile {
    pub device_id: String,
    pub name: String,
    /// "owner" | "member"
    pub role: String,
    pub joined_at: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub local_generation: u64,
    #[serde(default)]
    pub hosting: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Presence {
    Hosting,
    Online,
    Offline,
}

/// Clasificación pura con el reloj inyectado. `lock_holder` = dispositivo con el bloqueo vigente (no abandonado).
pub fn classify(m: &MemberFile, now: DateTime<Utc>, lock_holder: Option<&str>) -> Presence {
    if lock_holder == Some(m.device_id.as_str()) {
        return Presence::Hosting;
    }
    if now - m.last_seen <= Duration::seconds(ONLINE_WINDOW_SECS) {
        Presence::Online
    } else {
        Presence::Offline
    }
}

/// `None` si todavía no hay versión en la nube.
pub fn up_to_date(local_generation: u64, head_generation: Option<u64>) -> Option<bool> {
    head_generation.map(|h| local_generation >= h)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberView {
    pub device_id: String,
    pub name: String,
    pub role: String,
    pub is_me: bool,
    pub status: Presence,
    pub last_seen: DateTime<Utc>,
    pub joined_at: DateTime<Utc>,
    pub app_version: String,
    pub os: String,
    pub up_to_date: Option<bool>,
}

pub fn view(m: &MemberFile, my_id: &str, now: DateTime<Utc>, lock_holder: Option<&str>, head_gen: Option<u64>) -> MemberView {
    MemberView {
        device_id: m.device_id.clone(),
        name: m.name.clone(),
        role: m.role.clone(),
        is_me: m.device_id == my_id,
        status: classify(m, now, lock_holder),
        last_seen: m.last_seen,
        joined_at: m.joined_at,
        app_version: m.app_version.clone(),
        os: m.os.clone(),
        up_to_date: up_to_date(m.local_generation, head_gen),
    }
}

/// Lista ordenada: tú primero, luego el dueño, luego por nombre.
pub fn sort_views(v: &mut [MemberView]) {
    v.sort_by(|a, b| {
        b.is_me
            .cmp(&a.is_me)
            .then_with(|| (b.role == "owner").cmp(&(a.role == "owner")))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

pub async fn write_member(store: &dyn CloudStore, m: &MemberFile) -> Result<(), CloudError> {
    store.put(&member_key(&m.device_id), serde_json::to_vec(m).expect("serializable")).await.map(|_| ())
}

pub async fn delete_member(store: &dyn CloudStore, device_id: &str) -> Result<(), CloudError> {
    store.delete(&member_key(device_id)).await
}

pub async fn read_own(store: &dyn CloudStore, device_id: &str) -> Option<MemberFile> {
    let o = store.get(&member_key(device_id), None).await.ok()?;
    serde_json::from_slice(&o.bytes).ok()
}

/// El dueño quita a alguien: borra su fichero y deja la marca de baja.
pub async fn remove_member(store: &dyn CloudStore, device_id: &str) -> Result<(), CloudError> {
    store.put(&removed_key(device_id), b"{}".to_vec()).await?;
    delete_member(store, device_id).await
}

pub struct Listing {
    pub members: Vec<MemberFile>,
    /// Dispositivos dados de baja por el dueño.
    pub removed: Vec<String>,
}

/// Un `list` + un GET por miembro cuyo ETag cambió (`cache`: clave -> (etag, contenido)).
pub async fn list_members(store: &dyn CloudStore, cache: &mut HashMap<String, (String, MemberFile)>) -> Result<Listing, CloudError> {
    let objs = store.list(MEMBERS_PREFIX).await?;
    let mut members = Vec::new();
    let mut removed = Vec::new();
    let mut seen = Vec::new();
    for o in objs {
        if let Some(id) = o.key.strip_prefix(MEMBERS_PREFIX).and_then(|k| k.strip_suffix(".removed")) {
            removed.push(id.to_string());
            continue;
        }
        if !o.key.ends_with(".json") {
            continue;
        }
        seen.push(o.key.clone());
        if let Some((e, m)) = cache.get(&o.key) {
            if *e == o.etag {
                members.push(m.clone());
                continue;
            }
        }
        match store.get(&o.key, None).await {
            Ok(got) => {
                if let Ok(m) = serde_json::from_slice::<MemberFile>(&got.bytes) {
                    cache.insert(o.key.clone(), (got.etag, m.clone()));
                    members.push(m);
                }
            }
            Err(CloudError::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    cache.retain(|k, _| seen.contains(k));
    Ok(Listing { members, removed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::s3::mem::MemStore;

    fn t(s: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + s, 0).unwrap()
    }
    fn mf(id: &str, seen: i64, gen: u64) -> MemberFile {
        MemberFile {
            device_id: id.into(),
            name: id.to_uppercase(),
            role: "member".into(),
            joined_at: t(0),
            last_seen: t(seen),
            app_version: "0.3.0".into(),
            os: "linux".into(),
            local_generation: gen,
            hosting: false,
        }
    }

    #[test]
    fn classification_with_injected_time() {
        let m = mf("a", 0, 1);
        assert_eq!(classify(&m, t(0), None), Presence::Online);
        assert_eq!(classify(&m, t(300), None), Presence::Online);
        assert_eq!(classify(&m, t(301), None), Presence::Offline);
        // el que tiene el bloqueo vigente está hospedando aunque su fichero sea viejo
        assert_eq!(classify(&m, t(9999), Some("a")), Presence::Hosting);
        assert_eq!(classify(&m, t(10), Some("b")), Presence::Online);
        // reloj del otro adelantado: sigue en línea
        assert_eq!(classify(&mf("a", 50, 1), t(0), None), Presence::Online);
    }

    #[test]
    fn up_to_date_rules() {
        assert_eq!(up_to_date(3, Some(3)), Some(true));
        assert_eq!(up_to_date(2, Some(3)), Some(false));
        assert_eq!(up_to_date(5, Some(3)), Some(true));
        assert_eq!(up_to_date(0, None), None);
    }

    #[test]
    fn views_sorted_me_first_then_owner() {
        let mut o = mf("zed", 0, 1);
        o.role = "owner".into();
        let mut v = vec![view(&mf("bea", 0, 1), "me", t(0), None, Some(1)), view(&o, "me", t(0), None, Some(1)), view(&mf("me", 0, 1), "me", t(0), None, Some(1))];
        sort_views(&mut v);
        assert_eq!(v.iter().map(|x| x.device_id.as_str()).collect::<Vec<_>>(), ["me", "zed", "bea"]);
        assert!(v[0].is_me);
    }

    #[test]
    fn member_file_tolerates_missing_fields() {
        let j = r#"{"device_id":"a","name":"A","role":"owner","joined_at":"2026-01-01T00:00:00Z","last_seen":"2026-01-01T00:00:00Z"}"#;
        let m: MemberFile = serde_json::from_str(j).unwrap();
        assert_eq!((m.local_generation, m.hosting), (0, false));
    }

    #[tokio::test]
    async fn write_list_cache_remove() {
        let s = MemStore::default();
        write_member(&s, &mf("a", 0, 1)).await.unwrap();
        write_member(&s, &mf("b", 0, 2)).await.unwrap();
        let mut cache = HashMap::new();
        let l = list_members(&s, &mut cache).await.unwrap();
        assert_eq!(l.members.len(), 2);
        let gets = s.gets.lock().unwrap().len();
        assert_eq!(gets, 2);
        // segunda lectura sin cambios: ningún GET
        list_members(&s, &mut cache).await.unwrap();
        assert_eq!(s.gets.lock().unwrap().len(), gets);
        // un cambio solo vuelve a leer ese
        write_member(&s, &mf("a", 100, 1)).await.unwrap();
        let l = list_members(&s, &mut cache).await.unwrap();
        assert_eq!(s.gets.lock().unwrap().len(), gets + 1);
        assert_eq!(l.members.iter().find(|m| m.device_id == "a").unwrap().last_seen, t(100));
        // quitar: desaparece y queda la marca
        remove_member(&s, "b").await.unwrap();
        let l = list_members(&s, &mut cache).await.unwrap();
        assert_eq!(l.members.len(), 1);
        assert_eq!(l.removed, vec!["b".to_string()]);
        assert_eq!(read_own(&s, "a").await.unwrap().device_id, "a");
    }
}
