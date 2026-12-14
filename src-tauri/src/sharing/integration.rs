//! Pruebas de integración con Syncthing real (`cargo test -- --ignored`). Usan homes temporales,
//! puertos libres y solo matan los procesos que arrancan.

use super::api::SyncClient;
use super::invite::Invite;
use super::{lock, ops, proc};
use serde_json::json;
use std::path::Path;
use std::time::Duration;

struct Node {
    client: SyncClient,
    pid: u32,
    id: String,
    sync_port: u16,
}

impl Drop for Node {
    fn drop(&mut self) {
        crate::process::kill_tree(self.pid as i32);
    }
}

async fn start_node(home: &Path, name: &str) -> Node {
    let bin = proc::syncthing_binary().expect("binario de Syncthing (pnpm fetch:syncthing)");
    let port = proc::free_port().unwrap();
    let key = format!("test-key-{port}");
    let mut child = proc::spawn(&bin, home, port, &key).unwrap();
    let pid = child.id().unwrap();
    let client = SyncClient::new(port, &key);
    proc::wait_ready(&client, &mut child, Duration::from_secs(45)).await.unwrap();
    // el Child se suelta: lo mata el Drop de Node
    std::mem::forget(child);
    client.apply_options().await.unwrap();
    // Aislado de internet: solo descubrimiento por dirección explícita.
    client
        .patch(
            "/rest/config/options",
            &json!({"globalAnnounceEnabled": false, "relaysEnabled": false, "natEnabled": false, "localAnnounceEnabled": false}),
        )
        .await
        .unwrap();
    let id = client.my_id().await.unwrap();
    client.set_device_name(&id, name).await.unwrap();
    let opts = client.get("/rest/config/options").await.unwrap();
    let sync_port: u16 = opts["listenAddresses"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a.as_str())
        .find_map(|a| a.strip_prefix("tcp://0.0.0.0:").and_then(|p| p.parse().ok()))
        .expect("puerto de escucha tcp");
    Node { client, pid, id, sync_port }
}

