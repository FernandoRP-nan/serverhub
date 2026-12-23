//! Piezas compartidas por los juegos que no son de Steam (Minecraft, Bedrock, Terraria).

use super::*;
use std::path::Path;
use crate::config::{ConfigDoc, Section};
use std::fs;

/// Carpeta de trabajo del servidor: todo lo que le pertenece (mundo, configuración, plugins) cuelga de aquí.
pub fn world_dir(inst: &ServerInstance) -> PathBuf {
    inst.data_dir.join("Worlds").join(&inst.server_name)
}

/// Ficheros de la raíz de la carpeta del servidor que se sincronizan con los amigos.
pub const SYNC_FILES: &[&str] = &[
    "server.properties",
    "serverconfig.txt",
    "eula.txt",
    "ops.json",
    "whitelist.json",
    "banned-players.json",
    "banned-ips.json",
    "allowlist.json",
    "permissions.json",
    "banlist.txt",
    "bukkit.yml",
    "spigot.yml",
    "commands.yml",
    "serverconfig.xml",
    "serverhub.ini",
    "PalWorldSettings.ini",
    "adminlist.txt",
    "bannedlist.txt",
    "permittedlist.txt",
    "server-admin.xml",
];

/// ¿Esta ruta (relativa a la carpeta del servidor) forma parte de lo que se sincroniza?
/// Solo mundo, configuración y datos de plugins/mods: nunca ejecutables, registros ni cachés.
pub fn is_synced_rel(rel: &[&str]) -> bool {
    let Some((first, rest)) = rel.split_first() else { return false };
    if rest.is_empty() {
        return SYNC_FILES.contains(first)
            || first.ends_with(".wld")
            || first.ends_with(".wld.bak")
            || first.ends_with(".twld");
    }
    let dir_ok = first.starts_with("world") || matches!(*first, "plugins" | "config" | "defaultconfigs" | "tml" | "mods");
    if !dir_ok {
        return false;
    }
    let last = rest.last().copied().unwrap_or("");
    if rest.iter().any(|s| matches!(*s, "logs" | "Logs" | "cache" | "crash-reports" | "Crashes")) {
        return false;
    }
    if last.ends_with(".jar") || last.ends_with(".jar.disabled") {
        // Los programas se descargan en cada PC, pero los plugins y mods que el usuario añadió viajan con el grupo
        // (solo los que están directamente en plugins/ o mods/, y no los que instala ServerHub).
        return matches!(*first, "plugins" | "mods") && rest.len() == 1 && !is_managed_jar(last);
    }
    true
}

/// Plugins que ServerHub copia desde la instalación en cada inicio (Geyser y Floodgate): no se sincronizan.
pub const MANAGED_JARS: &[&str] = &["Geyser-Spigot.jar", "floodgate-spigot.jar"];

pub fn is_managed_jar(file: &str) -> bool {
    let f = file.strip_suffix(".disabled").unwrap_or(file);
    MANAGED_JARS.contains(&f)
}

/// Líneas de `.stignore` (Syncthing) equivalentes a `is_synced_rel` para el servidor `n`.
pub fn stignore_lines(n: &str) -> Vec<String> {
    let w = format!("/Worlds/{n}");
    // El primer patrón que coincide gana: primero los plugins de ServerHub (fuera), luego los plugins y mods del
    // usuario (dentro) y por último el resto de programas (fuera).
    let mut v: Vec<String> = Vec::new();
    for j in MANAGED_JARS {
        v.push(format!("{w}/plugins/{j}"));
        v.push(format!("{w}/plugins/{j}.disabled"));
    }
    for d in ["plugins", "mods"] {
        v.push(format!("!{w}/{d}/*.jar"));
        v.push(format!("!{w}/{d}/*.jar.disabled"));
    }
    v.extend([
        format!("{w}/**/*.jar"),
        format!("{w}/**/logs"),
        format!("{w}/**/Logs"),
        format!("{w}/**/cache"),
        format!("{w}/**/crash-reports"),
        format!("{w}/**/Crashes"),
    ]);
    for f in SYNC_FILES {
        v.push(format!("!{w}/{f}"));
    }
    for g in ["*.wld", "*.wld.bak", "*.twld"] {
        v.push(format!("!{w}/{g}"));
    }
    for d in ["world*", "plugins", "config", "defaultconfigs", "tml", "mods"] {
        v.push(format!("!{w}/{d}"));
    }
    v
}

/// Escribe un fichero reemplazándolo de forma atómica (con copia `.bak` si ya existía).
pub fn write_config_atomic(path: &Path, content: &str) -> Result<(), String> {
    if path.is_file() {
        let mut bak = path.to_path_buf().into_os_string();
        bak.push(".bak");
        fs::copy(path, PathBuf::from(bak)).map_err(|e| format!("No se pudo crear la copia .bak: {e}"))?;
    }
    let mut tmp = path.to_path_buf().into_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, content).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Metadatos en español de una clave: (clave, sección, etiqueta, descripción).
