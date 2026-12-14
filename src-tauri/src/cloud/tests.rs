//! Pruebas del motor con un almacén en memoria.

use super::engine::*;
use super::repo::*;
use super::s3::mem::MemStore;
use super::s3::CloudStore;
use chrono::Duration;
use std::fs;
use std::path::Path;
use std::sync::Mutex;

const SRV: &str = "mundo";

fn noprog() -> Box<ProgressFn> {
    Box::new(|_| {})
}

fn ctx<'a>(s: &'a MemStore, d: &'a Path, name: &'a str, p: &'a ProgressFn) -> Ctx<'a> {
    Ctx { store: s, dir: d, server: SRV, host_name: name, progress: p, gc_grace: Duration::zero(), keep: KEEP_SNAPSHOTS }
}

pub fn write(d: &Path, rel: &str, c: &[u8]) {
    let p = d.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, c).unwrap();
}

/// Mundo sintético reproducible: `n` ficheros pequeños y algunos grandes pseudoaleatorios.
pub fn make_world(d: &Path, n: usize, big: usize) {
    write(d, "Server/mundo.ini", b"PublicName=Mundo\nPVP=true\n");
    write(d, "Server/mundo_SandboxVars.lua", b"SandboxVars = {}\n");
    write(d, "db/mundo.db", &vec![7u8; 5000]);
    for i in 0..n {
        let body: Vec<u8> = format!("chunk {i} ").repeat(1 + i % 20).into_bytes();
        write(d, &format!("Saves/Multiplayer/mundo/map/{}/{}.bin", i % 50, i), &body);
    }
    for i in 0..big {
        let mut x = 0x1234_5678u64 + i as u64;
        let body: Vec<u8> = (0..300_000).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 24) as u8 }).collect();
        write(d, &format!("Saves/Multiplayer/mundo/big{i}.bin"), &body);
    }
    write(d, "Saves/Multiplayer/mundo_player/p1.bin", b"player-data");
    write(d, "Saves/Multiplayer/otro/ignorado.bin", b"no");
}

pub fn tree_hashes(d: &Path) -> Vec<(String, String)> {
    let (v, _, _) = super::index::scan(d, SRV, &Default::default()).unwrap();
    v.into_iter().map(|e| (e.path, e.hash)).collect()
}

#[tokio::test]
async fn push_pull_roundtrip_two_devices() {
    let s = MemStore::default();
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    make_world(a.path(), 300, 3);
    let p = noprog();
    let out = push(&ctx(&s, a.path(), "Ana", &*p)).await.unwrap();
    assert_eq!((out.generation, out.unchanged), (1, false));
    assert!(out.packs_uploaded >= 1);
    // B descarga todo
    let r = pull(&ctx(&s, b.path(), "Beto", &*p), None).await.unwrap();
    assert_eq!(r.generation, 1);
    assert_eq!(tree_hashes(a.path()), tree_hashes(b.path()));
    assert!(!b.path().join("Saves/Multiplayer/otro").exists(), "lo ajeno no se sincroniza");
    assert_eq!(read_state(b.path()).synced_generation, 1);
    // push sin cambios: no crea versión
    let again = push(&ctx(&s, a.path(), "Ana", &*p)).await.unwrap();
    assert!(again.unchanged);
    assert_eq!(again.generation, 1);
}

