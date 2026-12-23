//! Instalación de servidores que no usan Steam: Minecraft (Java, Paper, Geyser/Floodgate, Bedrock),
//! Terraria y tModLoader. Descarga la versión más reciente desde la fuente oficial, la extrae en la
//! carpeta de la instalación y deja una marca (`.serverhub-install.json`) con la versión y el Java que hace falta.
//! También obtiene (o descarga) el Java adecuado para los servidores que lo usan.

use crate::models::Installation;
use crate::steam::UpdateStatus;
use crate::util::serverhub_root;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

pub const MARKER: &str = ".serverhub-install.json";
const UA: &str = "ServerHub (gestor de servidores de juegos)";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    pub version: String,
    /// Versión mayor de Java que necesita (0 = no usa Java).
    #[serde(default)]
    pub java_major: u32,
}

pub fn read_marker(install: &Path) -> Option<Marker> {
    serde_json::from_slice(&std::fs::read(install.join(MARKER)).ok()?).ok()
}

fn write_marker(install: &Path, m: &Marker) -> Result<(), String> {
    std::fs::write(install.join(MARKER), serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

// ---------- qué se instala ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Servidor vanilla de Mojang (`snapshot` = última instantánea). `ver` fija la versión de Minecraft.
    JavaVanilla { snapshot: bool, ver: Option<String> },
    /// Paper; con `bedrock` añade Geyser y Floodgate (jugadores de Bedrock en el servidor de Java).
    JavaPaper { bedrock: bool, ver: Option<String> },
    /// Cargadores de mods de Java (`ver` = versión de Minecraft; `None` = la más nueva que admite el cargador).
    Fabric { ver: Option<String> },
    Forge { ver: Option<String> },
    NeoForge { ver: Option<String> },
    Bedrock { preview: bool },
    Terraria,
    TModLoader,
}

/// Una rama de Minecraft Java puede llevar la versión: `fabric:1.20.1` → («fabric», Some(«1.20.1»)).
pub fn split_branch(branch: &str) -> (&str, Option<&str>) {
    match branch.split_once(':') {
        Some((b, v)) if !v.trim().is_empty() => (b, Some(v.trim())),
        Some((b, _)) => (b, None),
        None => (branch, None),
    }
}

pub fn kind_of(provider: &str, branch: &str) -> Option<Kind> {
    let (base, ver) = split_branch(branch);
    let ver = ver.map(str::to_string);
    Some(match (provider, base) {
        ("minecraft", "snapshot") => Kind::JavaVanilla { snapshot: true, ver: None },
        ("minecraft", "paper") => Kind::JavaPaper { bedrock: false, ver },
        ("minecraft", "mixed") => Kind::JavaPaper { bedrock: true, ver },
        ("minecraft", "fabric") => Kind::Fabric { ver },
        ("minecraft", "forge") => Kind::Forge { ver },
        ("minecraft", "neoforge") => Kind::NeoForge { ver },
        ("minecraft", _) => Kind::JavaVanilla { snapshot: false, ver },
        ("minecraft-bedrock", "preview") => Kind::Bedrock { preview: true },
        ("minecraft-bedrock", _) => Kind::Bedrock { preview: false },
        ("terraria", "tmodloader") => Kind::TModLoader,
        ("terraria", _) => Kind::Terraria,
        _ => return None,
    })
}

fn kind(inst: &Installation) -> Result<Kind, String> {
    kind_of(&inst.provider, &inst.branch).ok_or_else(|| format!("Juego sin instalador: {}", inst.provider))
}

/// Versión instalada (solo si la instalación terminó).
pub fn installed_version(path: &Path) -> Option<String> {
    read_marker(path).map(|m| m.version)
}

// ---------- red ----------

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(UA)
        .connect_timeout(std::time::Duration::from_secs(20))
        .timeout(std::time::Duration::from_secs(60 * 30))
        .build()
        .map_err(|e| e.to_string())
}

async fn get_json(url: &str) -> Result<serde_json::Value, String> {
    let r = client()?.get(url).send().await.map_err(|e| format!("No se pudo conectar con {url}: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("{url} respondió {}", r.status()));
    }
    r.json().await.map_err(|e| format!("Respuesta no válida de {url}: {e}"))
}

async fn download(url: &str, dest: &Path, label: &str, on_line: &mut impl FnMut(String, Option<f32>)) -> Result<(), String> {
    use std::io::Write;
    let mut r = client()?.get(url).send().await.map_err(|e| format!("No se pudo descargar {label}: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("No se pudo descargar {label}: {} ({url})", r.status()));
    }
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let total = r.content_length();
    let mut f = std::fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let (mut got, mut last) = (0u64, 0u64);
    on_line(format!("[ServerHub] Descargando {label}..."), Some(0.0));
    while let Some(chunk) = r.chunk().await.map_err(|e| format!("Se cortó la descarga de {label}: {e}"))? {
        f.write_all(&chunk).map_err(|e| e.to_string())?;
        got += chunk.len() as u64;
        if got - last > 1_500_000 {
            last = got;
            if let Some(t) = total.filter(|t| *t > 0) {
                let pct = (got as f32 / t as f32 * 100.0).min(100.0);
                on_line(format!("[ServerHub] Descargando {label}: {pct:.0} %"), Some(pct));
            }
        }
    }
    f.flush().map_err(|e| e.to_string())?;
    Ok(())
}

// ---------- extracción ----------

/// Une `rel` a `base` rechazando rutas absolutas o con `..`.
fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = base.to_path_buf();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

/// Extrae un zip; `map` convierte el nombre de cada entrada en su ruta relativa de destino (`None` = omitir).
pub fn extract_zip(archive: &Path, dest: &Path, map: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    let f = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("Archivo zip no válido: {e}"))?;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        let name = e.name().replace('\\', "/");
        let Some(rel) = map(&name) else { continue };
        if rel.is_empty() {
            continue;
        }
        let Some(out) = safe_join(dest, &rel) else { continue };
        if e.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(d) = out.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let mut w = std::fs::File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        std::io::copy(&mut e, &mut w).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if let Some(mode) = e.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode & 0o777));
        }
    }
    Ok(())
}

