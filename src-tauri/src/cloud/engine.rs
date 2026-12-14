//! Subida (push), descarga (pull), restauración y limpieza (GC) del repositorio en la nube.

use super::index::{self, is_synced_path, mtime_ns, IndexCache};
use super::repo::*;
use super::s3::{CloudError, CloudStore};
use chrono::{Duration as CDuration, Utc};
use futures_util::stream::{self, StreamExt};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

#[derive(Debug)]
pub enum EngErr {
    Cloud(CloudError),
    /// Otro dispositivo cambió la nube mientras tanto.
    Conflict(String),
    Local(String),
}

impl fmt::Display for EngErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngErr::Cloud(e) => write!(f, "{e}"),
            EngErr::Conflict(m) | EngErr::Local(m) => write!(f, "{m}"),
        }
    }
}
impl From<CloudError> for EngErr {
    fn from(e: CloudError) -> Self {
        EngErr::Cloud(e)
    }
}
impl From<String> for EngErr {
    fn from(e: String) -> Self {
        EngErr::Local(e)
    }
}
impl EngErr {
    /// ¿Merece la pena reintentar sin intervención del usuario?
    pub fn is_transient(&self) -> bool {
        matches!(self, EngErr::Cloud(e) if e.is_transient())
    }
}
type ER<T> = Result<T, EngErr>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Progress {
    /// "scan" | "upload" | "download" | "cleanup"
    pub phase: &'static str,
    pub done: u64,
    pub total: u64,
}

pub type ProgressFn = dyn Fn(Progress) + Send + Sync;

pub struct Ctx<'a> {
    pub store: &'a dyn CloudStore,
    pub dir: &'a Path,
    pub server: &'a str,
    pub host_name: &'a str,
    pub progress: &'a ProgressFn,
    /// Un paquete sin referencias más joven que esto no se borra.
    pub gc_grace: CDuration,
    /// Cuántas versiones se conservan.
    pub keep: usize,
}

pub const KEEP_SNAPSHOTS: usize = 5;
const WAVE_BYTES: u64 = 128 * 1024 * 1024;
const UPLOAD_PARALLEL: usize = 4;
const DOWNLOAD_PARALLEL: usize = 8;
const MERGE_GAP: u64 = 64 * 1024;
const MERGE_SPAN: u64 = 32 * 1024 * 1024;
const MIN_DEAD_FOR_COMPACT: u64 = 1024 * 1024;
const COMPACT_RATIO: f64 = 0.30;

// ---------- estado local ----------

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct LocalState {
    #[serde(default)]
    pub synced_generation: u64,
}

fn meta(dir: &Path) -> PathBuf {
    dir.join(".serverhub")
}
fn state_path(dir: &Path) -> PathBuf {
    meta(dir).join("cloud-state.json")
}
fn index_path(dir: &Path) -> PathBuf {
    meta(dir).join("cloud-index.json")
}
fn base_path(dir: &Path) -> PathBuf {
    meta(dir).join("cloud-base.json.zst")
}

