//! Formato del repositorio en la nube: paquetes, manifiestos, head y bloqueo.
//!
//! ```text
//! <prefijo>/packs/<blake3>.pack          contenidos zstd concatenados (inmutables)
//! <prefijo>/snapshots/<generación>.json.zst
//! <prefijo>/head.json                    {generation, snapshot} (solo se cambia con put_if_match)
//! <prefijo>/lock.json                    bloqueo de anfitrión
//! ```

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const HEAD_KEY: &str = "head.json";
pub const LOCK_KEY: &str = "lock.json";
pub const MEMBERS_PREFIX: &str = "members/";
/// Tamaño objetivo de cada paquete (bytes comprimidos).
pub const PACK_TARGET: usize = 32 * 1024 * 1024;
pub const ZSTD_LEVEL: i32 = 3;

pub fn pack_key(hash: &str) -> String {
    format!("packs/{hash}.pack")
}
pub fn snapshot_key(generation: u64) -> String {
    format!("snapshots/{generation}.json.zst")
}
/// Generación contenida en una clave `snapshots/<n>.json.zst`.
pub fn snapshot_generation(key: &str) -> Option<u64> {
    key.strip_prefix("snapshots/")?.strip_suffix(".json.zst")?.parse().ok()
}
pub fn pack_hash_of_key(key: &str) -> Option<&str> {
    key.strip_prefix("packs/")?.strip_suffix(".pack")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    /// Segundos Unix.
    pub mtime: i64,
    /// blake3 del contenido sin comprimir (hex).
    pub hash: String,
    /// blake3 del paquete que lo contiene.
    pub pack: String,
    pub offset: u64,
    pub len: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub generation: u64,
    pub created_at: DateTime<Utc>,
    pub host_name: String,
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub generation: u64,
    pub snapshot: String,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub host_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudLock {
    pub host_device_id: String,
    pub host_name: String,
    pub started_at: DateTime<Utc>,
    pub heartbeat_at: DateTime<Utc>,
    /// Cómo unirse al servidor mientras corre (los `lock.json` antiguos no lo traen).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_info: Option<crate::hostinfo::HostInfo>,
}

pub fn encode_manifest(m: &Manifest) -> Result<Vec<u8>, String> {
    let json = serde_json::to_vec(m).map_err(|e| e.to_string())?;
    zstd::bulk::compress(&json, ZSTD_LEVEL).map_err(|e| e.to_string())
}

pub fn decode_manifest(b: &[u8]) -> Result<Manifest, String> {
    let mut json = Vec::new();
    {
        use std::io::Read;
        zstd::stream::read::Decoder::new(b)
            .and_then(|mut d| d.read_to_end(&mut json))
            .map_err(|e| format!("Manifiesto ilegible: {e}"))?;
    }
    serde_json::from_slice(&json).map_err(|e| format!("Manifiesto ilegible: {e}"))
}

pub fn compress(data: &[u8]) -> Result<Vec<u8>, String> {
    zstd::bulk::compress(data, ZSTD_LEVEL).map_err(|e| e.to_string())
}

/// Descomprime y verifica tamaño y hash.
pub fn decompress_verified(data: &[u8], e: &FileEntry) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut out = Vec::with_capacity(e.size as usize);
    zstd::stream::read::Decoder::new(data)
        .and_then(|mut d| d.read_to_end(&mut out))
        .map_err(|er| format!("{}: contenido dañado ({er})", e.path))?;
    if out.len() as u64 != e.size || blake3::hash(&out).to_hex().as_str() != e.hash {
        return Err(format!("{}: la verificación del contenido falló", e.path));
    }
    Ok(out)
}

pub fn hash_hex(b: &[u8]) -> String {
    blake3::hash(b).to_hex().to_string()
}

// ---------- paquetes ----------

/// Contenido ya comprimido de un archivo, listo para meter en un paquete.
pub struct Packed {
    pub hash: String,
    pub data: Vec<u8>,
}