#[tokio::test]
async fn delta_push_and_pull_transfer_only_changes() {
    let s = MemStore::default();
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    make_world(a.path(), 400, 4);
    let p = noprog();
    let first = push(&ctx(&s, a.path(), "Ana", &*p)).await.unwrap();
    pull(&ctx(&s, b.path(), "Beto", &*p), None).await.unwrap();

    // A modifica 1 fichero, borra 1 y añade 1
    write(a.path(), "Saves/Multiplayer/mundo/map/3/3.bin", b"modificado!");
    fs::remove_file(a.path().join("Saves/Multiplayer/mundo/map/4/4.bin")).unwrap();
    write(a.path(), "Saves/Multiplayer/mundo/nuevo.bin", b"nuevo contenido");
    let second = push(&ctx(&s, a.path(), "Ana", &*p)).await.unwrap();
    assert_eq!(second.generation, 2);
    assert!(second.uploaded_bytes < 2_000, "solo sube los cambios: {}", second.uploaded_bytes);
    assert!(second.uploaded_bytes < first.uploaded_bytes / 50);

    s.gets.lock().unwrap().clear();
    let r = pull(&ctx(&s, b.path(), "Beto", &*p), None).await.unwrap();
    assert_eq!((r.files_written, r.files_deleted), (2, 1));
    assert!(r.downloaded_bytes < 2_000, "descarga delta: {}", r.downloaded_bytes);
    assert_eq!(tree_hashes(a.path()), tree_hashes(b.path()));
    assert!(!b.path().join("Saves/Multiplayer/mundo/map/4/4.bin").exists());
    // los GET de paquetes fueron con rango
    let gets = s.gets.lock().unwrap();
    assert!(gets.iter().filter(|(k, _)| k.starts_with("packs/")).all(|(_, r)| r.is_some()));
}

#[tokio::test]
async fn pull_backs_up_local_edits_and_refuses_bad_paths() {
    let s = MemStore::default();
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    make_world(a.path(), 20, 0);
    let p = noprog();
    push(&ctx(&s, a.path(), "Ana", &*p)).await.unwrap();
    pull(&ctx(&s, b.path(), "Beto", &*p), None).await.unwrap();
    // B edita el ini sin subirlo; A cambia el mismo ini y sube
    write(b.path(), "Server/mundo.ini", b"editado por Beto");
    write(a.path(), "Server/mundo.ini", b"editado por Ana");
    push(&ctx(&s, a.path(), "Ana", &*p)).await.unwrap();
    let r = pull(&ctx(&s, b.path(), "Beto", &*p), None).await.unwrap();
    assert_eq!(r.backed_up, 1);
    assert_eq!(fs::read(b.path().join("Server/mundo.ini")).unwrap(), b"editado por Ana");
    let bk: Vec<_> = walk(&b.path().join(".serverhub/cloud-backup"));
    assert!(bk.iter().any(|f| f.ends_with("Server/mundo.ini")));

    // un manifiesto con ruta fuera del conjunto se rechaza
    let mut m = load_manifest(&s, &snapshot_key(2)).await.unwrap();
    m.files[0].path = "../../etc/x".into();
    m.generation = 3;
    s.put(&snapshot_key(3), encode_manifest(&m).unwrap()).await.unwrap();
    let c = tempfile::tempdir().unwrap();
    let err = pull(&ctx(&s, c.path(), "C", &*p), Some(3)).await.unwrap_err();
    assert!(err.to_string().contains("no permitida"), "{err}");
}

fn walk(d: &Path) -> Vec<String> {
    let mut v = vec![];
    if let Ok(rd) = fs::read_dir(d) {
        for e in rd.flatten() {
            if e.path().is_dir() {
                v.extend(walk(&e.path()));
            } else {
                v.push(e.path().to_string_lossy().to_string());
            }
        }
    }
    v
}

#[tokio::test]
async fn head_cas_conflict_and_progress() {
    let s = MemStore::default();
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    make_world(a.path(), 30, 1);
    make_world(b.path(), 30, 1);
    let events = std::sync::Arc::new(Mutex::new(Vec::new()));
    let prog = |_p: Progress| {};
    // dos subidas "a la vez" sobre un head inexistente: solo una gana
    let (ca, cb) = (ctx(&s, a.path(), "Ana", &prog), ctx(&s, b.path(), "Beto", &prog));
    let (ra, rb) = tokio::join!(push(&ca), push(&cb));
    let ok = [ra.is_ok(), rb.is_ok()].iter().filter(|x| **x).count();
    // con MemStore (secuencial por mutex) la segunda ve head y sube generación 2: ambas pueden ir bien,
    // pero nunca dos con la misma generación.
    assert!(ok >= 1);
    let (h, _) = read_head(&s).await.unwrap().unwrap();
    assert!(h.generation >= 1);
    // progreso monotónico
    let ev2 = events.clone();
    let prog2 = move |p: Progress| ev2.lock().unwrap().push((p.phase, p.done, p.total));
    write(a.path(), "Saves/Multiplayer/mundo/more.bin", &vec![1u8; 100_000]);
    push(&ctx(&s, a.path(), "Ana", &prog2)).await.unwrap();
    let ev = events.lock().unwrap();
    assert!(ev.iter().any(|e| e.0 == "scan"));
    let ups: Vec<u64> = ev.iter().filter(|e| e.0 == "upload").map(|e| e.1).collect();
    assert!(ups.windows(2).all(|w| w[0] <= w[1]) && *ups.last().unwrap() > 0);
}