/// Igual que `extract_zip`, para `.tar.gz`.
pub fn extract_targz(archive: &Path, dest: &Path, map: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    let f = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut t = tar::Archive::new(flate2::read::GzDecoder::new(f));
    t.set_preserve_permissions(true);
    for e in t.entries().map_err(|e| e.to_string())? {
        let mut e = e.map_err(|e| e.to_string())?;
        if !(e.header().entry_type().is_file() || e.header().entry_type().is_dir()) {
            continue;
        }
        let name = e.path().map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        let Some(rel) = map(&name) else { continue };
        if rel.is_empty() {
            continue;
        }
        let Some(out) = safe_join(dest, &rel) else { continue };
        if e.header().entry_type().is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(d) = out.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        e.unpack(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    Ok(())
}

/// Quita los `n` primeros componentes de una ruta de archivo.
pub fn strip_components(name: &str, n: usize) -> Option<String> {
    let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
    (parts.len() > n).then(|| parts[n..].join("/"))
}

fn exec_bit(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(md) = std::fs::metadata(p) {
            let mut perm = md.permissions();
            perm.set_mode(perm.mode() | 0o755);
            let _ = std::fs::set_permissions(p, perm);
        }
    }
    #[cfg(not(unix))]
    let _ = p;
}

// ---------- versiones ----------

/// Compara «1.21.4» con «1.21.10» numéricamente.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let nums = |s: &str| -> Vec<u64> { s.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect() };
    nums(a).cmp(&nums(b))
}

fn os_arch() -> (&'static str, &'static str) {
    let os = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "mac" } else { "linux" };
    let arch = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x64" };
    (os, arch)
}

#[derive(Debug, Clone)]
struct Plan {
    /// Cadena que se compara para saber si hay algo nuevo.
    version: String,
    java_major: u32,
    /// (etiqueta, url, nombre de archivo) de cada descarga.
    files: Vec<Download>,
}

#[derive(Debug, Clone)]
struct Download {
    label: String,
    url: String,
    file: String,
}

/// Datos de una versión de Minecraft según Mojang: (id, url del servidor, Java mayor).
async fn mojang_version(snapshot: bool, wanted: Option<&str>) -> Result<(String, Option<String>, u32), String> {
    let m = get_json("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json").await?;
    let id = match wanted {
        Some(w) => w.to_string(),
        None => m["latest"][if snapshot { "snapshot" } else { "release" }].as_str().ok_or("Mojang no indicó la última versión")?.to_string(),
    };
    let url = m["versions"]
        .as_array()
        .and_then(|v| v.iter().find(|x| x["id"] == id.as_str()))
        .and_then(|x| x["url"].as_str())
        .ok_or_else(|| format!("Mojang no conoce la versión {id}"))?;
    let v = get_json(url).await?;
    let java = v["javaVersion"]["majorVersion"].as_u64().unwrap_or(21) as u32;
    Ok((id, v["downloads"]["server"]["url"].as_str().map(str::to_string), java))
}

/// Versiones de Paper de la más nueva a la más antigua (acepta lista o mapa de listas; ignora preliminares).
pub fn paper_versions(v: &serde_json::Value) -> Vec<String> {
    fn collect(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|x| collect(x, out)),
            serde_json::Value::Object(o) => {
                if let Some(id) = o.get("version").and_then(|x| x.get("id")).and_then(|x| x.as_str()) {
                    out.push(id.to_string());
                } else {
                    o.values().for_each(|x| collect(x, out));
                }
            }
            _ => {}
        }
    }
    let mut all = Vec::new();
    collect(&v["versions"], &mut all);
    all.retain(|s| s.chars().all(|c| c.is_ascii_digit() || c == '.') && s.contains('.'));
    all.sort_by(|a, b| version_cmp(b, a));
    all.dedup();
    all
}

/// La compilación más nueva marcada STABLE de una lista de compilaciones de Paper (más nuevas primero).
pub fn stable_build(builds: &serde_json::Value) -> Option<&serde_json::Value> {
    builds.as_array()?.iter().find(|b| b["channel"] == "STABLE")
}

async fn paper_plan(bedrock: bool, wanted: Option<&str>) -> Result<Plan, String> {
    let (mc, build) = if let Some(mc) = wanted {
        let b = get_json(&format!("https://fill.papermc.io/v3/projects/paper/versions/{mc}/builds")).await
            .map_err(|_| format!("Paper no tiene la versión {mc}"))?;
        let pick = stable_build(&b).or_else(|| b.as_array().and_then(|a| a.first())).cloned().ok_or_else(|| format!("Paper no tiene compilaciones para {mc}"))?;
        (mc.to_string(), pick)
    } else {
        let p = get_json("https://fill.papermc.io/v3/projects/paper").await?;
        let versions = paper_versions(&p);
        if versions.is_empty() {
            return Err("Paper no indicó versiones".into());
        }
        // La versión más nueva con una compilación estable; si ninguna lo es, la última compilación de la más nueva.
        let mut picked: Option<(String, serde_json::Value)> = None;
        for mc in versions.iter().take(8) {
            let b = get_json(&format!("https://fill.papermc.io/v3/projects/paper/versions/{mc}/builds")).await?;
            if let Some(st) = stable_build(&b) {
                picked = Some((mc.clone(), st.clone()));
                break;
            }
        }
        match picked {
            Some(x) => x,
            None => {
                let mc = versions[0].clone();
                let b = get_json(&format!("https://fill.papermc.io/v3/projects/paper/versions/{mc}/builds/latest")).await?;
                (mc, b)
            }
        }
    };
    let url = build["downloads"]["server:default"]["url"].as_str().ok_or("Paper no indicó la descarga")?.to_string();
    let n = build["id"].as_u64().unwrap_or(0);
    let (_, _, java) = mojang_version(false, Some(&mc)).await.unwrap_or((mc.clone(), None, 21));
    let mut version = format!("{mc}-{n}");
    let mut files = vec![Download { label: format!("Paper {mc}"), url, file: "server.jar".into() }];
    if bedrock {
        for (proj, file) in [("geyser", "plugins/Geyser-Spigot.jar"), ("floodgate", "plugins/floodgate-spigot.jar")] {
            let b = get_json(&format!("https://download.geysermc.org/v2/projects/{proj}/versions/latest/builds/latest")).await?;
            let n = b["build"].as_u64().unwrap_or(0);
            version.push_str(&format!("+{proj}{n}"));
            files.push(Download {
                label: if proj == "geyser" { "Geyser".into() } else { "Floodgate".into() },
                url: format!("https://download.geysermc.org/v2/projects/{proj}/versions/latest/builds/latest/downloads/spigot"),
                file: file.into(),
            });
        }
    }
    Ok(Plan { version, java_major: norm_java(java.max(17)), files })
}

