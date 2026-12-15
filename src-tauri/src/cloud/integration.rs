//! Prueba de integración contra un servidor S3 real (protocolo y firma SigV4 verificados por `s3s`)
//! levantado en 127.0.0.1 con datos temporales. Se ejecuta con:
//! `cargo test --lib cloud::integration -- --ignored --nocapture`
//!
//! `s3s-fs` comprueba If-None-Match / If-Match pero no de forma atómica entre peticiones
//! concurrentes; el servidor de la prueba serializa los PUT (como hace S3 de verdad con una clave).

use super::engine::*;
use super::lock::{self, Acquire, Beat};
use super::probe::test_connection;
use super::repo::*;
use super::s3::{CloudConfig, CloudStore, S3Store};
use super::tests::{make_world, tree_hashes, write};
use chrono::{Duration, Utc};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as ConnBuilder;
use s3s::auth::SimpleAuth;
use s3s::service::S3ServiceBuilder;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

const AK: &str = "AKIATESTLOCAL";
const SK: &str = "secretkey/TESTLOCAL+0123456789abcdef";

async fn start_server(root: &Path) -> (u16, tokio::task::JoinHandle<()>) {
    std::fs::create_dir_all(root.join("serverhub")).unwrap();
    let fs = s3s_fs::FileSystem::new(root).unwrap();
    let mut b = S3ServiceBuilder::new(fs);
    b.set_auth(SimpleAuth::from_single(AK, SK));
    let svc = b.build();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let put_gate = Arc::new(tokio::sync::Mutex::new(()));
    let h = tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else { break };
            let svc = svc.clone();
            let gate = put_gate.clone();
            tokio::spawn(async move {
                let s = hyper::service::service_fn(move |req: http::Request<hyper::body::Incoming>| {
                    let svc = svc.clone();
                    let gate = gate.clone();
                    async move {
                        let _g = if req.method() == http::Method::PUT { Some(gate.lock().await) } else { None };
                        hyper::service::Service::call(&svc, req).await
                    }
                });
                let _ = ConnBuilder::new(TokioExecutor::new()).serve_connection(TokioIo::new(sock), s).await;
            });
        }
    });
    (port, h)
}

fn store(port: u16, prefix: &str, sk: &str) -> S3Store {
    S3Store::new(CloudConfig {
        provider: "s3".into(),
        endpoint: format!("http://127.0.0.1:{port}"),
        region: "us-east-1".into(),
        bucket: "serverhub".into(),
        prefix: prefix.into(),
        access_key_id: AK.into(),
        secret: sk.into(),
        atomic_lock: true,
    })
    .unwrap()
}

fn ctx<'a>(s: &'a S3Store, d: &'a Path, name: &'a str, p: &'a ProgressFn) -> Ctx<'a> {
    Ctx { store: s, dir: d, server: "mundo", host_name: name, progress: p, gc_grace: Duration::zero(), keep: KEEP_SNAPSHOTS }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "levanta un servidor S3 local; ejecutar con --ignored"]