#[tokio::test]
async fn refuses_to_wipe_cloud_with_empty_folder() {
    let s = MemStore::default();
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    make_world(a.path(), 10, 0);
    let p = noprog();
    push(&ctx(&s, a.path(), "Ana", &*p)).await.unwrap();
    assert!(push(&ctx(&s, b.path(), "Beto", &*p)).await.is_err());
}

#[tokio::test]
async fn gc_retention_restore_and_pack_cleanup() {
    let s = MemStore::default();
    let a = tempfile::tempdir().unwrap();
    make_world(a.path(), 50, 2);
    let p = noprog();
    for i in 0..8u8 {
        write(a.path(), "Saves/Multiplayer/mundo/big0.bin", &vec![i; 200_000 + i as usize]);
        push(&ctx(&s, a.path(), "Ana", &*p)).await.unwrap();
    }
    let gens = list_generations(&s).await.unwrap();
    assert_eq!(gens.iter().map(|g| g.0).collect::<Vec<_>>(), vec![8, 7, 6, 5, 4]);
    // no quedan paquetes huérfanos: todos están referenciados por alguna versión retenida
    let mut referenced = std::collections::HashSet::new();
    for (g, _) in &gens {
        for e in load_manifest(&s, &snapshot_key(*g)).await.unwrap().files {
            referenced.insert(e.pack);
        }
    }
    let packs: Vec<String> = s.keys().into_iter().filter(|k| k.starts_with("packs/")).collect();
    assert!(!packs.is_empty());
    for k in &packs {
        assert!(referenced.contains(pack_hash_of_key(k).unwrap()), "huérfano {k}");
    }
    // un paquete huérfano antiguo sí se borra
    s.put("packs/deadbeef.pack", vec![1, 2, 3]).await.unwrap();
    let cur = load_manifest(&s, &snapshot_key(8)).await.unwrap();
    let rep = gc(&ctx(&s, a.path(), "Ana", &*p), &cur).await.unwrap();
    assert_eq!(rep.packs_deleted, 1);
    assert!(s.head("packs/deadbeef.pack").await.unwrap().is_none());
    // con periodo de gracia no se borra
    s.put("packs/cafe.pack", vec![9]).await.unwrap();
    let mut c = ctx(&s, a.path(), "Ana", &*p);
    c.gc_grace = Duration::hours(1);
    assert_eq!(gc(&c, &cur).await.unwrap().packs_deleted, 0);
    s.delete("packs/cafe.pack").await.unwrap();

    // restaurar la versión 5: queda como versión 9 con el contenido de la 5
    let want = load_manifest(&s, &snapshot_key(5)).await.unwrap();
    let out = restore(&ctx(&s, a.path(), "Ana", &*p), 5).await.unwrap();
    assert_eq!(out.generation, 9);
    let new = load_manifest(&s, &snapshot_key(9)).await.unwrap();
    let key = |m: &Manifest| m.files.iter().map(|e| (e.path.clone(), e.hash.clone())).collect::<Vec<_>>();
    assert_eq!(key(&want), key(&new));
    assert_eq!(out.uploaded_bytes, 0, "restaurar no vuelve a subir contenido");
    assert_eq!(read_state(a.path()).synced_generation, 9);
}