/// Mojang pide Java 16 para 1.17; Java 17 también sirve y es el que se descarga.
fn norm_java(j: u32) -> u32 {
    if j == 16 { 17 } else { j }
}

/// Versiones mínimas de Minecraft que ServerHub sabe instalar con cada cargador.
const FORGE_MIN: &str = "1.17.1";
const NEOFORGE_MIN: &str = "1.20.2";

/// Versiones estables de Fabric (la más nueva primero), según `meta.fabricmc.net/v2/versions/game`.
pub fn fabric_games(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter(|x| x["stable"].as_bool().unwrap_or(false)).filter_map(|x| x["version"].as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// La primera entrada estable de una lista de Fabric (cargador o instalador).
pub fn fabric_stable(v: &serde_json::Value) -> Option<String> {
    v.as_array()?.iter().find(|x| x["stable"].as_bool().unwrap_or(false))?["version"].as_str().map(str::to_string)
}

/// Forge: (versión de Minecraft, versión de Forge) por cada Minecraft compatible, la más nueva primero.
/// Usa la «recomendada» y, si no la hay, la «latest».
pub fn forge_versions(promos: &serde_json::Value) -> Vec<(String, String)> {
    let Some(map) = promos["promos"].as_object() else { return vec![] };
    let mut mcs: Vec<String> = map.keys().filter_map(|k| k.rsplit_once('-').map(|(mc, _)| mc.to_string())).collect();
    mcs.sort();
    mcs.dedup();
    mcs.retain(|mc| mc.chars().all(|c| c.is_ascii_digit() || c == '.') && version_cmp(mc, FORGE_MIN) != std::cmp::Ordering::Less);
    mcs.sort_by(|a, b| version_cmp(b, a));
    mcs.into_iter()
        .filter_map(|mc| {
            let f = map.get(&format!("{mc}-recommended")).or_else(|| map.get(&format!("{mc}-latest")))?.as_str()?.to_string();
            Some((mc, f))
        })
        .collect()
}

/// Versión de Minecraft de una versión de NeoForge: 21.1.172 → 1.21.1, 20.4.237 → 1.20.4, 21.0.5 → 1.21.
/// Las prelanzamientos («-beta») no cuentan.
pub fn neoforge_mc(v: &str) -> Option<String> {
    if v.contains('-') {
        return None;
    }
    let mut it = v.split('.');
    let major: u32 = it.next()?.parse().ok()?;
    let minor: u32 = it.next()?.parse().ok()?;
    it.next()?;
    Some(if major >= 26 { format!("{major}.{minor}") } else if minor == 0 { format!("1.{major}") } else { format!("1.{major}.{minor}") })
}

/// NeoForge: (Minecraft, NeoForge) con la última versión de NeoForge de cada Minecraft, la más nueva primero.
pub fn neoforge_versions(list: &serde_json::Value) -> Vec<(String, String)> {
    let mut best: Vec<(String, String)> = Vec::new();
    for v in list["versions"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
        let Some(mc) = neoforge_mc(v) else { continue };
        if version_cmp(&mc, NEOFORGE_MIN) == std::cmp::Ordering::Less {
            continue;
        }
        match best.iter_mut().find(|(m, _)| *m == mc) {
            Some(e) => {
                if version_cmp(v, &e.1) == std::cmp::Ordering::Greater {
                    e.1 = v.to_string();
                }
            }
            None => best.push((mc, v.to_string())),
        }
    }
    best.sort_by(|a, b| version_cmp(&b.0, &a.0));
    best
}

async fn fabric_plan(wanted: Option<&str>) -> Result<Plan, String> {
    let games = fabric_games(&get_json("https://meta.fabricmc.net/v2/versions/game").await?);
    let mc = match wanted {
        Some(w) if games.iter().any(|g| g == w) => w.to_string(),
        Some(w) => return Err(format!("Fabric no admite Minecraft {w}")),
        None => games.first().cloned().ok_or("Fabric no indicó versiones")?,
    };
    let loader = fabric_stable(&get_json("https://meta.fabricmc.net/v2/versions/loader").await?).ok_or("Fabric no indicó el cargador")?;
    let installer = fabric_stable(&get_json("https://meta.fabricmc.net/v2/versions/installer").await?).ok_or("Fabric no indicó el instalador")?;
    let (_, _, java) = mojang_version(false, Some(&mc)).await.unwrap_or((mc.clone(), None, 21));
    Ok(Plan {
        version: format!("{mc}-fabric{loader}"),
        java_major: norm_java(java),
        files: vec![Download {
            label: format!("Fabric {mc}"),
            url: format!("https://meta.fabricmc.net/v2/versions/loader/{mc}/{loader}/{installer}/server/jar"),
            file: "server.jar".into(),
        }],
    })
}

async fn forge_plan(wanted: Option<&str>) -> Result<Plan, String> {
    let promos = get_json("https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json").await?;
    let all = forge_versions(&promos);
    let (mc, fv) = match wanted {
        Some(w) => all.iter().find(|(m, _)| m == w).cloned().ok_or_else(|| format!("ServerHub instala Forge desde Minecraft {FORGE_MIN}; no hay Forge para {w}"))?,
        None => all.first().cloned().ok_or("Forge no indicó versiones")?,
    };
    let (_, _, java) = mojang_version(false, Some(&mc)).await.unwrap_or((mc.clone(), None, 21));
    let full = format!("{mc}-{fv}");
    Ok(Plan {
        version: format!("{mc}-forge{fv}"),
        java_major: norm_java(java),
        files: vec![Download {
            label: format!("Forge {full}"),
            url: format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{full}/forge-{full}-installer.jar"),
            file: "installer.jar".into(),
        }],
    })
}

async fn neoforge_plan(wanted: Option<&str>) -> Result<Plan, String> {
    let list = get_json("https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge").await?;
    let all = neoforge_versions(&list);
    let (mc, nv) = match wanted {
        Some(w) => all.iter().find(|(m, _)| m == w).cloned().ok_or_else(|| format!("ServerHub instala NeoForge desde Minecraft {NEOFORGE_MIN}; no hay NeoForge para {w}"))?,
        None => all.first().cloned().ok_or("NeoForge no indicó versiones")?,
    };
    let (_, _, java) = mojang_version(false, Some(&mc)).await.unwrap_or((mc.clone(), None, 21));
    Ok(Plan {
        version: format!("{mc}-neoforge{nv}"),
        java_major: norm_java(java),
        files: vec![Download {
            label: format!("NeoForge {nv}"),
            url: format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{nv}/neoforge-{nv}-installer.jar"),
            file: "installer.jar".into(),
        }],
    })
}

/// Versiones de Minecraft entre las que se puede elegir para una rama (la más nueva primero).
/// Vacío = la rama no permite elegir (se usa siempre la última).
pub async fn list_versions(provider: &str, branch: &str) -> Result<Vec<String>, String> {
    if provider != "minecraft" {
        return Ok(vec![]);
    }
    Ok(match split_branch(branch).0 {
        "snapshot" => vec![],
        "paper" | "mixed" => paper_versions(&get_json("https://fill.papermc.io/v3/projects/paper").await?),
        "fabric" => fabric_games(&get_json("https://meta.fabricmc.net/v2/versions/game").await?),
        "forge" => forge_versions(&get_json("https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json").await?).into_iter().map(|x| x.0).collect(),
        "neoforge" => neoforge_versions(&get_json("https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge").await?).into_iter().map(|x| x.0).collect(),
        _ => {
            let m = get_json("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json").await?;
            m["versions"].as_array().into_iter().flatten().filter(|v| v["type"] == "release").filter_map(|v| v["id"].as_str().map(str::to_string)).collect()
        }
    })
}

/// Descarga de Bedrock: nombre de la entrada para este sistema y versión sacada del nombre del zip.
pub fn bedrock_pick(links: &serde_json::Value, preview: bool) -> Option<(String, String)> {
    let ty = format!(
        "serverBedrock{}{}",
        if preview { "Preview" } else { "" },
        if cfg!(windows) { "Windows" } else { "Linux" }
    );
    let url = links["result"]["links"].as_array()?.iter().find(|l| l["downloadType"] == ty.as_str())?["downloadUrl"].as_str()?.to_string();
    let file = url.rsplit('/').next()?;
    let ver = file.strip_suffix(".zip").unwrap_or(file).rsplit("server-").next()?.to_string();
    Some((ver, url))
}

async fn bedrock_plan(preview: bool) -> Result<Plan, String> {
    let links = get_json("https://net-secondary.web.minecraft-services.net/api/v1.0/download/links").await?;
    let (version, url) = bedrock_pick(&links, preview).ok_or("Mojang no ofrece el servidor de Bedrock para este sistema")?;
    Ok(Plan { version: version.clone(), java_major: 0, files: vec![Download { label: format!("Bedrock {version}"), url, file: "bedrock.zip".into() }] })
}

/// Mayor número de `terraria-server-NNNN.zip` en la lista de la web oficial.
pub fn terraria_pick(names: &serde_json::Value) -> Option<String> {
    names
        .as_array()?
        .iter()
        .filter_map(|n| n.as_str())
        .filter(|n| n.starts_with("terraria-server-") && n.ends_with(".zip"))
        .max_by_key(|n| n.trim_start_matches("terraria-server-").trim_end_matches(".zip").parse::<u32>().unwrap_or(0))
        .map(str::to_string)
}

async fn terraria_plan() -> Result<Plan, String> {
    let names = get_json("https://terraria.org/api/get/dedicated-servers-names").await?;
    let file = terraria_pick(&names).ok_or("terraria.org no listó ningún servidor")?;
    let version = file.trim_start_matches("terraria-server-").trim_end_matches(".zip").to_string();
    Ok(Plan {
        version: version.clone(),
        java_major: 0,
        files: vec![Download { label: format!("Terraria {version}"), url: format!("https://terraria.org/api/download/pc-dedicated-server/{file}"), file: "terraria.zip".into() }],
    })
}

async fn tml_plan() -> Result<Plan, String> {
    let r = get_json("https://api.github.com/repos/tModLoader/tModLoader/releases/latest").await?;
    let tag = r["tag_name"].as_str().ok_or("GitHub no indicó la versión de tModLoader")?.to_string();
    let url = r["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"] == "tModLoader.zip"))
        .and_then(|x| x["browser_download_url"].as_str())
        .ok_or("La versión de tModLoader no trae tModLoader.zip")?
        .to_string();
    Ok(Plan { version: tag.clone(), java_major: 0, files: vec![Download { label: format!("tModLoader {tag}"), url, file: "tml.zip".into() }] })
}

