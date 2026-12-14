//! Bloqueo de anfitrión en la nube (`lock.json`): atómico con If-None-Match / If-Match.

use super::repo::{CloudLock, LOCK_KEY};
use super::s3::{CloudError, CloudStore};
use crate::sharing::lock::{decide_lock, HostLock, LockDecision};
use chrono::{DateTime, Utc};

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum Acquire {
    /// Bloqueo nuestro; `etag` identifica la versión que escribimos.
    Acquired { etag: String, lock: CloudLock },
    /// Otro dispositivo lo tiene y late.
    Held { name: String, since: DateTime<Utc> },
    /// Otro lo tenía pero lleva más de 180 s sin latir: hace falta confirmación del usuario.
    StaleNeedsConfirm { name: String, last_seen: DateTime<Utc> },
}

fn as_host(l: &CloudLock) -> HostLock {
    HostLock {
        host_device_id: l.host_device_id.clone(),
        host_name: l.host_name.clone(),
        started_at: l.started_at,
        heartbeat_at: l.heartbeat_at,
        generation: 0,
    }
}

/// Decisión pura con el reloj inyectado (reutiliza la del modo Syncthing).
pub fn decide(lock: Option<&CloudLock>, my_id: &str, now: DateTime<Utc>) -> LockDecision {
    decide_lock(lock.map(as_host).as_ref(), my_id, now, false)
}

