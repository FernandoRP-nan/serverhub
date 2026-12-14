//! "Probar conexión": escribe, lee, pide un rango, comprueba las escrituras condicionales y limpia.

use super::s3::{CloudError, CloudStore};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestStep {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestReport {
    /// Se puede usar la nube (lo imprescindible funciona).
    pub ok: bool,
    /// El almacén respeta If-Match / If-None-Match (bloqueo atómico).
    pub atomic_lock: bool,
    pub steps: Vec<TestStep>,
    pub message: String,
}

fn explain(e: &CloudError) -> String {
    match e {
        CloudError::Auth(_) => "Credenciales rechazadas: revisa el Access Key ID, el Secret y que el token tenga permiso de lectura y escritura sobre el bucket".into(),
        CloudError::NotFound => "El bucket no existe o el token no tiene acceso a él".into(),
        other => other.to_string(),
    }
}

pub async fn test_connection(store: &dyn CloudStore) -> TestReport {
    let mut steps: Vec<TestStep> = Vec::new();
    let id = uuid::Uuid::new_v4().simple().to_string();
    let key = format!("_test/{id}.bin");
    let payload: Vec<u8> = (0..64u8).collect();
    let fail = |steps: &mut Vec<TestStep>, name: &str, e: &CloudError| -> TestReport {
        steps.push(TestStep { name: name.into(), ok: false, detail: explain(e) });
        TestReport { ok: false, atomic_lock: false, steps: steps.clone(), message: explain(e) }
    };

    let etag = match store.put(&key, payload.clone()).await {
        Ok(e) => {
            steps.push(TestStep { name: "Escribir".into(), ok: true, detail: String::new() });
            e
        }
        Err(e) => return fail(&mut steps, "Escribir", &e),
    };
    let _ = etag;
    match store.get(&key, None).await {
        Ok(o) if o.bytes == payload => steps.push(TestStep { name: "Leer".into(), ok: true, detail: String::new() }),
        Ok(_) => {
            let e = CloudError::Other("Lo leído no coincide con lo escrito".into());
            return fail(&mut steps, "Leer", &e);
        }
        Err(e) => return fail(&mut steps, "Leer", &e),
    }
    match store.get(&key, Some((8, 15))).await {
        Ok(o) if o.bytes == payload[8..16] => steps.push(TestStep { name: "Leer un rango".into(), ok: true, detail: String::new() }),
        Ok(_) => {
            let e = CloudError::Other("El almacén no respeta las lecturas por rango".into());
            return fail(&mut steps, "Leer un rango", &e);
        }
        Err(e) => return fail(&mut steps, "Leer un rango", &e),
    }
    match store.list("_test/").await {
        Ok(v) if v.iter().any(|o| o.key == key) => steps.push(TestStep { name: "Listar".into(), ok: true, detail: String::new() }),
        Ok(_) => {
            let e = CloudError::Other("El objeto escrito no aparece al listar".into());
            return fail(&mut steps, "Listar", &e);
        }
        Err(e) => return fail(&mut steps, "Listar", &e),
    }

    // Escrituras condicionales (bloqueo atómico).
    let ckey = format!("_test/{id}.lock");
    let mut atomic = true;
    let mut detail = String::new();
    match store.put_if_none_match(&ckey, b"a".to_vec()).await {
        Ok(e1) => {
            match store.put_if_none_match(&ckey, b"b".to_vec()).await {
                Err(CloudError::PreconditionFailed) => {}
                _ => {
                    atomic = false;
                    detail = "If-None-Match no se respeta".into();
                }
            }
            if atomic {
                match store.put_if_match(&ckey, b"c".to_vec(), &e1).await {
                    Ok(_) => {
                        // con el ETag viejo debe fallar
                        match store.put_if_match(&ckey, b"d".to_vec(), &e1).await {
                            Err(CloudError::PreconditionFailed) => {}
                            _ => {
                                atomic = false;
                                detail = "If-Match no se respeta".into();
                            }
                        }
                    }
                    Err(_) => {
                        atomic = false;
                        detail = "If-Match no está soportado".into();
                    }
                }
            }
        }
        Err(_) => {
            atomic = false;
            detail = "Las escrituras condicionales no están soportadas".into();
        }
    }
    if atomic {
        steps.push(TestStep { name: "Bloqueo atómico".into(), ok: true, detail: String::new() });
    } else {
        steps.push(TestStep {
            name: "Bloqueo atómico".into(),
            ok: false,
            detail: format!("{detail}: se usará un bloqueo no atómico (válido, pero dos personas que arranquen a la vez podrían pisarse)"),
        });
    }
    let _ = store.delete(&ckey).await;
    match store.delete(&key).await {
        Ok(()) => steps.push(TestStep { name: "Borrar".into(), ok: true, detail: String::new() }),
        Err(e) => return fail(&mut steps, "Borrar", &e),
    }
    let message = if atomic {
        "Conexión correcta".to_string()
    } else {
        "Conexión correcta, pero este almacén no admite bloqueo atómico".to_string()
    };
    TestReport { ok: true, atomic_lock: atomic, steps, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::s3::mem::MemStore;

    #[tokio::test]
    async fn probe_passes_on_conforming_store() {
        let s = MemStore::default();
        let r = test_connection(&s).await;
        assert!(r.ok && r.atomic_lock, "{r:?}");
        assert!(s.keys().is_empty(), "limpia lo que escribe");
    }
}
