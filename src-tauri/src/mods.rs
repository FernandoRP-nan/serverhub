//! Panel de mods y plugins: ver, añadir, activar/desactivar y quitar, según lo que admite cada juego.
//!
//! - Minecraft con Paper (también «Java + Bedrock»): plugins `.jar` en `plugins/`. Desactivar = renombrar a `.jar.disabled`.
//! - Terraria con tModLoader: `.tmod` en `tml/Mods/` y la lista `enabled.json`.
//! - Project Zomboid: listas de IDs `Mods` y `WorkshopItems` del `.ini` del servidor.
//! - El resto (Vanilla, Bedrock, Terraria normal): no admiten mods; el panel lo explica.

use crate::models::{Installation, ServerInstance};
use crate::providers::{self, common::world_dir, GameProvider};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const DISABLED_EXT: &str = "disabled";
const MAX_DOWNLOAD: u64 = 256 * 1024 * 1024;

/// Cómo se guardan los mods de un servidor.
pub enum Layout {
    /// Ficheros dentro de una carpeta (`ext` sin punto).
    Files { dir: PathBuf, ext: &'static str, enabled_json: bool, managed_from: Option<PathBuf> },
    /// Listas de IDs en la configuración del servidor.
    Ids,
    /// El servidor no admite mods (con la explicación para el usuario).
    None(&'static str),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModItem {
    /// Nombre de fichero (modo ficheros) o el ID (modo IDs).
    pub key: String,
    pub name: String,
    pub enabled: bool,
    pub size: u64,
    pub group: String,
    /// Lo instala ServerHub (Geyser/Floodgate): no se puede quitar.
    pub locked: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModGroup {
    pub id: String,
    pub label: String,
    pub hint: String,
    pub placeholder: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModsView {
    /// `files`, `ids` o `none`.
    pub kind: String,
    pub note: String,
    pub folder: Option<String>,
    pub ext: String,
    pub can_toggle: bool,
    /// Se puede buscar en Modrinth (cargador y versión de Minecraft conocidos).
    pub can_search: bool,
    /// Se puede exportar un paquete para los jugadores.
    pub can_export: bool,
    pub mc_version: Option<String>,
    pub groups: Vec<ModGroup>,
    pub items: Vec<ModItem>,
}

pub fn layout(inst: &ServerInstance, install: &Installation) -> Layout {
    let base = crate::installer::split_branch(&install.branch).0;
    match (inst.provider.as_str(), base) {
        ("minecraft", "fabric") | ("minecraft", "forge") | ("minecraft", "neoforge") => {
            Layout::Files { dir: world_dir(inst).join("mods"), ext: "jar", enabled_json: false, managed_from: None }
        }
        ("minecraft", "paper") | ("minecraft", "mixed") => Layout::Files {
            dir: world_dir(inst).join("plugins"),
            ext: "jar",
            enabled_json: false,
            managed_from: Some(install.path.join("plugins")),
        },
        ("minecraft", _) => Layout::None("Minecraft Vanilla no admite plugins ni mods. Para usar plugins o mods, crea el servidor con «Paper (plugins)», «Java + Bedrock», «Fabric», «Forge» o «NeoForge»."),
        ("terraria", "tmodloader") => Layout::Files { dir: world_dir(inst).join("tml").join("Mods"), ext: "tmod", enabled_json: true, managed_from: None },
        ("terraria", _) => Layout::None("Terraria normal no admite mods. Para usarlos, cambia a «tModLoader (con mods)» en la pestaña Versión."),
        ("zomboid", _) => Layout::Ids,
        ("bedrock", _) => Layout::None("El servidor de Bedrock no admite mods ni plugins desde ServerHub."),
        _ => Layout::None("Este juego no admite mods."),
    }
}

fn zomboid_groups() -> Vec<ModGroup> {
    vec![
        ModGroup { id: "mods".into(), label: "Mods".into(), hint: "ID del mod (el «Mod ID» de su página del Workshop), p. ej. ModManager.".into(), placeholder: "ID del mod".into() },
        ModGroup { id: "workshop".into(), label: "Elementos del Workshop".into(), hint: "Número del Workshop, el que sale al final de la dirección del mod (…?id=123456).".into(), placeholder: "ID del Workshop (número)".into() },
    ]
}

fn group_key(group: &str) -> Result<&'static str, String> {
    match group {
        "mods" => Ok("Mods"),
        "workshop" => Ok("WorkshopItems"),
        _ => Err(format!("Grupo desconocido: {group}")),
    }
}

/// Completa lo que depende de la instalación: búsqueda en Modrinth y exportación del paquete.
pub fn decorate(v: &mut ModsView, install: &Installation) {
    let base = crate::installer::split_branch(&install.branch).0;
    let ver = crate::installer::installed_version(&install.path);
    if let Some(t) = crate::modrinth::target_for(&install.branch, ver.as_deref()) {
        v.can_search = true;
        v.mc_version = Some(t.mc);
    }
    if matches!(base, "fabric" | "forge" | "neoforge") {
        v.can_export = true;
    }
}

/// Solo un nombre de fichero simple: nunca rutas.
pub fn safe_name(name: &str) -> Result<&str, String> {
    let ok = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
        && Path::new(name).file_name().map(|n| n == name).unwrap_or(false);
    if ok { Ok(name) } else { Err(format!("Nombre de archivo no válido: {name}")) }
}

fn split_ids(v: &str) -> Vec<String> {
    v.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

fn read_enabled(dir: &Path) -> Vec<String> {
    fs::read_to_string(dir.join("enabled.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .unwrap_or_default()
}

fn write_enabled(dir: &Path, list: &[String]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    providers::common::write_config_atomic(&dir.join("enabled.json"), &text)
}

pub fn view(p: &dyn GameProvider, inst: &ServerInstance, lay: &Layout) -> ModsView {
    match lay {
        Layout::None(note) => ModsView { kind: "none".into(), note: note.to_string(), folder: None, ext: String::new(), can_toggle: false, can_search: false, can_export: false, mc_version: None, groups: vec![], items: vec![] },
        Layout::Ids => {
            let vals = providers::read_settings(p, inst);
            let mut items = Vec::new();
            for g in ["mods", "workshop"] {
                let key = group_key(g).unwrap_or("Mods");
                for id in split_ids(vals.get(key).map(|s| s.as_str()).unwrap_or("")) {
                    items.push(ModItem { key: id.clone(), name: id, enabled: true, size: 0, group: g.into(), locked: false });
                }
            }
            ModsView {
                kind: "ids".into(),
                note: "Los mods se descargan del Workshop al iniciar el servidor. Los jugadores necesitan suscribirse a los mismos mods; el orden de la lista es el orden de carga.".into(),
                folder: None, ext: String::new(), can_toggle: false, can_search: false, can_export: true, mc_version: None, groups: zomboid_groups(), items,
            }
        }
        Layout::Files { dir, ext, enabled_json, managed_from } => {
            let enabled = if *enabled_json { read_enabled(dir) } else { vec![] };
            let mut items = Vec::new();
            if let Ok(rd) = fs::read_dir(dir) {
                for e in rd.flatten() {
                    let file = e.file_name().to_string_lossy().to_string();
                    if !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                        continue;
                    }
                    let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                    let (base, on) = if let Some(b) = file.strip_suffix(&format!(".{ext}")) {
                        (b.to_string(), !*enabled_json || enabled.iter().any(|x| x == b))
                    } else if let Some(b) = file.strip_suffix(&format!(".{ext}.{DISABLED_EXT}")) {
                        (b.to_string(), false)
                    } else {
                        continue;
                    };
                    let locked = managed_from
                        .as_ref()
                        .map(|m| m.join(format!("{base}.{ext}")).is_file())
                        .unwrap_or(false);
                    items.push(ModItem { key: file, name: base, enabled: on, size, group: "files".into(), locked });
                }
            }
            items.sort_by_key(|a| a.name.to_lowercase());
            let note = if *enabled_json {
                "Los jugadores necesitan los mismos mods para entrar. Los cambios se aplican al iniciar el servidor."
            } else {
                "Los plugins se cargan al iniciar el servidor. Un plugin desactivado se guarda con la extensión .jar.disabled."
            };
            ModsView {
                kind: "files".into(), note: note.into(), folder: Some(dir.display().to_string()), ext: ext.to_string(),
                can_toggle: true, can_search: false, can_export: *enabled_json, mc_version: None, groups: vec![], items,
            }
        }
    }
}

fn files_parts(lay: &Layout) -> Result<(&Path, &'static str, bool, &Option<PathBuf>), String> {
    match lay {
        Layout::Files { dir, ext, enabled_json, managed_from } => Ok((dir, ext, *enabled_json, managed_from)),
        _ => Err("Este servidor no guarda mods como archivos".into()),
    }
}

/// Instala un fichero ya en disco (`name` = nombre final). Con tModLoader lo deja activado.
pub fn install_file(lay: &Layout, src: &Path, name: &str) -> Result<(), String> {
    let (dir, ext, enabled_json, _) = files_parts(lay)?;
    let name = safe_name(name)?;
    let Some(base) = name.strip_suffix(&format!(".{ext}")) else {
        return Err(format!("«{name}» no es un archivo .{ext}"));
    };
    if base.is_empty() {
        return Err(format!("«{name}» no es un archivo .{ext}"));
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(dir.join(format!("{name}.{DISABLED_EXT}")));
    fs::copy(src, dir.join(name)).map_err(|e| format!("No se pudo copiar {name}: {e}"))?;
    if enabled_json {
        let mut l = read_enabled(dir);
        if !l.iter().any(|x| x == base) {
            l.push(base.to_string());
            write_enabled(dir, &l)?;
        }
    }
    Ok(())
}

/// Copia varios ficheros. Devuelve cuántos se añadieron; los inválidos se listan en el error.
pub fn add_files(lay: &Layout, paths: &[PathBuf]) -> Result<usize, String> {
    files_parts(lay)?;
    let mut done = 0;
    let mut bad = Vec::new();
    for p in paths {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if !p.is_file() {
            bad.push(format!("{name} (no es un archivo)"));
            continue;
        }
        match install_file(lay, p, &name) {
            Ok(()) => done += 1,
            Err(e) => bad.push(e),
        }
    }
    if done == 0 && !bad.is_empty() {
        return Err(bad.join("; "));
    }
    if !bad.is_empty() {
        return Err(format!("Se añadieron {done}; no se pudo añadir: {}", bad.join("; ")));
    }
    Ok(done)
}

/// Nombre de fichero a partir de una dirección (último tramo, sin parámetros).
pub fn name_from_url(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    let last = path.rsplit('/').next()?;
    if last.is_empty() { None } else { Some(percent_decode(last)) }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Descarga un mod desde una dirección https y lo instala.
pub async fn add_from_url(lay: &Layout, url: &str) -> Result<String, String> {
    let (_, ext, _, _) = files_parts(lay)?;
    let url = url.trim();
    if !url.starts_with("https://") {
        return Err("La dirección debe empezar por https://".into());
    }
    let client = reqwest::Client::builder()
        .user_agent(concat!("ServerHub/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client.get(url).send().await.map_err(|e| format!("No se pudo descargar: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("La descarga falló (HTTP {})", resp.status().as_u16()));
    }
    // El nombre sale de la dirección final (tras redirecciones).
    let name = name_from_url(resp.url().as_str())
        .filter(|n| n.ends_with(&format!(".{ext}")))
        .or_else(|| name_from_url(url).filter(|n| n.ends_with(&format!(".{ext}"))))
        .ok_or_else(|| format!("La dirección debe llevar a un archivo .{ext}"))?;
    safe_name(&name)?;
    if resp.content_length().map(|l| l > MAX_DOWNLOAD).unwrap_or(false) {
        return Err("El archivo es demasiado grande (máximo 256 MB)".into());
    }
    let tmp = std::env::temp_dir().join(format!("serverhub-mod-{}.part", uuid::Uuid::new_v4()));
    let res = async {
        use std::io::Write;
        let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut total = 0u64;
        while let Some(chunk) = resp.chunk().await.map_err(|e| format!("Descarga interrumpida: {e}"))? {
            total += chunk.len() as u64;
            if total > MAX_DOWNLOAD {
                return Err("El archivo es demasiado grande (máximo 256 MB)".to_string());
            }
            f.write_all(&chunk).map_err(|e| e.to_string())?;
        }
        install_file(lay, &tmp, &name)
    }
    .await;
    let _ = fs::remove_file(&tmp);
    res.map(|_| name)
}

pub fn set_enabled(lay: &Layout, key: &str, enabled: bool) -> Result<(), String> {
    let (dir, ext, enabled_json, _) = files_parts(lay)?;
    let key = safe_name(key)?;
    let on_name = format!("{}.{ext}", key.strip_suffix(&format!(".{DISABLED_EXT}")).unwrap_or(key).strip_suffix(&format!(".{ext}")).unwrap_or(key));
    let base = on_name.strip_suffix(&format!(".{ext}")).unwrap_or(&on_name).to_string();
    if !dir.join(&on_name).is_file() && !dir.join(format!("{on_name}.{DISABLED_EXT}")).is_file() {
        return Err(format!("No existe {on_name}"));
    }
    if enabled_json {
        let mut l = read_enabled(dir);
        l.retain(|x| x != &base);
        if enabled {
            l.push(base);
        }
        write_enabled(dir, &l)
    } else {
        let (on, off) = (dir.join(&on_name), dir.join(format!("{on_name}.{DISABLED_EXT}")));
        if enabled && off.is_file() {
            let _ = fs::remove_file(&on);
            fs::rename(&off, &on).map_err(|e| e.to_string())
        } else if !enabled && on.is_file() {
            let _ = fs::remove_file(&off);
            fs::rename(&on, &off).map_err(|e| e.to_string())
        } else {
            Ok(())
        }
    }
}

pub fn remove_file(lay: &Layout, key: &str) -> Result<(), String> {
    let (dir, ext, enabled_json, managed) = files_parts(lay)?;
    let key = safe_name(key)?;
    let on_name = key.strip_suffix(&format!(".{DISABLED_EXT}")).unwrap_or(key).to_string();
    let base = on_name.strip_suffix(&format!(".{ext}")).unwrap_or(&on_name).to_string();
    if let Some(m) = managed {
        if m.join(&on_name).is_file() {
            return Err(format!("{base} lo instala ServerHub; puedes desactivarlo, pero no quitarlo."));
        }
    }
    for n in [on_name.clone(), format!("{on_name}.{DISABLED_EXT}")] {
        match fs::remove_file(dir.join(&n)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("No se pudo borrar {n}: {e}")),
        }
    }
    crate::modrinth::forget_file(dir, &on_name);
    if enabled_json {
        let mut l = read_enabled(dir);
        let before = l.len();
        l.retain(|x| x != &base);
        if l.len() != before {
            write_enabled(dir, &l)?;
        }
    }
    Ok(())
}

/// Texto «LEEME» del paquete para los jugadores.
pub fn pack_readme(server: &str, what: &str, installed: &str, steps: &str, files: &[String]) -> String {
    let mut t = format!("Paquete de mods de «{server}»\n{what}\nVersión del servidor: {installed}\n\nCómo instalarlo\n{steps}\n\nContenido ({})\n", files.len());
    for f in files {
        t.push_str(&format!("  - {f}\n"));
    }
    t
}

/// Crea un .zip con lo que cada jugador debe instalar. Devuelve cuántos mods incluye.
pub fn export_pack(p: &dyn GameProvider, inst: &ServerInstance, install: &Installation, lay: &Layout, dest: &Path) -> Result<usize, String> {
    use std::io::Write;
    let ver = crate::installer::installed_version(&install.path).unwrap_or_else(|| "(sin instalar)".into());
    let base = crate::installer::split_branch(&install.branch).0.to_string();
    let opts = zip::write::SimpleFileOptions::default();
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let (readme, names): (String, Vec<String>) = match lay {
        Layout::None(m) => return Err(m.to_string()),
        Layout::Ids => {
            let vals = providers::read_settings(p, inst);
            let mods = split_ids(vals.get("Mods").map(|s| s.as_str()).unwrap_or(""));
            let ws = split_ids(vals.get("WorkshopItems").map(|s| s.as_str()).unwrap_or(""));
            if mods.is_empty() && ws.is_empty() {
                return Err("El servidor no tiene mods".into());
            }
            let mut lines = vec!["Mods del Workshop (suscríbete a cada uno):".to_string()];
            lines.extend(ws.iter().map(|i| format!("  https://steamcommunity.com/sharedfiles/filedetails/?id={i}")));
            lines.push(String::new());
            lines.push("IDs de mod (el servidor los activa solos; en el juego se activan en «Mods»):".into());
            lines.extend(mods.iter().map(|i| format!("  {i}")));
            let names: Vec<String> = ws.iter().chain(mods.iter()).cloned().collect();
            let readme = pack_readme(&inst.name, "Project Zomboid", &ver, "Suscríbete en Steam a los elementos del Workshop indicados y activa los mismos mods al crear tu partida.", &names) + "\n" + &lines.join("\n") + "\n";
            (readme, names)
        }
        Layout::Files { dir, ext, enabled_json, .. } => {
            if !matches!(base.as_str(), "fabric" | "forge" | "neoforge") && !*enabled_json {
                return Err("Los plugins solo se instalan en el servidor: los jugadores no necesitan nada.".into());
            }
            let enabled = if *enabled_json { read_enabled(dir) } else { vec![] };
            let mut files = Vec::new();
            for e in fs::read_dir(dir).map_err(|e| format!("No hay carpeta de mods: {e}"))?.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                let Some(b) = n.strip_suffix(&format!(".{ext}")) else { continue };
                if *enabled_json && !enabled.iter().any(|x| x == b) {
                    continue;
                }
                files.push((n.clone(), e.path()));
            }
            files.sort();
            if files.is_empty() {
                return Err("No hay mods activos que exportar".into());
            }
            let folder = if *enabled_json { "Mods" } else { "mods" };
            for (n, path) in &files {
                entries.push((format!("{folder}/{n}"), fs::read(path).map_err(|e| format!("{n}: {e}"))?));
            }
            if *enabled_json {
                let l: Vec<String> = files.iter().map(|(n, _)| n.trim_end_matches(".tmod").to_string()).collect();
                entries.push(("Mods/enabled.json".into(), serde_json::to_vec_pretty(&l).unwrap_or_default()));
            }
            let names: Vec<String> = files.iter().map(|(n, _)| n.clone()).collect();
            let (what, steps) = if *enabled_json {
                ("Terraria con tModLoader", "1. Instala tModLoader (Steam) con la misma versión.\n2. Copia la carpeta «Mods» dentro de la carpeta de mods de tModLoader\n   (Documentos/My Games/Terraria/tModLoader/Mods), reemplazando enabled.json si quieres los mismos mods activos.\n3. Entra al servidor.")
            } else {
                ("Minecraft Java", "1. Instala el mismo cargador (Fabric, Forge o NeoForge) y la misma versión de Minecraft que indica la versión del servidor.\n2. Copia el contenido de la carpeta «mods» a la carpeta «mods» de tu Minecraft (.minecraft/mods).\n3. Entra al servidor.\nNota: puede incluir mods que solo necesita el servidor; no estorban.")
            };
            (pack_readme(&inst.name, what, &format!("{ver} ({base})"), steps, &names), names)
        }
    };
    entries.push(("LEEME.txt".into(), readme.into_bytes()));
    let f = fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut z = zip::ZipWriter::new(f);
    for (n, data) in &entries {
        z.start_file(n.as_str(), opts).map_err(|e| e.to_string())?;
        z.write_all(data).map_err(|e| e.to_string())?;
    }
    z.finish().map_err(|e| e.to_string())?;
    Ok(names.len())
}

fn valid_id(group: &str, v: &str) -> Result<(), String> {
    if v.is_empty() {
        return Err("Escribe un ID".into());
    }
    if v.contains([';', '\n', '\r', ' ', '=']) {
        return Err("El ID no puede llevar espacios, «;» ni «=»".into());
    }
    if group == "workshop" && !v.chars().all(|c| c.is_ascii_digit()) {
        return Err("El ID del Workshop es un número".into());
    }
    Ok(())
}

fn edit_ids(p: &dyn GameProvider, inst: &ServerInstance, group: &str, f: impl FnOnce(&mut Vec<String>) -> Result<(), String>) -> Result<(), String> {
    let key = group_key(group)?;
    let vals = providers::read_settings(p, inst);
    let mut list = split_ids(vals.get(key).map(|s| s.as_str()).unwrap_or(""));
    f(&mut list)?;
    providers::write_settings(p, inst, &HashMap::from([(key.to_string(), list.join(";"))]))
}

pub fn add_id(p: &dyn GameProvider, inst: &ServerInstance, group: &str, value: &str) -> Result<(), String> {
    let v = value.trim();
    valid_id(group, v)?;
    edit_ids(p, inst, group, |l| {
        if l.iter().any(|x| x == v) {
            return Err(format!("«{v}» ya está en la lista"));
        }
        l.push(v.to_string());
        Ok(())
    })
}

pub fn remove_id(p: &dyn GameProvider, inst: &ServerInstance, group: &str, value: &str) -> Result<(), String> {
    edit_ids(p, inst, group, |l| {
        l.retain(|x| x != value);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lay(dir: &Path, ext: &'static str, json: bool) -> Layout {
        Layout::Files { dir: dir.to_path_buf(), ext, enabled_json: json, managed_from: None }
    }

    fn listing(lay: &Layout) -> Vec<(String, bool)> {
        let Layout::Files { dir, ext, enabled_json, .. } = lay else { panic!() };
        let en = if *enabled_json { read_enabled(dir) } else { vec![] };
        let mut v: Vec<(String, bool)> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                if let Some(b) = n.strip_suffix(&format!(".{ext}")) {
                    Some((n.clone(), !*enabled_json || en.iter().any(|x| x == b)))
                } else if n.ends_with(".disabled") {
                    Some((n, false))
                } else {
                    None
                }
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn names() {
        assert!(safe_name("a.jar").is_ok());
        assert!(safe_name("../a.jar").is_err());
        assert!(safe_name("x/a.jar").is_err());
        assert!(safe_name("..").is_err());
        assert!(safe_name("").is_err());
        assert_eq!(name_from_url("https://x.io/d/Cool%20Mod.jar?v=1").as_deref(), Some("Cool Mod.jar"));
        assert_eq!(name_from_url("https://x.io/").as_deref(), None);
    }

    #[test]
    fn plugin_toggle_and_remove() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("Essentials.jar");
        fs::write(&src, b"x").unwrap();
        let dir = t.path().join("plugins");
        let l = lay(&dir, "jar", false);
        assert_eq!(add_files(&l, std::slice::from_ref(&src)).unwrap(), 1);
        assert_eq!(listing(&l), vec![("Essentials.jar".to_string(), true)]);
        set_enabled(&l, "Essentials.jar", false).unwrap();
        assert_eq!(listing(&l), vec![("Essentials.jar.disabled".to_string(), false)]);
        set_enabled(&l, "Essentials.jar.disabled", true).unwrap();
        assert_eq!(listing(&l), vec![("Essentials.jar".to_string(), true)]);
        remove_file(&l, "Essentials.jar").unwrap();
        assert!(listing(&l).is_empty());
    }

    #[test]
    fn rejects_wrong_extension() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("notes.txt");
        fs::write(&src, b"x").unwrap();
        let l = lay(&t.path().join("plugins"), "jar", false);
        assert!(add_files(&l, &[src]).is_err());
    }

    #[test]
    fn tmod_enabled_json() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("CalamityMod.tmod");
        fs::write(&src, b"x").unwrap();
        let dir = t.path().join("tml/Mods");
        let l = lay(&dir, "tmod", true);
        add_files(&l, &[src]).unwrap();
        assert_eq!(read_enabled(&dir), vec!["CalamityMod"]);
        set_enabled(&l, "CalamityMod.tmod", false).unwrap();
        assert!(read_enabled(&dir).is_empty());
        assert!(dir.join("CalamityMod.tmod").is_file());
        set_enabled(&l, "CalamityMod.tmod", true).unwrap();
        assert_eq!(read_enabled(&dir), vec!["CalamityMod"]);
        remove_file(&l, "CalamityMod.tmod").unwrap();
        assert!(read_enabled(&dir).is_empty());
        assert!(!dir.join("CalamityMod.tmod").exists());
    }

    #[test]
    fn locked_plugins_cannot_be_removed() {
        let t = tempfile::tempdir().unwrap();
        let m = t.path().join("install/plugins");
        fs::create_dir_all(&m).unwrap();
        fs::write(m.join("Geyser-Spigot.jar"), b"x").unwrap();
        let dir = t.path().join("plugins");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Geyser-Spigot.jar"), b"x").unwrap();
        let l = Layout::Files { dir, ext: "jar", enabled_json: false, managed_from: Some(m) };
        assert!(remove_file(&l, "Geyser-Spigot.jar").is_err());
        assert!(set_enabled(&l, "Geyser-Spigot.jar", false).is_ok());
    }

    #[test]
    fn export_pack_zips_enabled_mods_with_readme() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("mods");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.jar"), b"A").unwrap();
        fs::write(dir.join("b.jar.disabled"), b"B").unwrap();
        fs::write(dir.join(".serverhub-mods.json"), b"{}").unwrap();
        let ins_dir = t.path().join("ins");
        fs::create_dir_all(&ins_dir).unwrap();
        fs::write(ins_dir.join(crate::installer::MARKER), br#"{"version":"1.21.1-fabric0.16.9","javaMajor":21}"#).unwrap();
        let ins = Installation { id: "i".into(), provider: "minecraft".into(), app_id: 0, branch: "fabric:1.21.1".into(), path: ins_dir, buildid: None, managed: true };
        let inst = ServerInstance {
            id: "s".into(), name: "Mi servidor".into(), provider: "minecraft".into(), installation_id: "i".into(), server_name: "mi".into(),
            data_dir: t.path().to_path_buf(), admin_password: String::new(), auto_update_on_start: true, extra_args: vec![], memory_gb: None,
            upnp_off: false, created_at: chrono::Utc::now(), shared: None,
        };
        let lay = lay(&dir, "jar", false);
        let dest = t.path().join("pack.zip");
        assert_eq!(export_pack(&crate::providers::minecraft::Minecraft, &inst, &ins, &lay, &dest).unwrap(), 1);
        let mut z = zip::ZipArchive::new(fs::File::open(&dest).unwrap()).unwrap();
        let mut names: Vec<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().to_string()).collect();
        names.sort();
        assert_eq!(names, vec!["LEEME.txt", "mods/a.jar"]);
        // Paper no tiene paquete para jugadores.
        let paper = Installation { branch: "paper".into(), ..ins.clone() };
        assert!(export_pack(&crate::providers::minecraft::Minecraft, &inst, &paper, &lay, &t.path().join("x.zip")).is_err());
    }

    #[test]
    fn readme_lists_files() {
        let t = pack_readme("Mi servidor", "Minecraft Java", "1.21.1-fabric0.16.9", "1. Haz algo", &["a.jar".into(), "b.jar".into()]);
        assert!(t.contains("«Mi servidor»") && t.contains("1.21.1-fabric0.16.9") && t.contains("(2)") && t.contains("  - b.jar"));
    }

    #[test]
    fn id_validation() {
        assert!(valid_id("workshop", "12345").is_ok());
        assert!(valid_id("workshop", "abc").is_err());
        assert!(valid_id("mods", "Mod A").is_err());
        assert!(valid_id("mods", "a;b").is_err());
        assert!(valid_id("mods", "ModManager").is_ok());
    }
}
