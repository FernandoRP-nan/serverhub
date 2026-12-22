//! Qué ficheros se sincronizan, escaneo local y caché del índice (ruta -> tamaño, mtime, hash).

use super::repo::LocalEntry;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// ¿Esta ruta relativa (con `/`) pertenece al conjunto sincronizado del servidor `n`?
/// Mismo conjunto que el `.stignore` del modo Syncthing.
pub fn is_synced_path(rel: &str, n: &str) -> bool {
    if rel.is_empty() || n.is_empty() || rel.contains('\\') || rel.contains('\0') || rel.starts_with('/') {
        return false;
    }
    let segs: Vec<&str> = rel.split('/').collect();
    if segs.iter().any(|s| s.is_empty() || *s == "." || *s == ".." || s.contains(':')) {
        return false;
    }
    let player = format!("{n}_player");
    match segs.as_slice() {
        ["Server", name, ..] => name.starts_with(n),
        ["Saves", "Multiplayer", d, _, ..] => *d == n || *d == player,
        ["db", f] => *f == format!("{n}.db"),
        // Minecraft, Bedrock y Terraria: todo cuelga de Worlds/<servidor>.
        ["Worlds", d, rest @ ..] => *d == n && crate::providers::common::is_synced_rel(rest),
        _ => false,
    }
}

/// Entrada de la caché del índice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheEntry(pub u64, pub i64, pub String);

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct IndexCache {
    pub files: HashMap<String, CacheEntry>,
}