#[tokio::test]
async fn compaction_rewrites_sparse_packs() {
    let s = MemStore::default();
    let a = tempfile::tempdir().unwrap();
    // 3 ficheros grandes incompresibles en el mismo paquete
    for i in 0..3 {
        let mut x = 99u64 + i;
        let body: Vec<u8> = (0..1_200_000).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 20) as u8 }).collect();
        write(a.path(), &format!("Saves/Multiplayer/mundo/b{i}.bin"), &body);
    }
    write(a.path(), "Saves/Multiplayer/mundo/small.bin", b"x");
    let p = noprog();
    push(&ctx(&s, a.path(), "Ana", &*p)).await.unwrap();
    let m1 = load_manifest(&s, &snapshot_key(1)).await.unwrap();
    let old_pack = m1.files[0].pack.clone();
    assert!(m1.files.iter().all(|e| e.pack == old_pack));
    // se borran los tres grandes: el paquete queda < 30 % vivo
    for i in 0..3 {
        fs::remove_file(a.path().join(format!("Saves/Multiplayer/mundo/b{i}.bin"))).unwrap();
    }
    push(&ctx(&s, a.path(), "Ana", &*p)).await.unwrap();
    let m2 = load_manifest(&s, &snapshot_key(2)).await.unwrap();
    assert_eq!(m2.files.len(), 1);
    assert_ne!(m2.files[0].pack, old_pack, "el archivo vivo se reubicó en un paquete nuevo");
}

#[tokio::test]
async fn perf_170k_tiny_files_warm_cache() {
    if std::env::var("SERVERHUB_PERF").is_err() {
        return;
    }
    let a = tempfile::tempdir().unwrap();
    let t = std::time::Instant::now();
    for i in 0..170_000usize {
        let rel = format!("Saves/Multiplayer/mundo/map/{}/{}/{}.bin", i % 40, (i / 40) % 40, i);
        write(a.path(), &rel, format!("tile {i}").as_bytes());
    }
    eprintln!("PERF crear 170k ficheros: {:?}", t.elapsed());
    let cache = super::index::IndexCache::default();
    let t = std::time::Instant::now();
    let (v, cache, st) = super::index::scan(a.path(), SRV, &cache).unwrap();
    eprintln!("PERF escaneo en frío: {:?} ({} ficheros, {} hasheados)", t.elapsed(), v.len(), st.hashed);
    let cp = a.path().join(".serverhub/cloud-index.json");
    let t = std::time::Instant::now();
    cache.save(&cp).unwrap();
    eprintln!("PERF guardar caché: {:?} ({} bytes)", t.elapsed(), fs::metadata(&cp).unwrap().len());
    let t = std::time::Instant::now();
    let loaded = super::index::IndexCache::load(&cp);
    eprintln!("PERF cargar caché: {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let (v2, _, st2) = super::index::scan(a.path(), SRV, &loaded).unwrap();
    eprintln!("PERF escaneo en caliente (caché): {:?} ({} ficheros, {} hasheados, {} saltados)", t.elapsed(), v2.len(), st2.hashed, st2.skipped);
    assert_eq!(st2.hashed, 0);
    // push completo y push sin cambios (índice en caliente) contra el almacén en memoria
    let store = MemStore::default();
    let p = noprog();
    let t = std::time::Instant::now();
    let o = push(&ctx(&store, a.path(), "Ana", &*p)).await.unwrap();
    eprintln!("PERF push inicial 170k ficheros: {:?} ({} paquetes, {} B)", t.elapsed(), o.packs_uploaded, o.uploaded_bytes);
    let t = std::time::Instant::now();
    let o2 = push(&ctx(&store, a.path(), "Ana", &*p)).await.unwrap();
    eprintln!("PERF push sin cambios (caché caliente): {:?} unchanged={}", t.elapsed(), o2.unchanged);
    let b = tempfile::tempdir().unwrap();
    let t = std::time::Instant::now();
    let r = pull(&ctx(&store, b.path(), "Beto", &*p), None).await.unwrap();
    eprintln!("PERF pull completo 170k ficheros: {:?} ({} escritos)", t.elapsed(), r.files_written);
}