pub fn read_state(dir: &Path) -> LocalState {
    std::fs::read(state_path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn write_state(dir: &Path, s: &LocalState) -> Result<(), String> {
    std::fs::create_dir_all(meta(dir)).map_err(|e| e.to_string())?;
    std::fs::write(state_path(dir), serde_json::to_vec(s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
fn read_base(dir: &Path) -> Option<Manifest> {
    decode_manifest(&std::fs::read(base_path(dir)).ok()?).ok()
}
fn write_base(dir: &Path, m: &Manifest) -> Result<(), String> {
    std::fs::create_dir_all(meta(dir)).map_err(|e| e.to_string())?;
    std::fs::write(base_path(dir), encode_manifest(m)?).map_err(|e| e.to_string())
}

// ---------- remoto ----------

pub async fn read_head(store: &dyn CloudStore) -> ER<Option<(Head, String)>> {
    match store.get(HEAD_KEY, None).await {
        Ok(o) => {
            let h: Head = serde_json::from_slice(&o.bytes).map_err(|e| EngErr::Local(format!("head.json ilegible: {e}")))?;
            Ok(Some((h, o.etag)))
        }
        Err(CloudError::NotFound) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub async fn load_manifest(store: &dyn CloudStore, key: &str) -> ER<Manifest> {
    let o = store.get(key, None).await?;
    Ok(decode_manifest(&o.bytes)?)
}

/// Versiones disponibles en la nube (de la más nueva a la más vieja).
pub async fn list_generations(store: &dyn CloudStore) -> ER<Vec<(u64, chrono::DateTime<Utc>)>> {
    let mut v: Vec<(u64, chrono::DateTime<Utc>)> = store
        .list("snapshots/")
        .await?
        .into_iter()
        .filter_map(|o| Some((snapshot_generation(&o.key)?, o.last_modified.unwrap_or_else(Utc::now))))
        .collect();
    v.sort_by_key(|g| std::cmp::Reverse(g.0));
    Ok(v)
}

async fn base_for_head(ctx: &Ctx<'_>, h: &Head) -> ER<Manifest> {
    if let Some(b) = read_base(ctx.dir) {
        if b.generation == h.generation {
            return Ok(b);
        }
    }
    load_manifest(ctx.store, &h.snapshot).await
}

// ---------- push ----------

#[derive(Debug, Default, Clone)]
pub struct GcReport {
    pub snapshots_deleted: usize,
    pub packs_deleted: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PushOutcome {
    pub generation: u64,
    /// No había cambios: no se creó una versión nueva.
    pub unchanged: bool,
    pub uploaded_bytes: u64,
    pub packs_uploaded: usize,
    pub files: usize,
    pub gc: GcReport,
}

type Loc = (String, u64, u64);
type Written = (String, u64, i64, String);

struct Wave {
    items: Vec<(String, u64, i64, String)>,
    bytes: u64,
}

fn waves(items: Vec<(String, u64, i64, String)>) -> Vec<Wave> {
    let mut out: Vec<Wave> = Vec::new();
    for it in items {
        match out.last_mut() {
            Some(w) if w.bytes + it.1 <= WAVE_BYTES => {
                w.bytes += it.1;
                w.items.push(it);
            }
            _ => out.push(Wave { bytes: it.1, items: vec![it] }),
        }
    }
    out
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> ER<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| EngErr::Local(format!("tarea interrumpida: {e}")))?
        .map_err(EngErr::Local)
}

pub async fn push(ctx: &Ctx<'_>) -> ER<PushOutcome> {
    push_with(ctx, None).await
}

/// `extra`: otra versión cuyos contenidos se pueden reutilizar sin subirlos (restauraciones).
pub async fn push_with(ctx: &Ctx<'_>, extra: Option<&Manifest>) -> ER<PushOutcome> {
    let head = read_head(ctx.store).await?;
    let base = match &head {
        Some((h, _)) => base_for_head(ctx, h).await?,
        None => Manifest { generation: 0, created_at: Utc::now(), host_name: String::new(), files: vec![] },
    };
    (ctx.progress)(Progress { phase: "scan", done: 0, total: 0 });
    let (dir, server) = (ctx.dir.to_path_buf(), ctx.server.to_string());
    let (local, newcache, _stats) = blocking(move || {
        let cache = IndexCache::load(&index_path(&dir));
        index::scan(&dir, &server, &cache)
    })
    .await?;
    if local.is_empty() && !base.files.is_empty() {
        return Err(EngErr::Local(
            "La carpeta del mundo está vacía; no se sube para no borrar el mundo guardado en la nube".into(),
        ));
    }
    if local.is_empty() {
        return Err(EngErr::Local("No hay archivos del mundo que subir".into()));
    }

    // Paquetes casi vacíos: sus archivos vivos se vuelven a subir (compactación).
    let sparse: HashSet<String> = if base.files.is_empty() {
        HashSet::new()
    } else {
        let sizes: HashMap<String, u64> = ctx
            .store
            .list("packs/")
            .await?
            .into_iter()
            .filter_map(|o| Some((pack_hash_of_key(&o.key)?.to_string(), o.size)))
            .collect();
        // Vivo = lo que seguirá referenciando la versión nueva (archivos que no cambian).
        let still: HashMap<&str, &str> = local.iter().map(|l| (l.path.as_str(), l.hash.as_str())).collect();
        let mut live: HashMap<&str, u64> = HashMap::new();
        for e in &base.files {
            if still.get(e.path.as_str()) == Some(&e.hash.as_str()) {
                *live.entry(e.pack.as_str()).or_default() += e.len;
            }
        }
        live.into_iter()
            .filter_map(|(p, l)| {
                let size = *sizes.get(p)?;
                let dead = size.saturating_sub(l);
                (dead >= MIN_DEAD_FOR_COMPACT && (l as f64) / (size as f64) < COMPACT_RATIO).then(|| p.to_string())
            })
            .collect()
    };

    let d = diff(&base.files, &local);
    let base_by_path: HashMap<&str, &FileEntry> = base.files.iter().map(|e| (e.path.as_str(), e)).collect();
    let local_paths: HashSet<&str> = local.iter().map(|e| e.path.as_str()).collect();
    let compact_needed = base.files.iter().any(|e| sparse.contains(&e.pack) && local_paths.contains(e.path.as_str()));
    if d.is_empty() && !compact_needed {
        if let Some((h, _)) = &head {
            let (dir, nc) = (ctx.dir.to_path_buf(), newcache);
            let m = base.clone();
            let g = h.generation;
            blocking(move || {
                nc.save(&index_path(&dir))?;
                write_base(&dir, &m)?;
                write_state(&dir, &LocalState { synced_generation: g })
            })
            .await?;
            return Ok(PushOutcome { generation: g, unchanged: true, uploaded_bytes: 0, packs_uploaded: 0, files: local.len(), gc: GcReport::default() });
        }
    }

    // Contenidos reutilizables de la base (por hash), salvo los de paquetes dispersos.
    let mut reuse: HashMap<&str, Loc> = HashMap::new();
    for e in &base.files {
        if !sparse.contains(&e.pack) {
            reuse.entry(e.hash.as_str()).or_insert((e.pack.clone(), e.offset, e.len));
        }
    }
    if let Some(x) = extra {
        for e in &x.files {
            reuse.entry(e.hash.as_str()).or_insert((e.pack.clone(), e.offset, e.len));
        }
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let mut to_upload: Vec<(String, u64, i64, String)> = Vec::new();
    for e in &local {
        if reuse.contains_key(e.hash.as_str()) || !seen.insert(e.hash.as_str()) {
            continue;
        }
        to_upload.push((e.path.clone(), e.size, e.mtime, e.hash.clone()));
    }
    let total: u64 = to_upload.iter().map(|x| x.1).sum();
    let mut done = 0u64;
    let mut uploaded_bytes = 0u64;
    let mut packs_uploaded = 0usize;
    let mut locs: HashMap<String, Loc> = HashMap::new();
    (ctx.progress)(Progress { phase: "upload", done, total });
    for w in waves(to_upload) {
        let dir = ctx.dir.to_path_buf();
        let wbytes = w.bytes;
        let packs = blocking(move || {
            let items: Vec<Packed> = w
                .items
                .par_iter()
                .map(|(path, _size, _mtime, hash)| {
                    let data = std::fs::read(dir.join(path)).map_err(|e| format!("{path}: {e}"))?;
                    if hash_hex(&data) != *hash {
                        return Err(format!("{path}: cambió mientras se subía; vuelve a intentarlo"));
                    }
                    Ok(Packed { hash: hash.clone(), data: compress(&data)? })
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(build_packs(items, PACK_TARGET))
        })
        .await?;
        for p in &packs {
            for (h, off, len) in &p.items {
                locs.insert(h.clone(), (p.hash.clone(), *off, *len));
            }
        }
        uploaded_bytes += packs.iter().map(|p| p.bytes.len() as u64).sum::<u64>();
        packs_uploaded += packs.len();
        let results: Vec<Result<(), CloudError>> = stream::iter(packs)
            .map(|p| async move { ctx.store.put(&pack_key(&p.hash), p.bytes).await.map(|_| ()) })
            .buffer_unordered(UPLOAD_PARALLEL)
            .collect()
            .await;
        for r in results {
            r?;
        }
        done += wbytes;
        (ctx.progress)(Progress { phase: "upload", done, total });
    }

    let mut files = Vec::with_capacity(local.len());
    for e in &local {
        let (pack, offset, len) = match base_by_path.get(e.path.as_str()) {
            Some(b) if b.hash == e.hash && !sparse.contains(&b.pack) => (b.pack.clone(), b.offset, b.len),
            _ => reuse
                .get(e.hash.as_str())
                .or_else(|| locs.get(&e.hash))
                .cloned()
                .ok_or_else(|| EngErr::Local(format!("{}: sin ubicación en la nube", e.path)))?,
        };
        files.push(FileEntry { path: e.path.clone(), size: e.size, mtime: e.mtime, hash: e.hash.clone(), pack, offset, len });
    }
    let generation = head.as_ref().map(|(h, _)| h.generation).unwrap_or(0) + 1;
    let manifest = Manifest { generation, created_at: Utc::now(), host_name: ctx.host_name.to_string(), files };
    let skey = snapshot_key(generation);
    match ctx.store.put_if_none_match(&skey, encode_manifest(&manifest)?).await {
        Ok(_) => {}
        Err(CloudError::PreconditionFailed) => {
            // Restos de un intento nuestro anterior que no llegó a publicar el head: se sobrescribe.
            // Si el head ya alcanzó esa generación, otro se nos adelantó.
            if let Some((h, _)) = read_head(ctx.store).await? {
                if h.generation >= generation {
                    return Err(EngErr::Conflict(
                        "Otra persona subió una versión nueva del mundo mientras tú subías la tuya. No se pisó nada: tus cambios siguen en este PC.".into(),
                    ));
                }
            }
            ctx.store.put(&skey, encode_manifest(&manifest)?).await?;
        }
        Err(e) => return Err(e.into()),
    }
    let new_head = Head {
        generation,
        snapshot: skey,
        updated_at: Some(manifest.created_at),
        host_name: Some(ctx.host_name.to_string()),
    };
    let hb = serde_json::to_vec(&new_head).map_err(|e| EngErr::Local(e.to_string()))?;
    let cas = match &head {
        Some((_, etag)) => ctx.store.put_if_match(HEAD_KEY, hb, etag).await,
        None => ctx.store.put_if_none_match(HEAD_KEY, hb).await,
    };
    match cas {
        Ok(_) => {}
        Err(CloudError::PreconditionFailed) => {
            return Err(EngErr::Conflict(
                "Otra persona subió una versión nueva del mundo mientras tú subías la tuya. No se pisó nada: tus cambios siguen en este PC.".into(),
            ))
        }
        Err(e) => return Err(e.into()),
    }
    {
        let (dir, m) = (ctx.dir.to_path_buf(), manifest.clone());
        blocking(move || {
            newcache.save(&index_path(&dir))?;
            write_base(&dir, &m)?;
            write_state(&dir, &LocalState { synced_generation: m.generation })
        })
        .await?;
    }
    let gc = match gc(ctx, &manifest).await {
        Ok(r) => r,
        Err(e) => GcReport { error: Some(e.to_string()), ..Default::default() },
    };
    Ok(PushOutcome { generation, unchanged: false, uploaded_bytes, packs_uploaded, files: manifest.files.len(), gc })
}

// ---------- GC ----------

/// Conserva las últimas `keep` versiones y borra el resto de versiones y los paquetes sin referencias.
pub async fn gc(ctx: &Ctx<'_>, current: &Manifest) -> ER<GcReport> {
    let gens = list_generations(ctx.store).await?;
    let keep: Vec<u64> = gens.iter().map(|g| g.0).take(ctx.keep).collect();
    let mut referenced: HashSet<String> = current.files.iter().map(|e| e.pack.clone()).collect();
    for g in &keep {
        if *g == current.generation {
            continue;
        }
        // Si no se puede leer una versión retenida, no se borra nada.
        let m = load_manifest(ctx.store, &snapshot_key(*g)).await?;
        referenced.extend(m.files.iter().map(|e| e.pack.clone()));
    }
    let mut rep = GcReport::default();
    for (g, _) in gens.iter().filter(|g| !keep.contains(&g.0)) {
        ctx.store.delete(&snapshot_key(*g)).await?;
        rep.snapshots_deleted += 1;
    }
    let now = Utc::now();
    for o in ctx.store.list("packs/").await? {
        let Some(h) = pack_hash_of_key(&o.key) else { continue };
        if referenced.contains(h) {
            continue;
        }
        let old_enough = o.last_modified.map(|t| now - t >= ctx.gc_grace).unwrap_or(false);
        if old_enough {
            ctx.store.delete(&o.key).await?;
            rep.packs_deleted += 1;
        }
    }
    Ok(rep)
}

// ---------- pull ----------

#[derive(Debug, Clone)]
pub struct PullOutcome {
    pub generation: u64,
    pub files_written: usize,
    pub files_deleted: usize,
    pub downloaded_bytes: u64,
    pub backed_up: usize,
}

struct DlTask {
    pack: String,
    start: u64,
    end: u64,
    entries: Vec<FileEntry>,
}

fn validate_manifest(m: &Manifest, server: &str) -> Result<(), String> {
    let mut seen = HashSet::new();
    for e in &m.files {
        if !is_synced_path(&e.path, server) {
            return Err(format!("La nube contiene una ruta no permitida ({}); no se descarga", e.path));
        }
        if !seen.insert(e.path.as_str()) {
            return Err(format!("Ruta repetida en la nube: {}", e.path));
        }
    }
    Ok(())
}

/// Descarga la versión más reciente (`target` = None) o una concreta.
pub async fn pull(ctx: &Ctx<'_>, target: Option<u64>) -> ER<PullOutcome> {
    let manifest = match target {
        Some(g) => load_manifest(ctx.store, &snapshot_key(g)).await.map_err(|e| match e {
            EngErr::Cloud(CloudError::NotFound) => EngErr::Local(format!("La versión {g} ya no existe en la nube")),
            o => o,
        })?,
        None => {
            let (h, _) = read_head(ctx.store).await?.ok_or_else(|| EngErr::Local("La nube todavía no tiene ningún mundo".into()))?;
            load_manifest(ctx.store, &h.snapshot).await?
        }
    };
    validate_manifest(&manifest, ctx.server)?;
    (ctx.progress)(Progress { phase: "scan", done: 0, total: 0 });
    let (dir, server) = (ctx.dir.to_path_buf(), ctx.server.to_string());
    let (local, mut cache, _) = blocking(move || {
        let cache = IndexCache::load(&index_path(&dir));
        index::scan(&dir, &server, &cache)
    })
    .await?;
    let local_hash: HashMap<&str, &str> = local.iter().map(|e| (e.path.as_str(), e.hash.as_str())).collect();
    let base = read_base(ctx.dir);
    let base_hash: HashMap<&str, &str> =
        base.as_ref().map(|b| b.files.iter().map(|e| (e.path.as_str(), e.hash.as_str())).collect()).unwrap_or_default();
    let remote: HashMap<&str, &FileEntry> = manifest.files.iter().map(|e| (e.path.as_str(), e)).collect();

    let need: Vec<&FileEntry> =
        manifest.files.iter().filter(|e| local_hash.get(e.path.as_str()).copied() != Some(e.hash.as_str())).collect();
    let deletes: Vec<&str> = local.iter().map(|e| e.path.as_str()).filter(|p| !remote.contains_key(p)).collect();

    // Copia de seguridad de lo que el usuario cambió en local y se va a pisar o borrar.
    let stamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let backup_root = meta(ctx.dir).join("cloud-backup").join(&stamp);
    let mut backed_up = 0usize;
    for p in need.iter().map(|e| e.path.as_str()).chain(deletes.iter().copied()) {
        if let Some(lh) = local_hash.get(p) {
            if base_hash.get(p) != Some(lh) {
                let dst = backup_root.join(p);
                if let Some(par) = dst.parent() {
                    std::fs::create_dir_all(par).map_err(|e| EngErr::Local(e.to_string()))?;
                }
                std::fs::copy(ctx.dir.join(p), &dst).map_err(|e| EngErr::Local(format!("copia de seguridad de {p}: {e}")))?;
                backed_up += 1;
            }
        }
    }

    // Plan de descargas: por paquete, rangos contiguos fusionados.
    let mut by_pack: HashMap<&str, Vec<&FileEntry>> = HashMap::new();
    for e in &need {
        by_pack.entry(e.pack.as_str()).or_default().push(e);
    }
    let mut tasks: Vec<DlTask> = Vec::new();
    for (pack, es) in by_pack {
        let items: Vec<(u64, u64)> = es.iter().map(|e| (e.offset, e.len)).collect();
        for (start, end, idx) in merge_ranges(&items, MERGE_GAP, MERGE_SPAN) {
            tasks.push(DlTask { pack: pack.to_string(), start, end, entries: idx.into_iter().map(|i| es[i].clone()).collect() });
        }
    }
    let total: u64 = need.iter().map(|e| e.size).sum();
    let done = AtomicU64::new(0);
    (ctx.progress)(Progress { phase: "download", done: 0, total });
    let tmp_dir = meta(ctx.dir).join("cloud-tmp");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).map_err(|e| EngErr::Local(e.to_string()))?;
    let mut downloaded_bytes = 0u64;
    let mut written: Vec<Written> = Vec::new();
    {
        let results: Vec<ER<(u64, Vec<Written>)>> = stream::iter(tasks)
            .map(|t| {
                let (dir, tmp, done) = (ctx.dir.to_path_buf(), tmp_dir.clone(), &done);
                async move {
                    let obj = ctx.store.get(&pack_key(&t.pack), Some((t.start, t.end - 1))).await?;
                    if obj.bytes.len() as u64 != t.end - t.start {
                        return Err(EngErr::Local(format!("Descarga incompleta del paquete {}", &t.pack[..t.pack.len().min(8)])));
                    }
                    let n = obj.bytes.len() as u64;
                    let out = blocking(move || write_entries(&dir, &tmp, &obj.bytes, t.start, &t.entries)).await?;
                    let size: u64 = out.iter().map(|x| x.1).sum();
                    let d = done.fetch_add(size, Ordering::Relaxed) + size;
                    (ctx.progress)(Progress { phase: "download", done: d, total });
                    Ok((n, out))
                }
            })
            .buffer_unordered(DOWNLOAD_PARALLEL)
            .collect()
            .await;
        for r in results {
            let (n, out) = r?;
            downloaded_bytes += n;
            written.extend(out);
        }
    }
    let _ = std::fs::remove_dir_all(&tmp_dir);

    // Borrados dentro del conjunto sincronizado.
    (ctx.progress)(Progress { phase: "cleanup", done: 0, total: 0 });
    let mut deleted = 0usize;
    for p in &deletes {
        if !is_synced_path(p, ctx.server) {
            continue;
        }
        let path = ctx.dir.join(p);
        if std::fs::remove_file(&path).is_ok() {
            deleted += 1;
            cache.files.remove(*p);
            let mut parent = path.parent().map(Path::to_path_buf);
            while let Some(pd) = parent {
                let rel = pd.strip_prefix(ctx.dir).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                if rel.is_empty() || !is_synced_path(&format!("{rel}/x"), ctx.server) || std::fs::remove_dir(&pd).is_err() {
                    break;
                }
                parent = pd.parent().map(Path::to_path_buf);
            }
        }
    }
    for (path, size, mt, hash) in &written {
        cache.files.insert(path.clone(), index::CacheEntry(*size, *mt, hash.clone()));
    }
    let (dir, m) = (ctx.dir.to_path_buf(), manifest.clone());
    let files_written = written.len();
    blocking(move || {
        cache.save(&index_path(&dir))?;
        write_base(&dir, &m)?;
        write_state(&dir, &LocalState { synced_generation: m.generation })
    })
    .await?;
    (ctx.progress)(Progress { phase: "download", done: total, total });
    Ok(PullOutcome { generation: manifest.generation, files_written, files_deleted: deleted, downloaded_bytes, backed_up })
}

/// Descomprime las entradas de un rango descargado y las escribe de forma atómica.
fn write_entries(
    dir: &Path,
    tmp_dir: &Path,
    bytes: &[u8],
    start: u64,
    entries: &[FileEntry],
) -> Result<Vec<Written>, String> {
    entries
        .par_iter()
        .map(|e| {
            let a = (e.offset - start) as usize;
            let slice = bytes.get(a..a + e.len as usize).ok_or("rango fuera de lo descargado")?;
            let data = decompress_verified(slice, e)?;
            let tmp = tmp_dir.join(format!("{}-{}", &e.hash[..16], uuid::Uuid::new_v4().simple()));
            std::fs::write(&tmp, &data).map_err(|er| format!("{}: {er}", e.path))?;
            let mt = UNIX_EPOCH + Duration::from_secs(e.mtime.max(0) as u64);
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&tmp) {
                let _ = f.set_modified(mt);
            }
            let dst = dir.join(&e.path);
            if let Some(p) = dst.parent() {
                std::fs::create_dir_all(p).map_err(|er| format!("{}: {er}", e.path))?;
            }
            std::fs::rename(&tmp, &dst).map_err(|er| format!("{}: {er}", e.path))?;
            let md = std::fs::metadata(&dst).map_err(|er| er.to_string())?;
            Ok((e.path.clone(), e.size, mtime_ns(&md), e.hash.clone()))
        })
        .collect()
}

/// Restaurar una versión anterior: se descarga esa versión y se vuelve a publicar como versión nueva.
pub async fn restore(ctx: &Ctx<'_>, generation: u64) -> ER<PushOutcome> {
    pull(ctx, Some(generation)).await?;
    let target = load_manifest(ctx.store, &snapshot_key(generation)).await?;
    push_with(ctx, Some(&target)).await
}