impl IndexCache {
    pub fn load(path: &Path) -> IndexCache {
        fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(d) = path.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ScanStats {
    pub files: usize,
    pub hashed: usize,
    pub skipped: usize,
    pub bytes_hashed: u64,
}

pub fn mtime_ns(md: &fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

fn push_tree(base: &Path, dir: &Path, out: &mut Vec<(String, u64, i64)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().to_string();
        let p = e.path();
        if ft.is_dir() {
            push_tree(base, &p, out);
        } else if ft.is_file() {
            if let Ok(md) = e.metadata() {
                let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                let _ = name;
                out.push((rel, md.len(), mtime_ns(&md)));
            }
        }
    }
}

/// Lista (ruta, tamaño, mtime_ns) de los ficheros del conjunto sincronizado.
pub fn list_synced(data_dir: &Path, n: &str) -> Vec<(String, u64, i64)> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(data_dir.join("Server")) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(n) {
                let p = e.path();
                match e.file_type() {
                    Ok(t) if t.is_dir() => push_tree(data_dir, &p, &mut out),
                    Ok(t) if t.is_file() => {
                        if let Ok(md) = e.metadata() {
                            let rel = p.strip_prefix(data_dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                            out.push((rel, md.len(), mtime_ns(&md)));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let mp = data_dir.join("Saves").join("Multiplayer");
    for d in [n.to_string(), format!("{n}_player")] {
        push_tree(data_dir, &mp.join(d), &mut out);
    }
    // Juegos sin Steam: solo mundo, configuración y datos de plugins/mods (nunca programas ni registros).
    let wd = data_dir.join("Worlds").join(n);
    if let Ok(rd) = fs::read_dir(&wd) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => {
                    if crate::providers::common::is_synced_rel(&[name.as_str(), "x"]) {
                        push_tree(data_dir, &p, &mut out);
                    }
                }
                Ok(t) if t.is_file() => {
                    if let Ok(md) = e.metadata() {
                        let rel = p.strip_prefix(data_dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                        out.push((rel, md.len(), mtime_ns(&md)));
                    }
                }
                _ => {}
            }
        }
    }
    let db = data_dir.join("db").join(format!("{n}.db"));
    if let Ok(md) = fs::metadata(&db) {
        if md.is_file() {
            out.push((format!("db/{n}.db"), md.len(), mtime_ns(&md)));
        }
    }
    out.retain(|(rel, _, _)| is_synced_path(rel, n));
    out.sort();
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

pub fn hash_file(p: &Path) -> std::io::Result<String> {
    let mut h = blake3::Hasher::new();
    let f = fs::File::open(p)?;
    h.update_reader(f)?;
    Ok(h.finalize().to_hex().to_string())
}

/// Escanea y calcula hashes en paralelo; reutiliza la caché si (tamaño, mtime) no cambió.
/// Devuelve la lista, la caché nueva y estadísticas.
pub fn scan(data_dir: &Path, n: &str, cache: &IndexCache) -> Result<(Vec<LocalEntry>, IndexCache, ScanStats), String> {
    let listed = list_synced(data_dir, n);
    let results: Vec<Result<(LocalEntry, i64, bool), String>> = listed
        .par_iter()
        .map(|(rel, size, mt)| {
            if let Some(CacheEntry(cs, cm, ch)) = cache.files.get(rel) {
                if cs == size && cm == mt {
                    return Ok((LocalEntry { path: rel.clone(), size: *size, mtime: mt.div_euclid(1_000_000_000), hash: ch.clone() }, *mt, false));
                }
            }
            let p: PathBuf = data_dir.join(rel);
            let hash = hash_file(&p).map_err(|e| format!("{rel}: {e}"))?;
            Ok((LocalEntry { path: rel.clone(), size: *size, mtime: mt.div_euclid(1_000_000_000), hash }, *mt, true))
        })
        .collect();
    let mut entries = Vec::with_capacity(results.len());
    let mut files = HashMap::with_capacity(results.len());
    let mut stats = ScanStats::default();
    for r in results {
        let (e, mt, hashed) = r?;
        stats.files += 1;
        if hashed {
            stats.hashed += 1;
            stats.bytes_hashed += e.size;
        } else {
            stats.skipped += 1;
        }
        files.insert(e.path.clone(), CacheEntry(e.size, mt, e.hash.clone()));
        entries.push(e);
    }
    Ok((entries, IndexCache { files }, stats))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synced_path_rules() {
        let n = "mundo";
        for ok in [
            "Server/mundo.ini",
            "Server/mundo_SandboxVars.lua",
            "Server/mundo_spawnregions.lua",
            "Saves/Multiplayer/mundo/map_t.bin",
            "Saves/Multiplayer/mundo/sub/dir/x",
            "Saves/Multiplayer/mundo_player/p.bin",
            "db/mundo.db",
        ] {
            assert!(is_synced_path(ok, n), "{ok}");
        }
        for bad in [
            "",
            "../x",
            "Server/../x",
            "Server/otro.ini",
            "Saves/Multiplayer/otro/x",
            "Saves/Multiplayer/mundo2/x",
            "Saves/Multiplayer/mundo",
            "db/otro.db",
            "db/mundo.db/x",
            "/etc/passwd",
            "Server/mundo.ini/../../x",
            "Server\\mundo.ini",
            "C:/x",
            ".serverhub/cloud-state.json",
            "Saves/Multiplayer/mundo//x",
        ] {
            assert!(!is_synced_path(bad, n), "{bad}");
        }
    }

    fn write(d: &Path, rel: &str, c: &str) {
        let p = d.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, c).unwrap();
    }

    #[test]
    fn worlds_layout_syncs_world_and_config_but_not_programs() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(r, "Worlds/mc/server.properties", "a");
        write(r, "Worlds/mc/world/level.dat", "l");
        write(r, "Worlds/mc/world_nether/DIM-1/r.mca", "n");
        write(r, "Worlds/mc/plugins/Geyser-Spigot.jar", "jar");
        write(r, "Worlds/mc/plugins/floodgate/key.pem", "k");
        write(r, "Worlds/mc/logs/latest.log", "log");
        write(r, "Worlds/mc/libraries/x.jar", "lib");
        write(r, "Worlds/mc/bedrock_server", "bin");
        write(r, "Worlds/otro/server.properties", "x");
        let (v, _, _) = scan(r, "mc", &IndexCache::default()).unwrap();
        let paths: Vec<&str> = v.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "Worlds/mc/plugins/floodgate/key.pem",
                "Worlds/mc/server.properties",
                "Worlds/mc/world/level.dat",
                "Worlds/mc/world_nether/DIM-1/r.mca"
            ]
        );
        assert!(!is_synced_path("Worlds/otro/server.properties", "mc"));
    }

    #[test]
    fn scan_selects_only_synced_and_cache_skips_hashing() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(r, "Server/mundo.ini", "a");
        write(r, "Server/otro.ini", "x");
        write(r, "Saves/Multiplayer/mundo/map/1.bin", "bbb");
        write(r, "Saves/Multiplayer/mundo_player/p", "c");
        write(r, "Saves/Multiplayer/otro/q", "q");
        write(r, "db/mundo.db", "dd");
        write(r, ".serverhub/state.json", "{}");
        let (v, cache, st) = scan(r, "mundo", &IndexCache::default()).unwrap();
        let paths: Vec<&str> = v.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["Saves/Multiplayer/mundo/map/1.bin", "Saves/Multiplayer/mundo_player/p", "Server/mundo.ini", "db/mundo.db"]
        );
        assert_eq!((st.hashed, st.skipped), (4, 0));
        // segunda pasada: todo sale de la caché
        let (v2, cache2, st2) = scan(r, "mundo", &cache).unwrap();
        assert_eq!((st2.hashed, st2.skipped), (0, 4));
        assert_eq!(v, v2);
        // una modificación (tamaño distinto) solo rehace ese fichero
        write(r, "Server/mundo.ini", "aaaa");
        let (v3, _, st3) = scan(r, "mundo", &cache2).unwrap();
        assert_eq!((st3.hashed, st3.skipped), (1, 3));
        assert_ne!(v3.iter().find(|e| e.path == "Server/mundo.ini").unwrap().hash, v[2].hash);
        // la caché se guarda y se recarga
        let cp = r.join(".serverhub/idx.json");
        cache2.save(&cp).unwrap();
        assert_eq!(IndexCache::load(&cp).files.len(), 4);
    }
}