pub async fn read_lock(store: &dyn CloudStore) -> Result<Option<(CloudLock, String)>, CloudError> {
    match store.get(LOCK_KEY, None).await {
        Ok(o) => {
            let l: CloudLock = serde_json::from_slice(&o.bytes).map_err(|e| CloudError::Other(format!("lock.json ilegible: {e}")))?;
            Ok(Some((l, o.etag)))
        }
        Err(CloudError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

fn bytes(l: &CloudLock) -> Vec<u8> {
    serde_json::to_vec(l).expect("serializable")
}

/// Intenta tomar el bloqueo. `atomic=false` usa lectura+escritura normal (con aviso en la interfaz).
pub async fn acquire(
    store: &dyn CloudStore,
    my_id: &str,
    my_name: &str,
    now: DateTime<Utc>,
    allow_stale: bool,
    atomic: bool,
) -> Result<Acquire, CloudError> {
    let fresh = CloudLock { host_device_id: my_id.into(), host_name: my_name.into(), started_at: now, heartbeat_at: now, host_info: None };
    // Hasta 3 vueltas por si alguien libera o toma el bloqueo entre medias.
    for _ in 0..3 {
        let cur = read_lock(store).await?;
        match decide(cur.as_ref().map(|c| &c.0), my_id, now) {
            LockDecision::Free => {
                let r = if atomic {
                    store.put_if_none_match(LOCK_KEY, bytes(&fresh)).await
                } else {
                    store.put(LOCK_KEY, bytes(&fresh)).await
                };
                match r {
                    Ok(etag) => {
                        if !atomic {
                            // Sin atomicidad: se relee para detectar si alguien escribió a la vez.
                            if let Some((l, _)) = read_lock(store).await? {
                                if l.host_device_id != my_id {
                                    continue;
                                }
                            }
                        }
                        return Ok(Acquire::Acquired { etag, lock: fresh });
                    }
                    Err(CloudError::PreconditionFailed) => continue,
                    Err(e) => return Err(e),
                }
            }
            LockDecision::Ours => {
                let (old, etag) = cur.expect("hay bloqueo");
                let mine = CloudLock { started_at: old.started_at, ..fresh.clone() };
                match take_over(store, &mine, &etag, atomic).await {
                    Ok(e) => return Ok(Acquire::Acquired { etag: e, lock: mine }),
                    Err(CloudError::PreconditionFailed) => continue,
                    Err(e) => return Err(e),
                }
            }
            LockDecision::HeldByOther { name, since } => return Ok(Acquire::Held { name, since }),
            LockDecision::Stale { name, last_seen } => {
                if !allow_stale {
                    return Ok(Acquire::StaleNeedsConfirm { name, last_seen });
                }
                let (_, etag) = cur.expect("hay bloqueo");
                match take_over(store, &fresh, &etag, atomic).await {
                    Ok(e) => return Ok(Acquire::Acquired { etag: e, lock: fresh }),
                    Err(CloudError::PreconditionFailed) => continue,
                    Err(e) => return Err(e),
                }
            }
        }
    }
    // Perdimos todas las carreras: alguien lo tiene ahora.
    match read_lock(store).await? {
        Some((l, _)) => Ok(Acquire::Held { name: l.host_name, since: l.started_at }),
        None => Err(CloudError::Other("No se pudo tomar el bloqueo; inténtalo otra vez".into())),
    }
}

async fn take_over(store: &dyn CloudStore, l: &CloudLock, etag: &str, atomic: bool) -> Result<String, CloudError> {
    if atomic {
        store.put_if_match(LOCK_KEY, bytes(l), etag).await
    } else {
        match read_lock(store).await? {
            Some((_, e)) if e == etag => store.put(LOCK_KEY, bytes(l)).await,
            _ => Err(CloudError::PreconditionFailed),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Beat {
    Ok(String),
    /// Otro dispositivo tiene ahora el bloqueo.
    Lost,
}

/// Latido: reescribe el bloqueo con If-Match sobre nuestro ETag.
pub async fn heartbeat(
    store: &dyn CloudStore,
    lock: &mut CloudLock,
    etag: &str,
    now: DateTime<Utc>,
    atomic: bool,
) -> Result<Beat, CloudError> {
    lock.heartbeat_at = now;
    match take_over(store, lock, etag, atomic).await {
        Ok(e) => Ok(Beat::Ok(e)),
        Err(CloudError::PreconditionFailed) => Ok(Beat::Lost),
        Err(e) => Err(e),
    }
}

/// Libera el bloqueo solo si sigue siendo el nuestro.
pub async fn release(store: &dyn CloudStore, etag: &str) -> Result<bool, CloudError> {
    store.delete_if_match(LOCK_KEY, etag).await
}

#[derive(Debug, PartialEq, Eq)]
pub enum Forced {
    Released,
    /// No había bloqueo.
    NotHeld,
    /// No se permite (mensaje para el usuario).
    Denied(String),
}

/// Libera el bloqueo a mano: el nuestro de una sesión anterior (si aquí no hay servidor ni subida pendiente)
/// o, solo el dueño, uno abandonado (más de 3 min sin latir).
pub async fn force_release(store: &dyn CloudStore, my_id: &str, is_owner: bool, active_here: bool, now: DateTime<Utc>) -> Result<Forced, CloudError> {
    let Some((l, etag)) = read_lock(store).await? else { return Ok(Forced::NotHeld) };
    let mine = l.host_device_id == my_id;
    if mine && active_here {
        return Ok(Forced::Denied("Este PC está usando el servidor ahora mismo".into()));
    }
    let stale = matches!(decide(Some(&l), my_id, now), LockDecision::Stale { .. });
    if mine || (is_owner && stale) {
        store.delete_if_match(LOCK_KEY, &etag).await?;
        return Ok(Forced::Released);
    }
    Ok(Forced::Denied(if is_owner {
        format!("{} sigue conectado; solo se puede forzar si lleva más de 3 minutos sin señal", l.host_name)
    } else {
        "Solo quien creó el grupo puede forzar la liberación de un servidor abandonado".into()
    }))
}

/// Qué hacer cuando el proceso termina: si nunca llegó a estar listo no hay nada nuevo que subir.
pub fn push_needed(reached_running: bool) -> bool {
    reached_running
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::s3::mem::MemStore;
    use chrono::Duration;

    fn t(s: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + s, 0).unwrap()
    }

    #[test]
    fn decisions_with_injected_time() {
        let l = CloudLock { host_device_id: "A".into(), host_name: "Ana".into(), started_at: t(0), heartbeat_at: t(100), host_info: None };
        assert_eq!(decide(None, "B", t(0)), LockDecision::Free);
        assert_eq!(decide(Some(&l), "A", t(9999)), LockDecision::Ours);
        assert!(matches!(decide(Some(&l), "B", t(280)), LockDecision::HeldByOther { .. }));
        assert!(matches!(decide(Some(&l), "B", t(281)), LockDecision::Stale { .. }));
    }

    #[test]
    fn old_lock_json_without_host_info_parses() {
        let old = r#"{"host_device_id":"A","host_name":"Ana","started_at":"2026-01-01T10:00:00Z","heartbeat_at":"2026-01-01T10:01:00Z"}"#;
        let l: CloudLock = serde_json::from_str(old).unwrap();
        assert!(l.host_info.is_none());
        // y sin información tampoco se escribe el campo
        assert!(!serde_json::to_string(&l).unwrap().contains("host_info"));
        let with = r#"{"host_device_id":"A","host_name":"Ana","started_at":"2026-01-01T10:00:00Z","heartbeat_at":"2026-01-01T10:01:00Z","host_info":{"port":16261,"publicIp":"1.2.3.4","extra":1}}"#;
        let l: CloudLock = serde_json::from_str(with).unwrap();
        assert_eq!(l.host_info.unwrap().public_ip.as_deref(), Some("1.2.3.4"));
    }

    #[tokio::test]
    async fn acquire_heartbeat_release_flow() {
        let s = MemStore::default();
        let Acquire::Acquired { etag, mut lock } = acquire(&s, "A", "Ana", t(0), false, true).await.unwrap() else { panic!() };
        // B ve que lo tiene A
        assert!(matches!(acquire(&s, "B", "Beto", t(10), false, true).await.unwrap(), Acquire::Held { .. }));
        // latido válido
        let Beat::Ok(e2) = heartbeat(&s, &mut lock, &etag, t(60), true).await.unwrap() else { panic!() };
        // con el ETag viejo se pierde
        assert_eq!(heartbeat(&s, &mut lock, &etag, t(120), true).await.unwrap(), Beat::Lost);
        // liberar con ETag viejo no borra; con el vigente sí
        assert!(!release(&s, &etag).await.unwrap());
        assert!(release(&s, &e2).await.unwrap());
        assert!(read_lock(&s).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn stale_takeover_needs_confirmation_and_is_atomic() {
        let s = MemStore::default();
        let Acquire::Acquired { .. } = acquire(&s, "A", "Ana", t(0), false, true).await.unwrap() else { panic!() };
        let later = t(0) + Duration::seconds(600);
        assert!(matches!(acquire(&s, "B", "Beto", later, false, true).await.unwrap(), Acquire::StaleNeedsConfirm { .. }));
        let Acquire::Acquired { lock, .. } = acquire(&s, "B", "Beto", later, true, true).await.unwrap() else { panic!() };
        assert_eq!(lock.host_device_id, "B");
        assert_eq!(read_lock(&s).await.unwrap().unwrap().0.host_device_id, "B");
        // reentrada propia (ServerHub se cerró de golpe)
        assert!(matches!(acquire(&s, "B", "Beto", later, false, true).await.unwrap(), Acquire::Acquired { .. }));
    }

    #[tokio::test]
    async fn concurrent_acquire_one_winner() {
        let s = std::sync::Arc::new(MemStore::default());
        let mut hs = vec![];
        for i in 0..8 {
            let s = s.clone();
            hs.push(tokio::spawn(async move { acquire(&*s, &format!("D{i}"), "x", t(0), false, true).await.unwrap() }));
        }
        let mut wins = 0;
        for h in hs {
            if matches!(h.await.unwrap(), Acquire::Acquired { .. }) {
                wins += 1;
            }
        }
        assert_eq!(wins, 1);
    }

    #[tokio::test]
    async fn failed_start_releases_lock_without_pushing() {
        use crate::cloud::repo::HEAD_KEY;
        let s = MemStore::default();
        let Acquire::Acquired { etag, .. } = acquire(&s, "A", "Ana", t(0), false, true).await.unwrap() else { panic!() };
        assert!(!push_needed(false) && push_needed(true));
        // arranque fallido: solo se libera, sin tocar el mundo
        assert!(release(&s, &etag).await.unwrap());
        assert!(read_lock(&s).await.unwrap().is_none());
        assert!(s.get(HEAD_KEY, None).await.is_err(), "no se escribió ninguna versión");
        // otro puede arrancar enseguida
        assert!(matches!(acquire(&s, "B", "Beto", t(5), false, true).await.unwrap(), Acquire::Acquired { .. }));
    }

    #[tokio::test]
    async fn force_release_rules() {
        let s = MemStore::default();
        assert_eq!(force_release(&s, "A", true, false, t(0)).await.unwrap(), Forced::NotHeld);
        // candado nuestro de una sesión anterior
        acquire(&s, "A", "Ana", t(0), false, true).await.unwrap();
        assert!(matches!(force_release(&s, "A", false, true, t(10)).await.unwrap(), Forced::Denied(_)));
        assert_eq!(force_release(&s, "A", false, false, t(10)).await.unwrap(), Forced::Released);
        // de otro: reciente = no; abandonado = solo el dueño
        acquire(&s, "B", "Beto", t(0), false, true).await.unwrap();
        assert!(matches!(force_release(&s, "A", true, false, t(100)).await.unwrap(), Forced::Denied(_)));
        assert!(matches!(force_release(&s, "A", false, false, t(500)).await.unwrap(), Forced::Denied(_)));
        assert_eq!(force_release(&s, "A", true, false, t(500)).await.unwrap(), Forced::Released);
        assert!(read_lock(&s).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn non_atomic_fallback_works() {
        let s = MemStore::default();
        assert!(matches!(acquire(&s, "A", "Ana", t(0), false, false).await.unwrap(), Acquire::Acquired { .. }));
        assert!(matches!(acquire(&s, "B", "Beto", t(5), false, false).await.unwrap(), Acquire::Held { .. }));
    }
}