async fn until<F, Fut>(what: &str, secs: u64, mut f: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if f().await {
            return;
        }
        assert!(tokio::time::Instant::now() < end, "tiempo agotado esperando: {what}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[tokio::test]
#[ignore]
async fn smoke_single_node() {
    let t = tempfile::tempdir().unwrap();
    let n = start_node(&t.path().join("h"), "Solo").await;
    assert_eq!(n.id.len(), 63);
    assert!(n.client.folders().await.unwrap().is_empty(), "no debe haber carpeta por defecto");
    let opts = n.client.get("/rest/config/options").await.unwrap();
    assert_eq!(opts["autoUpgradeIntervalH"], 0);
    assert_eq!(opts["urAccepted"], -1);
    n.client.shutdown().await.unwrap();
    until("apagado", 15, || async { !n.client.ping().await }).await;
}

#[tokio::test]
#[ignore]
async fn two_nodes_invite_accept_sync() {
    let t = tempfile::tempdir().unwrap();
    let owner = start_node(&t.path().join("owner-home"), "Ana").await;
    let friend = start_node(&t.path().join("friend-home"), "Beto").await;

    // --- el dueño prepara su mundo ---
    let odir = t.path().join("owner/Zomboid");
    let w = |p: &str, c: &str| {
        let f = odir.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, c).unwrap();
    };
    w("Server/mundo.ini", "DefaultPort=16261\n");
    w("Server/mundo_SandboxVars.lua", "return {}");
    w("Server/otro.ini", "NO");
    w("Saves/Multiplayer/mundo/chunks/map_1_1.bin", "mundo-data");
    w("Saves/Multiplayer/mundo_player/p.db", "players");
    w("Saves/Multiplayer/otro/x.bin", "NO");
    w("db/mundo.db", "users");
    w("server-console.txt", "NO");
    w("Logs/a.txt", "NO");
    ops::prepare_dir(&odir, "mundo").unwrap();
    ops::add_owner_folder(&owner.client, "sh-test0001", "Mundo", &odir, &owner.id).await.unwrap();

    // --- el amigo se une con el código ---
    let inv = Invite {
        v: 1,
        group_id: "g-test".into(),
        folder_id: "sh-test0001".into(),
        folder_label: "Mundo".into(),
        owner_device_id: owner.id.clone(),
        owner_name: "Ana".into(),
        provider: "zomboid".into(),
        branch: "public".into(),
        server_name: "mundo".into(),
        display_name: "Mundo".into(),
        admin_password: "x".into(),
    };
    let inv = Invite::decode(&inv.encode()).unwrap();
    let fdir = t.path().join("friend/Zomboid");
    ops::prepare_dir(&fdir, "mundo").unwrap();
    ops::join_folder(&friend.client, &inv, &fdir, &friend.id).await.unwrap();
    // Sin internet: dirección explícita del dueño (en producción basta el descubrimiento global).
    friend
        .client
        .patch(
            &format!("/rest/config/devices/{}", owner.id),
            &json!({"addresses": [format!("tcp://127.0.0.1:{}", owner.sync_port)]}),
        )
        .await
        .unwrap();

    // --- el dueño ve la petición y la acepta ---
    let fid = friend.id.clone();
    until("dispositivo pendiente en el dueño", 60, || async {
        owner.client.pending_devices().await.map(|p| p.contains_key(&fid)).unwrap_or(false)
    })
    .await;
    let pend = owner.client.pending_devices().await.unwrap();
    assert_eq!(pend[&friend.id].name, "Beto");
    ops::accept_device(&owner.client, &friend.id, &pend[&friend.id].name, "sh-test0001").await.unwrap();
    // el dueño también necesita la dirección del amigo (misma razón)
    owner
        .client
        .patch(
            &format!("/rest/config/devices/{}", friend.id),
            &json!({"addresses": [format!("tcp://127.0.0.1:{}", friend.sync_port)]}),
        )
        .await
        .unwrap();

    // --- el mundo llega, y solo lo permitido ---
    until("ficheros en el amigo", 90, || async {
        fdir.join("Saves/Multiplayer/mundo/chunks/map_1_1.bin").is_file()
            && fdir.join("Server/mundo.ini").is_file()
            && fdir.join("db/mundo.db").is_file()
            && fdir.join("Saves/Multiplayer/mundo_player/p.db").is_file()
    })
    .await;
    assert_eq!(std::fs::read_to_string(fdir.join("Server/mundo_SandboxVars.lua")).unwrap(), "return {}");
    for no in ["Server/otro.ini", "Saves/Multiplayer/otro/x.bin", "server-console.txt", "Logs/a.txt"] {
        assert!(!fdir.join(no).exists(), "{no} no debía sincronizarse");
    }
    until("amigo al día", 30, || async {
        friend.client.folder_status("sh-test0001").await.map(|s| s.state == "idle" && s.need_items() == 0).unwrap_or(false)
    })
    .await;
    let peers = ops::peers_from(
        &friend.client.folders().await.unwrap(),
        &friend.client.devices().await.unwrap(),
        "sh-test0001",
        &friend.id,
    );
    assert_eq!(peers, vec![(owner.id.clone(), "Ana".to_string())]);

    // --- traspaso: el amigo escribe el bloqueo y el dueño lo ve ---
    let now = chrono::Utc::now();
    lock::write_lock(
        &fdir,
        &lock::HostLock {
            host_device_id: friend.id.clone(),
            host_name: "Beto".into(),
            started_at: now,
            heartbeat_at: now,
            generation: 0,
        },
    )
    .unwrap();
    let ol = odir.clone();
    until("host.json llega al dueño", 60, || async { lock::read_lock(&ol).is_some() }).await;
    let seen = lock::read_lock(&odir).unwrap();
    assert!(matches!(
        lock::decide_lock(Some(&seen), &owner.id, chrono::Utc::now(), false),
        lock::LockDecision::HeldByOther { .. }
    ));
    // completitud del dueño vista desde el amigo
    until("completitud 100 % del dueño", 30, || async {
        friend.client.completion("sh-test0001", Some(&owner.id)).await.map(|c| c.completion >= 99.9).unwrap_or(false)
    })
    .await;
    // el amigo libera, bump de generación, y el dueño recibe el estado
    lock::remove_lock(&fdir);
    lock::bump_generation(&fdir, "Beto", chrono::Utc::now()).unwrap();
    friend.client.scan("sh-test0001").await.unwrap();
    let ol = odir.clone();
    until("state.json con generación 1 en el dueño", 60, || async {
        lock::read_state(&ol).generation == 1 && lock::read_lock(&ol).is_none()
    })
    .await;

    // --- salir del grupo: se quita la carpeta, los ficheros se quedan ---
    ops::remove_folder(&friend.client, "sh-test0001", &friend.id).await.unwrap();
    assert!(friend.client.folders().await.unwrap().is_empty());
    assert_eq!(friend.client.devices().await.unwrap().len(), 1, "solo queda nuestro propio dispositivo");
    assert!(fdir.join("Server/mundo.ini").is_file());

    friend.client.shutdown().await.unwrap();
    owner.client.shutdown().await.unwrap();
}