/// Un paquete terminado: `hash` es el blake3 de `bytes`.
pub struct Pack {
    pub hash: String,
    pub bytes: Vec<u8>,
    /// (hash de contenido, offset, longitud) por cada archivo único.
    pub items: Vec<(String, u64, u64)>,
}

/// Reparte contenidos comprimidos en paquetes de ~`target` bytes.
pub fn build_packs(items: Vec<Packed>, target: usize) -> Vec<Pack> {
    let mut packs = Vec::new();
    let mut buf: Vec<u8> = Vec::new();
    let mut cur: Vec<(String, u64, u64)> = Vec::new();
    let flush = |buf: &mut Vec<u8>, cur: &mut Vec<(String, u64, u64)>, packs: &mut Vec<Pack>| {
        if cur.is_empty() {
            return;
        }
        let bytes = std::mem::take(buf);
        packs.push(Pack { hash: hash_hex(&bytes), bytes, items: std::mem::take(cur) });
    };
    for p in items {
        if !buf.is_empty() && buf.len() + p.data.len() > target {
            flush(&mut buf, &mut cur, &mut packs);
        }
        cur.push((p.hash, buf.len() as u64, p.data.len() as u64));
        buf.extend_from_slice(&p.data);
    }
    flush(&mut buf, &mut cur, &mut packs);
    packs
}

// ---------- diferencias ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEntry {
    pub path: String,
    pub size: u64,
    pub mtime: i64,
    pub hash: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub added: Vec<String>,
    pub modified: Vec<String>,
    pub deleted: Vec<String>,
    pub unchanged: usize,
}

impl Diff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.modified.is_empty() && self.deleted.is_empty()
    }
}

/// Compara el estado local con un manifiesto (por hash).
pub fn diff(base: &[FileEntry], local: &[LocalEntry]) -> Diff {
    let b: HashMap<&str, &FileEntry> = base.iter().map(|e| (e.path.as_str(), e)).collect();
    let l: HashMap<&str, &LocalEntry> = local.iter().map(|e| (e.path.as_str(), e)).collect();
    let mut d = Diff::default();
    for e in local {
        match b.get(e.path.as_str()) {
            None => d.added.push(e.path.clone()),
            Some(x) if x.hash != e.hash => d.modified.push(e.path.clone()),
            Some(_) => d.unchanged += 1,
        }
    }
    for e in base {
        if !l.contains_key(e.path.as_str()) {
            d.deleted.push(e.path.clone());
        }
    }
    d.added.sort();
    d.modified.sort();
    d.deleted.sort();
    d
}

