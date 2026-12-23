//! Buscador de mods y plugins (Modrinth) con instalación de sus dependencias obligatorias.
//! Solo se ofrece lo compatible con el cargador y la versión de Minecraft del servidor.

use crate::mods::{self, Layout};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

const API: &str = "https://api.modrinth.com/v2";
const MAX_JAR: u64 = 256 * 1024 * 1024;
const MAX_PROJECTS: usize = 30;
pub const INDEX_FILE: &str = ".serverhub-mods.json";

/// Qué buscar para un servidor: cargadores, tipos de proyecto y versión de Minecraft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub loaders: Vec<&'static str>,
    pub project_types: Vec<&'static str>,
    pub mc: String,
}

/// `branch`: rama de la instalación; `version`: versión instalada («1.21.1-fabric0.16.9», «1.21.1-123»…).
pub fn target_for(branch: &str, version: Option<&str>) -> Option<Target> {
    let mc = version?.split('-').next()?.to_string();
    if !mc.chars().next()?.is_ascii_digit() {
        return None;
    }
    let (loaders, project_types) = match crate::installer::split_branch(branch).0 {
        "fabric" => (vec!["fabric"], vec!["mod"]),
        "forge" => (vec!["forge"], vec!["mod"]),
        "neoforge" => (vec!["neoforge"], vec!["mod"]),
        "paper" | "mixed" => (vec!["paper", "spigot", "bukkit"], vec!["plugin"]),
        _ => return None,
    };
    Some(Target { loaders, project_types, mc })
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub project_id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
}

/// Filtros de la búsqueda (`facets` de Modrinth: cada lista interior es un «o», y entre listas un «y»).
pub fn facets(t: &Target) -> String {
    let mut f: Vec<Vec<String>> = vec![
        t.project_types.iter().map(|p| format!("project_type:{p}")).collect(),
        t.loaders.iter().map(|l| format!("categories:{l}")).collect(),
        vec![format!("versions:{}", t.mc)],
    ];
    if t.project_types.contains(&"mod") {
        // Los mods solo de cliente no sirven en un servidor.
        f.push(vec!["server_side:required".into(), "server_side:optional".into()]);
    }
    serde_json::to_string(&f).unwrap_or_default()
}