async fn plan_for(inst: &Installation) -> Result<Plan, String> {
    match kind(inst)? {
        Kind::JavaVanilla { snapshot, ver } => {
            let (id, url, java) = mojang_version(snapshot, ver.as_deref()).await?;
            let url = url.ok_or_else(|| format!("Mojang no ofrece servidor para {id}"))?;
            Ok(Plan { version: id.clone(), java_major: norm_java(java), files: vec![Download { label: format!("Minecraft {id}"), url, file: "server.jar".into() }] })
        }
        Kind::JavaPaper { bedrock, ver } => paper_plan(bedrock, ver.as_deref()).await,
        Kind::Fabric { ver } => fabric_plan(ver.as_deref()).await,
        Kind::Forge { ver } => forge_plan(ver.as_deref()).await,
        Kind::NeoForge { ver } => neoforge_plan(ver.as_deref()).await,
        Kind::Bedrock { preview } => bedrock_plan(preview).await,
        Kind::Terraria => terraria_plan().await,
        Kind::TModLoader => tml_plan().await,
    }
}

/// Última versión disponible (para «Buscar actualizaciones»).
pub async fn check_update(inst: &Installation) -> UpdateStatus {
    match plan_for(inst).await {
        Err(e) => UpdateStatus::Unknown { reason: e },
        Ok(p) => crate::steam::compare(installed_version(&inst.path).as_deref(), Some(p.version)),
    }
}