/// Junta rangos contiguos (o casi) de un mismo paquete para pedirlos de una vez.
/// Entrada: (offset, len) de cada archivo. Salida: (inicio, fin_exclusivo, índices de entrada).
pub fn merge_ranges(items: &[(u64, u64)], max_gap: u64, max_span: u64) -> Vec<(u64, u64, Vec<usize>)> {
    let mut idx: Vec<usize> = (0..items.len()).collect();
    idx.sort_by_key(|&i| items[i].0);
    let mut out: Vec<(u64, u64, Vec<usize>)> = Vec::new();
    for i in idx {
        let (off, len) = items[i];
        let end = off + len;
        match out.last_mut() {
            Some(last) if off <= last.1 + max_gap && end.max(last.1) - last.0 <= max_span => {
                last.1 = last.1.max(end);
                last.2.push(i);
            }
            _ => out.push((off, end, vec![i])),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packed(path: &str, content: &[u8]) -> Packed {
        let _ = path;
        Packed { hash: hash_hex(content), data: compress(content).unwrap() }
    }
    fn entry_for(p: &Packed, pack: &Pack) -> FileEntry {
        let (_, off, len) = pack.items.iter().find(|(h, _, _)| *h == p.hash).unwrap().clone();
        FileEntry { path: "a".into(), size: 4, mtime: 5, hash: p.hash.clone(), pack: pack.hash.clone(), offset: off, len }
    }

    #[test]
    fn pack_roundtrip_with_ranged_extraction() {
        let contents: Vec<Vec<u8>> = (0..50u8)
            .map(|i| (0..(100 + i as usize * 37)).map(|j| (j as u8).wrapping_mul(i).wrapping_add(i)).collect())
            .collect();
        let items: Vec<Packed> = contents.iter().enumerate().map(|(i, c)| packed(&format!("f{i}"), c)).collect();
        let metas: Vec<(String, u64, String)> = contents.iter().enumerate().map(|(i, c)| (format!("f{i}"), c.len() as u64, items[i].hash.clone())).collect();
        let packs = build_packs(items, 2000); // fuerza varios paquetes
        assert!(packs.len() > 3);
        assert_eq!(packs.iter().map(|p| p.items.len()).sum::<usize>(), 50);
        for pack in &packs {
            assert_eq!(pack.hash, hash_hex(&pack.bytes));
        }
        for (i, (path, size, hash)) in metas.iter().enumerate() {
            let pack = packs.iter().find(|p| p.items.iter().any(|(h, _, _)| h == hash)).unwrap();
            let (_, off, len) = pack.items.iter().find(|(h, _, _)| h == hash).unwrap();
            // extracción por rango: solo esos bytes
            let slice = &pack.bytes[*off as usize..(*off + *len) as usize];
            let e = FileEntry { path: path.clone(), size: *size, mtime: 0, hash: hash.clone(), pack: pack.hash.clone(), offset: *off, len: *len };
            assert_eq!(decompress_verified(slice, &e).unwrap(), contents[i]);
        }
        // hash incorrecto => error
        let pack = &packs[0];
        let (h, off, len) = pack.items[0].clone();
        let bad = FileEntry { path: "x".into(), size: 1, mtime: 0, hash: h, pack: pack.hash.clone(), offset: off, len };
        assert!(decompress_verified(&pack.bytes[off as usize..(off + len) as usize], &bad).is_err());
    }

    #[test]
    fn manifest_roundtrip_and_keys() {
        let p = packed("a", b"hola");
        let packs = build_packs(vec![packed("a", b"hola")], PACK_TARGET);
        let m = Manifest {
            generation: 7,
            created_at: Utc::now(),
            host_name: "Ana".into(),
            files: vec![entry_for(&p, &packs[0])],
        };
        let b = encode_manifest(&m).unwrap();
        assert_eq!(decode_manifest(&b).unwrap(), m);
        assert_eq!(snapshot_generation(&snapshot_key(12)), Some(12));
        assert_eq!(snapshot_generation("snapshots/x.json.zst"), None);
        assert_eq!(pack_hash_of_key(&pack_key("abc")), Some("abc"));
    }

    fn fe(path: &str, hash: &str) -> FileEntry {
        FileEntry { path: path.into(), size: 1, mtime: 0, hash: hash.into(), pack: "p".into(), offset: 0, len: 1 }
    }
    fn le(path: &str, hash: &str) -> LocalEntry {
        LocalEntry { path: path.into(), size: 1, mtime: 0, hash: hash.into() }
    }

    #[test]
    fn manifest_diff_add_modify_delete() {
        let base = vec![fe("a", "1"), fe("b", "2"), fe("c", "3")];
        let local = vec![le("a", "1"), le("b", "22"), le("d", "4")];
        let d = diff(&base, &local);
        assert_eq!(d.added, vec!["d"]);
        assert_eq!(d.modified, vec!["b"]);
        assert_eq!(d.deleted, vec!["c"]);
        assert_eq!(d.unchanged, 1);
        assert!(diff(&base, &[le("a", "1"), le("b", "2"), le("c", "3")]).is_empty());
    }

    #[test]
    fn range_merging() {
        // tres contiguos + uno lejano
        let items = [(0, 10), (10, 10), (20, 5), (1_000_000, 10)];
        let m = merge_ranges(&items, 100, 1 << 20);
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].0, m[0].1), (0, 25));
        assert_eq!(m[0].2, vec![0, 1, 2]);
        assert_eq!((m[1].0, m[1].1), (1_000_000, 1_000_010));
        // el tope de tamaño parte el rango
        let m = merge_ranges(&items, 100, 15);
        assert_eq!(m.len(), 3);
    }
}