pub fn parse_hits(v: &serde_json::Value) -> Vec<Hit> {
    v["hits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| {
            Some(Hit {
                project_id: h["project_id"].as_str()?.to_string(),
                title: h["title"].as_str()?.to_string(),
                description: h["description"].as_str().unwrap_or("").to_string(),
                author: h["author"].as_str().unwrap_or("").to_string(),
                downloads: h["downloads"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// Versión elegida de un proyecto: archivo, hash y dependencias obligatorias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub version_name: String,
    pub filename: String,
    pub url: String,
    pub sha512: Option<String>,
    /// (proyecto, versión concreta si el autor la fijó).
    pub required: Vec<(Option<String>, Option<String>)>,
}

/// De la lista de versiones (más nueva primero) elige la última «release» y, si no hay, la primera.
pub fn pick_version(list: &serde_json::Value) -> Option<Pick> {
    let arr = list.as_array()?;
    let v = arr.iter().find(|v| v["version_type"] == "release").or_else(|| arr.first())?;
    let files = v["files"].as_array()?;
    let f = files.iter().find(|f| f["primary"].as_bool().unwrap_or(false)).or_else(|| files.iter().find(|f| f["filename"].as_str().map(|n| n.ends_with(".jar")).unwrap_or(false)))?;
    let required = v["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["dependency_type"] == "required")
        .map(|d| (d["project_id"].as_str().map(str::to_string), d["version_id"].as_str().map(str::to_string)))
        .collect();
    Some(Pick {
        version_name: v["version_number"].as_str().unwrap_or("").to_string(),
        filename: f["filename"].as_str()?.to_string(),
        url: f["url"].as_str()?.to_string(),
        sha512: f["hashes"]["sha512"].as_str().map(|s| s.to_lowercase()),
        required,
    })
}

// ---------- índice de lo instalado desde aquí (archivo → proyecto) ----------

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Index {
    pub files: HashMap<String, String>,
}

pub fn read_index(dir: &Path) -> Index {
    fs::read_to_string(dir.join(INDEX_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn write_index(dir: &Path, idx: &Index) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    fs::write(dir.join(INDEX_FILE), serde_json::to_string_pretty(idx).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Olvida un archivo quitado a mano desde el panel.
pub fn forget_file(dir: &Path, file: &str) {
    let mut idx = read_index(dir);
    let key = file.strip_suffix(".disabled").unwrap_or(file);
    if idx.files.remove(key).is_some() {
        let _ = write_index(dir, &idx);
    }
}

// ---------- red ----------

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("ServerHub/", env!("CARGO_PKG_VERSION"), " (gestor de servidores de juegos)"))
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())
}

async fn get_json(url: &str, query: &[(&str, String)]) -> Result<serde_json::Value, String> {
    let r = client()?.get(url).query(query).send().await.map_err(|e| format!("No se pudo conectar con Modrinth: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Modrinth respondió {}", r.status()));
    }
    r.json().await.map_err(|e| format!("Respuesta no válida de Modrinth: {e}"))
}

pub async fn search(t: &Target, query: &str) -> Result<Vec<Hit>, String> {
    let q = query.trim();
    let mut params = vec![("facets", facets(t)), ("limit", "20".to_string())];
    if !q.is_empty() {
        params.push(("query", q.to_string()));
    }
    Ok(parse_hits(&get_json(&format!("{API}/search"), &params).await?))
}

async fn project_versions(pid: &str, t: &Target) -> Result<Option<Pick>, String> {
    let params = [
        ("loaders", serde_json::to_string(&t.loaders).unwrap_or_default()),
        ("game_versions", serde_json::to_string(&[&t.mc]).unwrap_or_default()),
    ];
    Ok(pick_version(&get_json(&format!("{API}/project/{pid}/version"), &params).await?))
}

async fn project_of_version(vid: &str) -> Result<String, String> {
    let v = get_json(&format!("{API}/version/{vid}"), &[]).await?;
    v["project_id"].as_str().map(str::to_string).ok_or_else(|| "Modrinth no indicó el proyecto de una dependencia".into())
}

async fn project_title(pid: &str) -> String {
    get_json(&format!("{API}/project/{pid}"), &[]).await.ok().and_then(|v| v["title"].as_str().map(str::to_string)).unwrap_or_else(|| pid.to_string())
}

async fn download_checked(pick: &Pick) -> Result<std::path::PathBuf, String> {
    if !pick.url.starts_with("https://") {
        return Err("Modrinth dio una dirección que no es https".into());
    }
    let mut resp = client()?.get(&pick.url).send().await.map_err(|e| format!("No se pudo descargar {}: {e}", pick.filename))?;
    if !resp.status().is_success() {
        return Err(format!("La descarga de {} falló (HTTP {})", pick.filename, resp.status().as_u16()));
    }
    let tmp = std::env::temp_dir().join(format!("serverhub-modrinth-{}.part", uuid::Uuid::new_v4()));
    let res = async {
        use std::io::Write;
        let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut h = Sha512::new();
        let mut total = 0u64;
        while let Some(c) = resp.chunk().await.map_err(|e| format!("Descarga interrumpida: {e}"))? {
            total += c.len() as u64;
            if total > MAX_JAR {
                return Err("El archivo es demasiado grande (máximo 256 MB)".to_string());
            }
            h.update(&c);
            f.write_all(&c).map_err(|e| e.to_string())?;
        }
        if let Some(want) = &pick.sha512 {
            let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if &got != want {
                return Err(format!("{} no coincide con su firma (descarga dañada); no se instaló", pick.filename));
            }
        }
        Ok(())
    }
    .await;
    match res {
        Ok(()) => Ok(tmp),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Instala un proyecto y sus dependencias obligatorias. Devuelve lo instalado («Título (archivo)»).
pub async fn install(lay: &Layout, t: &Target, project_id: &str) -> Result<Vec<String>, String> {
    let dir = match lay {
        Layout::Files { dir, .. } => dir.clone(),
        _ => return Err("Este servidor no guarda mods como archivos".into()),
    };
    let mut queue: Vec<String> = vec![project_id.to_string()];
    let mut seen: HashSet<String> = HashSet::new();
    let mut done = Vec::new();
    let mut idx = read_index(&dir);
    while let Some(pid) = queue.pop() {
        if !seen.insert(pid.clone()) {
            continue;
        }
        if seen.len() > MAX_PROJECTS {
            return Err("Demasiadas dependencias; se canceló la instalación".into());
        }
        let Some(pick) = project_versions(&pid, t).await? else {
            let title = project_title(&pid).await;
            return Err(if pid == project_id {
                format!("«{title}» no tiene una versión para {} de Minecraft con este tipo de servidor", t.mc)
            } else {
                format!("Falta una dependencia obligatoria, «{title}», sin versión compatible con Minecraft {}; no se instaló nada más", t.mc)
            });
        };
        mods::safe_name(&pick.filename)?;
        let tmp = download_checked(&pick).await?;
        // Si ya estaba instalada otra versión de este proyecto, se reemplaza (dos versiones juntas hacen fallar el servidor).
        let old: Vec<String> = idx.files.iter().filter(|(f, p)| **p == pid && **f != pick.filename).map(|(f, _)| f.clone()).collect();
        let r = mods::install_file(lay, &tmp, &pick.filename);
        let _ = fs::remove_file(&tmp);
        r?;
        for f in old {
            let _ = fs::remove_file(dir.join(&f));
            let _ = fs::remove_file(dir.join(format!("{f}.disabled")));
            idx.files.remove(&f);
        }
        idx.files.insert(pick.filename.clone(), pid.clone());
        write_index(&dir, &idx)?;
        done.push(format!("{} ({})", project_title(&pid).await, pick.filename));
        for (p, v) in pick.required {
            let dep = match (p, v) {
                (Some(p), _) => p,
                (None, Some(v)) => project_of_version(&v).await?,
                _ => continue,
            };
            // Ya instalada desde aquí: no se vuelve a pedir.
            if !seen.contains(&dep) && !idx.files.values().any(|x| *x == dep) {
                queue.push(dep);
            }
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn targets() {
        let t = target_for("fabric:1.21.1", Some("1.21.1-fabric0.16.9")).unwrap();
        assert_eq!((t.loaders.clone(), t.project_types.clone(), t.mc.as_str()), (vec!["fabric"], vec!["mod"], "1.21.1"));
        assert_eq!(target_for("neoforge", Some("1.21.1-neoforge21.1.172")).unwrap().loaders, vec!["neoforge"]);
        assert_eq!(target_for("paper", Some("1.21.4-123")).unwrap().project_types, vec!["plugin"]);
        assert!(target_for("public", Some("1.21.1")).is_none());
        assert!(target_for("fabric", None).is_none());
        assert!(target_for("fabric", Some("snapshot")).is_none());
    }

    #[test]
    fn facets_are_json_and_skip_client_only() {
        let t = target_for("forge", Some("1.20.1-forge47.3.0")).unwrap();
        let f: serde_json::Value = serde_json::from_str(&facets(&t)).unwrap();
        assert_eq!(f[0][0], "project_type:mod");
        assert_eq!(f[1][0], "categories:forge");
        assert_eq!(f[2][0], "versions:1.20.1");
        assert_eq!(f[3][0], "server_side:required");
        let p: serde_json::Value = serde_json::from_str(&facets(&target_for("paper", Some("1.21-1")).unwrap())).unwrap();
        assert_eq!(p.as_array().unwrap().len(), 3);
    }

    #[test]
    fn hits_parse() {
        let v = json!({"hits": [{"project_id": "P1", "title": "Sodium", "description": "d", "author": "jelly", "downloads": 5}, {"title": "sin id"}]});
        let h = parse_hits(&v);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].title, "Sodium");
        assert!(parse_hits(&json!({})).is_empty());
    }

    #[test]
    fn version_pick_prefers_release_and_primary_file_and_required_deps() {
        let v = json!([
            {"version_type": "beta", "version_number": "2.0-b", "files": [{"filename": "a-2.0b.jar", "url": "https://x/a", "primary": true, "hashes": {}}], "dependencies": []},
            {"version_type": "release", "version_number": "1.9", "files": [
                {"filename": "a-1.9-sources.jar", "url": "https://x/s", "primary": false, "hashes": {}},
                {"filename": "a-1.9.jar", "url": "https://x/a19", "primary": true, "hashes": {"sha512": "ABCD"}}],
             "dependencies": [
                {"project_id": "FAPI", "version_id": null, "dependency_type": "required"},
                {"project_id": "OPT", "dependency_type": "optional"},
                {"project_id": null, "version_id": "V9", "dependency_type": "required"},
                {"project_id": "EMB", "dependency_type": "embedded"}]}
        ]);
        let p = pick_version(&v).unwrap();
        assert_eq!(p.filename, "a-1.9.jar");
        assert_eq!(p.sha512.as_deref(), Some("abcd"));
        assert_eq!(p.required, vec![(Some("FAPI".to_string()), None), (None, Some("V9".to_string()))]);
        assert!(pick_version(&json!([])).is_none());
        // Sin «release» se usa la primera.
        let only_beta = json!([{"version_type": "beta", "version_number": "1", "files": [{"filename": "b.jar", "url": "https://x/b", "primary": true, "hashes": {}}], "dependencies": []}]);
        assert_eq!(pick_version(&only_beta).unwrap().filename, "b.jar");
    }

    #[test]
    fn index_roundtrip_and_forget() {
        let t = tempfile::tempdir().unwrap();
        let mut i = Index::default();
        i.files.insert("a.jar".into(), "P".into());
        write_index(t.path(), &i).unwrap();
        assert_eq!(read_index(t.path()).files.get("a.jar").map(String::as_str), Some("P"));
        forget_file(t.path(), "a.jar.disabled");
        assert!(read_index(t.path()).files.is_empty());
    }
}