// ---------- instalar ----------

/// Instala o actualiza. Sin `validate` y con la última versión ya puesta no hace nada.
/// Si no hay red pero ya está instalado, se sigue con lo que hay.
pub async fn install(inst: &Installation, validate: bool, mut on_line: impl FnMut(String, Option<f32>)) -> Result<(), String> {
    let current = read_marker(&inst.path);
    let plan = match plan_for(inst).await {
        Ok(p) => p,
        Err(e) if current.is_some() => {
            on_line(format!("[ServerHub] No se pudo buscar una versión nueva ({e}); se usa la instalada."), None);
            return ensure_runtime(current.as_ref().map(|m| m.java_major).unwrap_or(0), &mut on_line).await;
        }
        Err(e) => return Err(e),
    };
    if !validate && current.as_ref().map(|m| m.version == plan.version).unwrap_or(false) {
        on_line(format!("[ServerHub] Ya tienes la versión más reciente ({}).", plan.version), Some(100.0));
        return ensure_runtime(plan.java_major, &mut on_line).await;
    }
    ensure_runtime(plan.java_major, &mut on_line).await?;
    let k = kind(inst)?;
    let tmp = inst.path.with_extension("descarga");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let res = fetch_all(&k, &plan, &tmp, &mut on_line).await;
    if let Err(e) = res {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    // Se sustituye la instalación entera: los datos de los servidores viven en otra carpeta.
    if inst.path.exists() {
        std::fs::remove_dir_all(&inst.path).map_err(|e| format!("No se pudo reemplazar la instalación anterior: {e}"))?;
    }
    if let Some(d) = inst.path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, &inst.path).map_err(|e| e.to_string())?;
    write_marker(&inst.path, &Marker { version: plan.version.clone(), java_major: plan.java_major })?;
    on_line(format!("[ServerHub] Instalado: {}", plan.version), Some(100.0));
    Ok(())
}