async fn full_flow_against_local_s3_server() {
    let root = tempfile::tempdir().unwrap();
    let (port, server) = start_server(root.path()).await;
    let s = store(port, "serverhub/g-integ/", SK);
    let noprog = |_p: Progress| {};

    // --- credenciales: una firma mala debe rechazarse (valida nuestro SigV4 contra el verificador real)
    let bad = store(port, "serverhub/g-integ/", "otra-clave");
    assert!(matches!(bad.put("x", vec![1]).await, Err(super::s3::CloudError::Auth(_))), "firma incorrecta rechazada");

    // --- probar conexión
    let rep = test_connection(&s).await;
    assert!(rep.ok && rep.atomic_lock, "{rep:?}");
    println!("probe: {:?}", rep.steps.iter().map(|x| (&x.name[..], x.ok)).collect::<Vec<_>>());

    // --- dos dispositivos: A sube un mundo sintético, B lo descarga
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let t = Instant::now();
    make_world(a.path(), 4000, 6);
    println!("mundo sintético: {:?}", t.elapsed());
    let t = Instant::now();
    let p1 = push(&ctx(&s, a.path(), "Ana", &noprog)).await.unwrap();
    println!("push inicial: {:?}, {} B en {} paquetes, {} archivos", t.elapsed(), p1.uploaded_bytes, p1.packs_uploaded, p1.files);
    assert_eq!(p1.generation, 1);
    let t = Instant::now();
    let r1 = pull(&ctx(&s, b.path(), "Beto", &noprog), None).await.unwrap();
    println!("pull inicial: {:?}, {} B descargados, {} archivos", t.elapsed(), r1.downloaded_bytes, r1.files_written);
    assert_eq!(tree_hashes(a.path()), tree_hashes(b.path()), "B quedó idéntico a A");

    // --- A modifica/borra/añade; B descarga solo el delta
    write(a.path(), "Saves/Multiplayer/mundo/map/7/7.bin", b"cambiado");
    write(a.path(), "Saves/Multiplayer/mundo/map/8/nuevo.bin", b"nuevo");
    std::fs::remove_file(a.path().join("Saves/Multiplayer/mundo/map/9/9.bin")).unwrap();
    std::fs::remove_file(a.path().join("Saves/Multiplayer/mundo/big2.bin")).unwrap();
    let p2 = push(&ctx(&s, a.path(), "Ana", &noprog)).await.unwrap();
    println!("push delta: {} B subidos ({} paquetes)", p2.uploaded_bytes, p2.packs_uploaded);
    assert_eq!(p2.generation, 2);
    assert!(p2.uploaded_bytes < 1000);
    let r2 = pull(&ctx(&s, b.path(), "Beto", &noprog), None).await.unwrap();
    println!("pull delta: {} B descargados, {} escritos, {} borrados", r2.downloaded_bytes, r2.files_written, r2.files_deleted);
    assert_eq!((r2.files_written, r2.files_deleted), (2, 2));
    assert!(r2.downloaded_bytes < 1000, "solo los bytes cambiados");
    assert_eq!(tree_hashes(a.path()), tree_hashes(b.path()));

    // --- bloqueo: A y B a la vez, exactamente uno gana (varias rondas)
    for round in 0..10 {
        let (sa, sb) = (store(port, "serverhub/g-integ/", SK), store(port, "serverhub/g-integ/", SK));
        let now = Utc::now();
        let (ra, rb) = tokio::join!(
            lock::acquire(&sa, "dev-A", "Ana", now, false, true),
            lock::acquire(&sb, "dev-B", "Beto", now, false, true)
        );
        let wins = [&ra, &rb].iter().filter(|r| matches!(r, Ok(Acquire::Acquired { .. }))).count();
        assert_eq!(wins, 1, "ronda {round}: {ra:?} / {rb:?}");
        let held = [&ra, &rb].iter().filter(|r| matches!(r, Ok(Acquire::Held { .. }))).count();
        assert_eq!(held, 1);
        s.delete(LOCK_KEY).await.unwrap();
    }

    // --- latido, pérdida y liberación con ETags reales
    let Acquire::Acquired { etag, lock: mut lock_a } = lock::acquire(&s, "dev-A", "Ana", Utc::now(), false, true).await.unwrap() else { panic!() };
    let Beat::Ok(e2) = lock::heartbeat(&s, &mut lock_a, &etag, Utc::now(), true).await.unwrap() else { panic!() };
    assert_eq!(lock::heartbeat(&s, &mut lock_a, &etag, Utc::now(), true).await.unwrap(), Beat::Lost, "ETag viejo");
    assert!(!lock::release(&s, &etag).await.unwrap());

    // --- relevo por bloqueo abandonado (reloj inyectado): pide confirmación y luego toma el bloqueo
    let later = Utc::now() + Duration::seconds(400);
    assert!(matches!(lock::acquire(&s, "dev-B", "Beto", later, false, true).await.unwrap(), Acquire::StaleNeedsConfirm { .. }));
    let Acquire::Acquired { etag: eb, .. } = lock::acquire(&s, "dev-B", "Beto", later, true, true).await.unwrap() else { panic!() };
    assert_ne!(eb, e2);
    assert_eq!(lock::read_lock(&s).await.unwrap().unwrap().0.host_device_id, "dev-B");
    // el anfitrión viejo ya no puede latir ni liberar
    assert_eq!(lock::heartbeat(&s, &mut lock_a, &e2, Utc::now(), true).await.unwrap(), Beat::Lost);
    assert!(lock::release(&s, &eb).await.unwrap());

    // --- GC: varias versiones, se conservan 5 y no quedan paquetes huérfanos
    for i in 0..6u8 {
        write(a.path(), "Saves/Multiplayer/mundo/big0.bin", &vec![i; 150_000 + i as usize]);
        push(&ctx(&s, a.path(), "Ana", &noprog)).await.unwrap();
    }
    let gens: Vec<u64> = list_generations(&s).await.unwrap().into_iter().map(|g| g.0).collect();
    assert_eq!(gens.len(), 5, "{gens:?}");
    let mut referenced = std::collections::HashSet::new();
    for g in &gens {
        referenced.extend(load_manifest(&s, &snapshot_key(*g)).await.unwrap().files.into_iter().map(|e| e.pack));
    }
    let packs = s.list("packs/").await.unwrap();
    assert!(packs.iter().all(|o| referenced.contains(pack_hash_of_key(&o.key).unwrap())));
    s.put("packs/aaaaaaaaaaaaaaaa.pack", vec![0; 10]).await.unwrap();
    let cur = load_manifest(&s, &snapshot_key(gens[0])).await.unwrap();
    let rep = gc(&ctx(&s, a.path(), "Ana", &noprog), &cur).await.unwrap();
    assert_eq!(rep.packs_deleted, 1);

    // --- restaurar una versión anterior y que B la reciba
    let target = gens[3];
    let want = load_manifest(&s, &snapshot_key(target)).await.unwrap();
    let out = restore(&ctx(&s, a.path(), "Ana", &noprog), target).await.unwrap();
    assert_eq!(out.generation, gens[0] + 1);
    pull(&ctx(&s, b.path(), "Beto", &noprog), None).await.unwrap();
    let key = |m: &Manifest| m.files.iter().map(|e| (e.path.clone(), e.hash.clone())).collect::<Vec<_>>();
    assert_eq!(key(&want), tree_hashes(b.path()));

    // --- miembros: ficheros members/ listados, cacheados y con baja del dueño
    {
        use super::presence::*;
        let mf = |id: &str, owner: bool| MemberFile {
            device_id: id.into(),
            name: id.to_uppercase(),
            role: if owner { "owner" } else { "member" }.into(),
            joined_at: Utc::now(),
            last_seen: Utc::now(),
            app_version: "0.3.0".into(),
            os: "linux".into(),
            local_generation: 2,
            hosting: false,
        };
        write_member(&s, &mf("dev-A", true)).await.unwrap();
        write_member(&s, &mf("dev-B", false)).await.unwrap();
        let mut cache = std::collections::HashMap::new();
        let l = list_members(&s, &mut cache).await.unwrap();
        assert_eq!(l.members.len(), 2);
        let me = l.members.iter().find(|m| m.device_id == "dev-B").unwrap();
        assert_eq!(classify(me, Utc::now(), None), Presence::Online);
        assert_eq!(classify(me, Utc::now(), Some("dev-B")), Presence::Hosting);
        remove_member(&s, "dev-B").await.unwrap();
        let l = list_members(&s, &mut cache).await.unwrap();
        assert_eq!((l.members.len(), l.removed.clone()), (1, vec!["dev-B".to_string()]));
        // los GC del mundo no tocan members/
        assert_eq!(s.list("members/").await.unwrap().len(), 2); // A.json + B.removed
    }

    // --- host-info dentro de lock.json: ida y vuelta con ETag y latido que lo conserva
    {
        let _ = s.delete(LOCK_KEY).await;
        let Acquire::Acquired { etag, lock: mut l } = lock::acquire(&s, "dev-A", "Ana", Utc::now(), false, true).await.unwrap() else { panic!() };
        l.host_info = Some(crate::hostinfo::HostInfo {
            host_name: "Ana".into(),
            public_ip: Some("203.0.113.7".into()),
            lan_ips: vec!["192.168.1.20".into()],
            port: 16261,
            udp_port: 16262,
            server_password_required: true,
            public_name: "Mi server".into(),
            upnp_enabled: Some(false),
            steam_hint: crate::hostinfo::STEAM_HINT.into(),
            ready: true,
            upnp_status: Some("ok".into()),
            double_router_suspected: false,
            gateway_external_ip: Some("203.0.113.7".into()),
            cgnat_suspected: false,
            firewall_status: Some("allowed".into()),
            ..Default::default()
        });
        let Beat::Ok(e2) = lock::heartbeat(&s, &mut l, &etag, Utc::now(), true).await.unwrap() else { panic!() };
        let Beat::Ok(_) = lock::heartbeat(&s, &mut l, &e2, Utc::now(), true).await.unwrap() else { panic!() };
        let back = lock::read_lock(&s).await.unwrap().unwrap().0;
        assert_eq!(back.host_info, l.host_info);
        assert_eq!(back.host_info.unwrap().public_ip.as_deref(), Some("203.0.113.7"));
        // liberar con la fuerza del bloqueo propio abandonado
        assert_eq!(lock::force_release(&s, "dev-A", false, false, Utc::now()).await.unwrap(), lock::Forced::Released);
    }

    server.abort();
}