pub type Meta = (&'static str, &'static str, &'static str, &'static str);

/// Reordena un documento generado automáticamente en secciones con etiquetas y descripciones propias.
/// Lo que no esté en `metas` queda en «Otros».
pub fn regroup(doc: ConfigDoc, sections: &[(&str, &str)], metas: &[Meta]) -> ConfigDoc {
    let mut out: Vec<Section> = sections
        .iter()
        .map(|(id, label)| Section { id: id.to_string(), label: label.to_string(), icon: None, fields: vec![] })
        .collect();
    let mut other = Section { id: "other".into(), label: "Otros".into(), icon: None, fields: vec![] };
    for mut f in doc.sections.into_iter().flat_map(|s| s.fields) {
        match metas.iter().find(|m| m.0 == f.path) {
            Some((_, sec, label, desc)) => {
                f.label = label.to_string();
                if !desc.is_empty() {
                    f.description = desc.to_string();
                }
                match out.iter_mut().find(|s| s.id == *sec) {
                    Some(s) => s.fields.push(f),
                    None => other.fields.push(f),
                }
            }
            None => other.fields.push(f),
        }
    }
    out.push(other);
    out.retain(|s| !s.fields.is_empty());
    ConfigDoc { sections: out, ..doc }
}

/// Aplica cambios del editor visual a un fichero `clave=valor`, con copia `.bak`.
pub fn apply_ini_file(path: &Path, changes: &HashMap<String, serde_json::Value>, write: bool) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?;
    let out = crate::config::apply_changes(crate::config::Fmt::Ini, &text, changes)?;
    if !write || out == text {
        return Ok(());
    }
    write_config_atomic(path, &out)
}

/// Documento del editor visual para un fichero `clave=valor` (con aviso si aún no existe).
pub fn ini_doc(path: &Path, id: &str, label: &str, sections: &[(&str, &str)], metas: &[Meta]) -> ConfigDoc {
    match fs::read_to_string(path) {
        Ok(t) => regroup(crate::config::build_ini_doc(id, label, "ini", &t), sections, metas),
        Err(_) => ConfigDoc::empty(id, label, "ini", "El archivo aún no existe: se crea al iniciar el servidor una vez."),
    }
}

/// Primer número entero dentro de `text` tras `after` (sin distinguir mayúsculas).
pub fn int_after(text: &str, after: &str) -> Option<u32> {
    let low = text.to_lowercase();
    let i = low.find(&after.to_lowercase())? + after.len();
    let digits: String = low[i..].trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Copia `src` en `dst` sin las carpetas indicadas de la raíz.
pub fn copy_dir_except(src: &Path, dst: &Path, skip: &[&str]) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if skip.contains(&name.as_str()) {
            continue;
        }
        if e.file_type()?.is_dir() {
            crate::util::copy_dir_all(&e.path(), &dst.join(&name))?;
        } else {
            fs::copy(e.path(), dst.join(&name))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synced_paths() {
        assert!(is_synced_rel(&["server.properties"]));
        assert!(is_synced_rel(&["world", "level.dat"]));
        assert!(is_synced_rel(&["world_nether", "DIM-1", "region", "r.0.0.mca"]));
        assert!(is_synced_rel(&["plugins", "Geyser-Spigot", "config.yml"]));
        assert!(is_synced_rel(&["plugins", "floodgate", "key.pem"]));
        assert!(is_synced_rel(&["mundo.wld"]));
        assert!(is_synced_rel(&["tml", "Mods", "enabled.json"]));
        assert!(!is_synced_rel(&["plugins", "Geyser-Spigot.jar"]));
        assert!(!is_synced_rel(&["plugins", "floodgate-spigot.jar.disabled"]));
        assert!(is_synced_rel(&["plugins", "Essentials.jar"]));
        assert!(is_synced_rel(&["plugins", "Essentials.jar.disabled"]));
        assert!(is_synced_rel(&["mods", "fabric-api.jar"]));
        assert!(is_synced_rel(&["config", "sodium-options.json"]));
        assert!(!is_synced_rel(&["mods", "sub", "x.jar"]));
        assert!(!is_synced_rel(&["world", "datapacks", "x.jar"]));
        assert!(!is_synced_rel(&["logs", "latest.log"]));
        assert!(!is_synced_rel(&["libraries", "x", "y.jar"]));
        assert!(!is_synced_rel(&["bedrock_server"]));
        assert!(!is_synced_rel(&["behavior_packs", "a"]));
        assert!(!is_synced_rel(&["world", "logs", "x"]));
        assert!(!is_synced_rel(&["tml", "Logs", "tML.log"]));
        assert!(!is_synced_rel(&[]));
        assert!(!is_synced_rel(&["world"]));
    }

    #[test]
    fn ints() {
        assert_eq!(int_after("There are 2 of a max of 20 players online:", "There are"), Some(2));
        assert_eq!(int_after("x", "There are"), None);
    }
}