async fn fetch_all(k: &Kind, plan: &Plan, dir: &Path, on_line: &mut impl FnMut(String, Option<f32>)) -> Result<(), String> {
    for d in &plan.files {
        let dest = dir.join(&d.file);
        download(&d.url, &dest, &d.label, on_line).await?;
        match k {
            Kind::Forge { .. } | Kind::NeoForge { .. } => {
                run_loader_installer(&dest, dir, plan.java_major, on_line).await?;
            }
            Kind::Bedrock { .. } => {
                extract_zip(&dest, dir, &|n| Some(n.to_string()))?;
                let _ = std::fs::remove_file(&dest);
                exec_bit(&dir.join("bedrock_server"));
            }
            Kind::Terraria => {
                let os = if cfg!(windows) { "Windows" } else { "Linux" };
                // «<versión>/<SO>/…» → raíz de la instalación.
                extract_zip(&dest, dir, &|n| {
                    let rest = strip_components(n, 1)?;
                    rest.strip_prefix(&format!("{os}/")).map(str::to_string)
                })?;
                let _ = std::fs::remove_file(&dest);
                for f in ["TerrariaServer.bin.x86_64", "TerrariaServer", "TerrariaServer.exe"] {
                    exec_bit(&dir.join(f));
                }
                if !dir.join(if cfg!(windows) { "TerrariaServer.exe" } else { "TerrariaServer.bin.x86_64" }).exists() {
                    return Err("El zip de Terraria no trae el servidor para este sistema".into());
                }
            }
            Kind::TModLoader => {
                extract_zip(&dest, dir, &|n| Some(n.to_string()))?;
                let _ = std::fs::remove_file(&dest);
                for f in ["start-tModLoaderServer.sh", "LaunchUtils/ScriptCaller.sh", "tModLoaderServer"] {
                    exec_bit(&dir.join(f));
                }
            }
            _ => {
                if d.file.ends_with(".jar") {
                    // Un jar con el tamaño de un error HTML no sirve.
                    let len = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                    if len < 100_000 {
                        return Err(format!("La descarga de {} es demasiado pequeña ({len} bytes)", d.label));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Ejecuta el instalador de Forge o NeoForge en `dir` (descarga Minecraft y las bibliotecas; tarda unos minutos).
async fn run_loader_installer(jar: &Path, dir: &Path, java_major: u32, on_line: &mut impl FnMut(String, Option<f32>)) -> Result<(), String> {
    let java = find_java(java_major).ok_or_else(|| format!("No se encontró Java {java_major} para ejecutar el instalador"))?;
    on_line("[ServerHub] Ejecutando el instalador del cargador (descarga Minecraft y sus bibliotecas; puede tardar varios minutos)...".into(), None);
    let mut c = tokio::process::Command::new(&java);
    c.arg("-jar").arg(jar).arg("--installServer").current_dir(dir).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let out = c.output().await.map_err(|e| format!("No se pudo ejecutar el instalador: {e}"))?;
    let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let tail = || text.lines().filter(|l| !l.trim().is_empty()).rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
    if !out.status.success() {
        return Err(format!("El instalador del cargador falló:\n{}", tail()));
    }
    let _ = std::fs::remove_file(jar);
    let _ = std::fs::remove_file(dir.join("installer.jar.log"));
    if find_loader_args(dir).is_none() {
        return Err(format!("El instalador terminó pero no dejó el archivo de arranque:\n{}", tail()));
    }
    on_line("[ServerHub] Instalador del cargador terminado.".into(), Some(100.0));
    Ok(())
}

/// Archivo de argumentos de arranque que deja el instalador de Forge/NeoForge (`unix_args.txt` o `win_args.txt`).
pub fn find_loader_args(install: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" };
    for root in ["libraries/net/minecraftforge/forge", "libraries/net/neoforged/neoforge"] {
        let Ok(rd) = std::fs::read_dir(install.join(root)) else { continue };
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for d in dirs.into_iter().rev() {
            if d.join(name).is_file() {
                return Some(d.join(name));
            }
        }
    }
    None
}

/// Convierte las rutas relativas `libraries/…` del archivo de argumentos del cargador en absolutas
/// (el servidor se ejecuta en otra carpeta que la instalación). Siempre con «/», y entre comillas si hay espacios.
pub fn absolutize_args(text: &str, install: &Path) -> String {
    let abs = install.display().to_string().replace('\\', "/");
    let abs = abs.trim_end_matches('/');
    let fix_seg = |seg: &str| -> String {
        if seg == "libraries" || seg.starts_with("libraries/") { format!("{abs}/{seg}") } else { seg.to_string() }
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let toks: Vec<String> = line
            .split_whitespace()
            .map(|t| {
                let mut s = String::new();
                if let Some((k, v)) = t.split_once('=') {
                    s.push_str(k);
                    s.push('=');
                    s.push_str(&split_keep(v, &fix_seg));
                } else {
                    s.push_str(&split_keep(t, &fix_seg));
                }
                if s.contains(abs) && abs.contains(char::is_whitespace) { format!("\"{s}\"") } else { s }
            })
            .collect();
        out.push(toks.join(" "));
    }
    out.join("\n") + "\n"
}

/// Aplica `f` a cada tramo de `v` separado por `:` o `;`, conservando los separadores.
fn split_keep(v: &str, f: &dyn Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut cur = String::new();
    for c in v.chars() {
        if c == ':' || c == ';' {
            out.push_str(&f(&cur));
            out.push(c);
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    out.push_str(&f(&cur));
    out
}

// ---------- Java ----------

fn managed_java_dir(major: u32) -> PathBuf {
    serverhub_root().join("java").join(major.to_string())
}

fn java_exe(home: &Path) -> PathBuf {
    home.join("bin").join(if cfg!(windows) { "java.exe" } else { "java" })
}

/// «openjdk version "21.0.2"» / «java version "1.8.0_392"» → 21 / 8.
pub fn parse_java_major(text: &str) -> Option<u32> {
    let i = text.find("version \"")? + "version \"".len();
    let v = &text[i..];
    let v = &v[..v.find('"')?];
    let mut parts = v.split(['.', '_', '-', '+']);
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}

fn java_major_of(exe: &Path) -> Option<u32> {
    let mut c = std::process::Command::new(exe);
    c.arg("-version");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let out = c.output().ok()?;
    parse_java_major(&String::from_utf8_lossy(&out.stderr)).or_else(|| parse_java_major(&String::from_utf8_lossy(&out.stdout)))
}

/// Java más nuevo que sirve para un servidor que pide `min`: los Minecraft antiguos (Java 8 o 17) y
/// Forge fallan con un Java demasiado nuevo, así que ahí se exige esa misma versión o una cercana.
pub fn java_cap(min: u32) -> u32 {
    match min {
        0..=8 => 8,
        9..=17 => 17,
        _ => u32::MAX,
    }
}

/// Java con versión mayor ≥ `min` y ≤ `java_cap(min)`: los de ServerHub y luego `JAVA_HOME` y el PATH.
pub fn find_java(min: u32) -> Option<PathBuf> {
    find_java_range(min, java_cap(min))
}

/// Cualquier Java ≥ `min` (para reglas de firewall, donde da igual cuál).
pub fn find_java_min(min: u32) -> Option<PathBuf> {
    find_java_range(min, u32::MAX)
}

fn find_java_range(min: u32, max: u32) -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(serverhub_root().join("java")) {
        let mut dirs: Vec<(u32, PathBuf)> = rd.flatten().filter_map(|e| Some((e.file_name().to_str()?.parse::<u32>().ok()?, e.path()))).filter(|(m, _)| *m >= min && *m <= max).collect();
        dirs.sort();
        cands.extend(dirs.into_iter().map(|(_, p)| java_exe(&p)));
    }
    if let Some(h) = std::env::var_os("JAVA_HOME") {
        cands.push(java_exe(Path::new(&h)));
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&paths) {
            cands.push(d.join(if cfg!(windows) { "java.exe" } else { "java" }));
        }
    }
    cands.into_iter().filter(|p| p.is_file()).find(|p| java_major_of(p).map(|m| m >= min && m <= max).unwrap_or(false))
}

/// Se asegura de que haya Java (descarga Temurin si falta). `0` = el juego no usa Java.
async fn ensure_runtime(major: u32, on_line: &mut impl FnMut(String, Option<f32>)) -> Result<(), String> {
    if major == 0 || find_java(major).is_some() {
        return Ok(());
    }
    on_line(format!("[ServerHub] No hay Java {major} o superior: se descarga Temurin {major}."), None);
    let (os, arch) = os_arch();
    let url = format!("https://api.adoptium.net/v3/binary/latest/{major}/ga/{os}/{arch}/jre/hotspot/normal/eclipse");
    let root = serverhub_root().join("java");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let tmp = root.join(format!("{major}.descarga"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let archive = tmp.join(if cfg!(windows) { "jre.zip" } else { "jre.tar.gz" });
    let res = async {
        download(&url, &archive, &format!("Java {major}"), on_line).await?;
        let out = tmp.join("jre");
        // El archivo trae una carpeta raíz («jdk-21…-jre»); en macOS, además, «Contents/Home».
        let map = |n: &str| -> Option<String> {
            let r = strip_components(n, 1)?;
            Some(r.strip_prefix("Contents/Home/").map(str::to_string).unwrap_or(r))
        };
        if cfg!(windows) {
            extract_zip(&archive, &out, &map)?;
        } else {
            extract_targz(&archive, &out, &map)?;
        }
        let exe = java_exe(&out);
        if !exe.is_file() {
            return Err("El Java descargado no trae el ejecutable".to_string());
        }
        exec_bit(&exe);
        Ok(out)
    }
    .await;
    match res {
        Ok(out) => {
            let dest = managed_java_dir(major);
            let _ = std::fs::remove_dir_all(&dest);
            std::fs::rename(&out, &dest).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_dir_all(&tmp);
            on_line(format!("[ServerHub] Java {major} listo."), None);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kinds_by_branch() {
        assert_eq!(kind_of("minecraft", "public"), Some(Kind::JavaVanilla { snapshot: false, ver: None }));
        assert_eq!(kind_of("minecraft", "public:1.12.2"), Some(Kind::JavaVanilla { snapshot: false, ver: Some("1.12.2".into()) }));
        assert_eq!(kind_of("minecraft", "snapshot"), Some(Kind::JavaVanilla { snapshot: true, ver: None }));
        assert_eq!(kind_of("minecraft", "mixed"), Some(Kind::JavaPaper { bedrock: true, ver: None }));
        assert_eq!(kind_of("minecraft", "paper:1.20.4"), Some(Kind::JavaPaper { bedrock: false, ver: Some("1.20.4".into()) }));
        assert_eq!(kind_of("minecraft", "fabric:1.21.1"), Some(Kind::Fabric { ver: Some("1.21.1".into()) }));
        assert_eq!(kind_of("minecraft", "forge"), Some(Kind::Forge { ver: None }));
        assert_eq!(kind_of("minecraft", "neoforge:"), Some(Kind::NeoForge { ver: None }));
        assert_eq!(split_branch("fabric:1.20.1"), ("fabric", Some("1.20.1")));
        assert_eq!(split_branch("paper"), ("paper", None));
        assert_eq!(kind_of("minecraft-bedrock", "preview"), Some(Kind::Bedrock { preview: true }));
        assert_eq!(kind_of("terraria", "tmodloader"), Some(Kind::TModLoader));
        assert_eq!(kind_of("terraria", "public"), Some(Kind::Terraria));
        assert_eq!(kind_of("zomboid", "public"), None);
    }

    #[test]
    fn fabric_lists() {
        let g = json!([{"version": "26.1-rc1", "stable": false}, {"version": "1.21.1", "stable": true}, {"version": "1.20.1", "stable": true}]);
        assert_eq!(fabric_games(&g), vec!["1.21.1", "1.20.1"]);
        assert_eq!(fabric_stable(&json!([{"version": "0.17.0-beta", "stable": false}, {"version": "0.16.9", "stable": true}])).as_deref(), Some("0.16.9"));
        assert_eq!(fabric_stable(&json!([])), None);
    }

    #[test]
    fn forge_versions_from_promos() {
        let p = json!({"promos": {
            "1.7.10_pre4-latest": "10.12.2.1149", "1.16.5-latest": "36.2.42", "1.16.5-recommended": "36.2.39",
            "1.17.1-latest": "37.1.1", "1.20.1-latest": "47.4.0", "1.20.1-recommended": "47.3.0", "1.21.1-latest": "52.1.0"}});
        assert_eq!(
            forge_versions(&p),
            vec![("1.21.1".to_string(), "52.1.0".to_string()), ("1.20.1".into(), "47.3.0".into()), ("1.17.1".into(), "37.1.1".into())]
        );
        assert!(forge_versions(&json!({})).is_empty());
    }

    #[test]
    fn neoforge_versions_map_to_minecraft() {
        assert_eq!(neoforge_mc("21.1.172").as_deref(), Some("1.21.1"));
        assert_eq!(neoforge_mc("20.4.237").as_deref(), Some("1.20.4"));
        assert_eq!(neoforge_mc("21.0.167").as_deref(), Some("1.21"));
        assert_eq!(neoforge_mc("21.1.10-beta"), None);
        let l = json!({"versions": ["20.1.9", "20.2.86", "21.1.9", "21.1.172", "21.1.20", "21.0.5-beta", "21.0.167"]});
        assert_eq!(
            neoforge_versions(&l),
            vec![("1.21.1".to_string(), "21.1.172".to_string()), ("1.21".into(), "21.0.167".into()), ("1.20.2".into(), "20.2.86".into())]
        );
    }

    #[test]
    fn loader_args_become_absolute() {
        let t = "-DlibraryDirectory=libraries\n-p libraries/a/b.jar:libraries/c.jar\n--add-modules ALL-MODULE-PATH\ncpw.mods.Main\n";
        let o = absolutize_args(t, Path::new("/srv/inst"));
        assert!(o.contains("-DlibraryDirectory=/srv/inst/libraries\n"));
        assert!(o.contains("-p /srv/inst/libraries/a/b.jar:/srv/inst/libraries/c.jar\n"));
        assert!(o.contains("--add-modules ALL-MODULE-PATH\ncpw.mods.Main\n"));
        let sp = absolutize_args("-p libraries/a.jar", Path::new("C:\\Users\\Mi Nombre\\inst"));
        assert_eq!(sp.trim(), "-p \"C:/Users/Mi Nombre/inst/libraries/a.jar\"");
    }

    #[test]
    fn java_caps() {
        assert_eq!(java_cap(8), 8);
        assert_eq!(java_cap(17), 17);
        assert_eq!(java_cap(21), u32::MAX);
    }

    #[test]
    fn versions_compare_numerically() {
        use std::cmp::Ordering::*;
        assert_eq!(version_cmp("1.21.10", "1.21.4"), Greater);
        assert_eq!(version_cmp("1.21", "1.21.1"), Less);
        assert_eq!(version_cmp("1.20.6", "1.20.6"), Equal);
    }

    #[test]
    fn paper_versions_in_any_shape() {
        let first = |v: serde_json::Value| paper_versions(&v).first().cloned();
        assert_eq!(first(json!({"versions": ["1.20.6", "1.21.10", "1.21.4", "1.22-pre1"]})).as_deref(), Some("1.21.10"));
        assert_eq!(first(json!({"versions": {"26.4": ["26.4.1", "26.4", "26.4-rc-2"], "1.21": ["1.21.11"]}})).as_deref(), Some("26.4.1"));
        assert_eq!(first(json!({"versions": [{"version": {"id": "1.21.9"}}, {"version": {"id": "1.21.11"}}]})).as_deref(), Some("1.21.11"));
        assert_eq!(first(json!({})), None);
    }

    #[test]
    fn stable_paper_build_is_preferred() {
        let b = json!([{"id": 83, "channel": "ALPHA"}, {"id": 80, "channel": "STABLE"}, {"id": 70, "channel": "STABLE"}]);
        assert_eq!(stable_build(&b).unwrap()["id"], 80);
        assert!(stable_build(&json!([{"id": 1, "channel": "ALPHA"}])).is_none());
    }

    #[test]
    fn terraria_newest_zip() {
        let n = json!(["terraria-server-1449.zip", "terraria-server-1453.zip", "terraria-server-1436.zip", "otra.txt"]);
        assert_eq!(terraria_pick(&n).as_deref(), Some("terraria-server-1453.zip"));
        assert_eq!(terraria_pick(&json!([])), None);
    }

    #[test]
    fn bedrock_link_and_version() {
        let l = json!({"result": {"links": [
            {"downloadType": "serverBedrockWindows", "downloadUrl": "https://x/bin-win/bedrock-server-1.21.100.7.zip"},
            {"downloadType": "serverBedrockLinux", "downloadUrl": "https://x/bin-linux/bedrock-server-1.21.100.7.zip"},
            {"downloadType": "serverBedrockPreviewLinux", "downloadUrl": "https://x/bin-linux-preview/bedrock-server-1.21.110.20.zip"},
            {"downloadType": "serverBedrockPreviewWindows", "downloadUrl": "https://x/bin-win-preview/bedrock-server-1.21.110.20.zip"}]}});
        let (v, u) = bedrock_pick(&l, false).unwrap();
        assert_eq!(v, "1.21.100.7");
        assert!(u.contains(if cfg!(windows) { "bin-win/" } else { "bin-linux/" }));
        assert_eq!(bedrock_pick(&l, true).unwrap().0, "1.21.110.20");
        assert!(bedrock_pick(&json!({}), false).is_none());
    }

    #[test]
    fn java_version_text() {
        assert_eq!(parse_java_major("openjdk version \"21.0.2\" 2024-01-16"), Some(21));
        assert_eq!(parse_java_major("java version \"1.8.0_392\""), Some(8));
        assert_eq!(parse_java_major("openjdk version \"17\" 2021-09-14"), Some(17));
        assert_eq!(parse_java_major("nada"), None);
    }

    #[test]
    fn strip_and_safe_join() {
        assert_eq!(strip_components("a/b/c.txt", 1).as_deref(), Some("b/c.txt"));
        assert_eq!(strip_components("a/", 1), None);
        let base = Path::new("/x/y");
        assert!(safe_join(base, "ok/file").is_some());
        assert!(safe_join(base, "../evil").is_none());
        assert!(safe_join(base, "/abs").is_none());
    }

    #[test]
    fn zip_roundtrip_with_mapping() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let zp = d.path().join("t.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("1453/Linux/TerrariaServer.bin.x86_64", o).unwrap();
            w.write_all(b"bin").unwrap();
            w.start_file("1453/Windows/TerrariaServer.exe", o).unwrap();
            w.write_all(b"exe").unwrap();
            w.start_file("1453/Linux/../../evil.txt", o).unwrap();
            w.write_all(b"x").unwrap();
            w.finish().unwrap();
        }
        let out = d.path().join("out");
        extract_zip(&zp, &out, &|n| strip_components(n, 1).and_then(|r| r.strip_prefix("Linux/").map(str::to_string))).unwrap();
        assert_eq!(std::fs::read(out.join("TerrariaServer.bin.x86_64")).unwrap(), b"bin");
        assert!(!out.join("TerrariaServer.exe").exists());
        assert!(!d.path().join("evil.txt").exists());
    }

    #[test]
    fn marker_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        assert!(installed_version(d.path()).is_none());
        write_marker(d.path(), &Marker { version: "1.21.8-5".into(), java_major: 21 }).unwrap();
        assert_eq!(installed_version(d.path()).as_deref(), Some("1.21.8-5"));
        assert_eq!(read_marker(d.path()).unwrap().java_major, 21);
    }

    /// Consulta las fuentes oficiales de verdad: `cargo test --lib live_plans -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "usa la red"]
    async fn live_plans() {
        let mk = |provider: &str, branch: &str| Installation {
            id: "t".into(), provider: provider.into(), app_id: 0, branch: branch.into(), path: "/tmp/x".into(), buildid: None, managed: true,
        };
        for (p, b) in [("minecraft", "public"), ("minecraft", "snapshot"), ("minecraft", "paper"), ("minecraft", "mixed"), ("minecraft-bedrock", "public"), ("minecraft-bedrock", "preview"), ("terraria", "public")] {
            let plan = plan_for(&mk(p, b)).await.unwrap_or_else(|e| panic!("{p}/{b}: {e}"));
            println!("{p}/{b}: {} java={} files={:?}", plan.version, plan.java_major, plan.files.iter().map(|f| f.url.clone()).collect::<Vec<_>>());
        }
    }

    /// Descarga e instala de verdad en una carpeta temporal (sin Java): `--ignored`.
    #[tokio::test]
    #[ignore = "usa la red"]
    async fn live_install_terraria() {
        let d = tempfile::tempdir().unwrap();
        let ins = Installation { id: "t".into(), provider: "terraria".into(), app_id: 0, branch: "public".into(), path: d.path().join("ins"), buildid: None, managed: true };
        install(&ins, false, |l, _| println!("{l}")).await.unwrap();
        assert!(ins.is_installed());
        let exe = ins.path.join(if cfg!(windows) { "TerrariaServer.exe" } else { "TerrariaServer.bin.x86_64" });
        assert!(exe.is_file());
        println!("version {:?}", installed_version(&ins.path));
        // segunda vez: ya está al día
        install(&ins, false, |l, _| println!("{l}")).await.unwrap();
        println!("{:?}", check_update(&ins).await);
    }
}
