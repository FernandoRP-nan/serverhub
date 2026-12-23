//! Importación de mundos y servidores ya existentes (carpeta o .zip) a una instancia nueva.
//! El origen nunca se modifica: todo se copia.

use crate::models::ServerInstance;
use crate::providers::common::world_dir;
use crate::providers::{ini, GameProvider};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    JavaServer,
    JavaWorld,
    BedrockServer,
    BedrockWorld,
    Terraria,
    Zomboid,
}

impl Kind {
    fn provider(self) -> &'static str {
        match self {
            Kind::JavaServer | Kind::JavaWorld => "minecraft",
            Kind::BedrockServer | Kind::BedrockWorld => "minecraft-bedrock",
            Kind::Terraria => "terraria",
            Kind::Zomboid => "zomboid",
        }
    }
    fn describe(self) -> &'static str {
        match self {
            Kind::JavaServer => "un servidor de Minecraft: Java",
            Kind::JavaWorld => "un mundo de Minecraft: Java",
            Kind::BedrockServer => "un servidor de Minecraft: Bedrock",
            Kind::BedrockWorld => "un mundo de Minecraft: Bedrock",
            Kind::Terraria => "un mundo de Terraria",
            Kind::Zomboid => "un servidor de Project Zomboid",
        }
    }
}

/// Origen preparado: carpeta lista para leer (si venía en .zip, extraída a una carpeta temporal que se borra al soltarlo).
pub struct Staged {
    root: PathBuf,
    /// Nombre propuesto para el mundo (nombre de la carpeta o del archivo, sin extensión).
    name: String,
    /// Origen de un único archivo `.wld`.
    only_file: Option<String>,
    cleanup: Option<PathBuf>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(c) = &self.cleanup {
            let _ = fs::remove_dir_all(c);
        }
    }
}

fn clean_name(s: &str) -> String {
    let n: String = s.chars().filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r')).collect();
    let n = n.trim().trim_matches('.').to_string();
    if n.is_empty() { "world".into() } else { n }
}

fn extract_zip(zip_path: &Path, to: &Path) -> Result<(), String> {
    let f = fs::File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("No se pudo leer el .zip: {e}"))?;
    for i in 0..z.len() {
        let mut entry = z.by_index(i).map_err(|e| e.to_string())?;
        // Rutas con `..` o absolutas se ignoran.
        let Some(rel) = entry.enclosed_name() else { continue };
        let out = to.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        } else {
            if let Some(p) = out.parent() {
                fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let mut f = fs::File::create(&out).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub fn stage(source: &Path) -> Result<Staged, String> {
    if source.is_dir() {
        let name = source.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        return Ok(Staged { root: source.to_path_buf(), name: clean_name(&name), only_file: None, cleanup: None });
    }
    if !source.is_file() {
        return Err(format!("No existe: {}", source.display()));
    }
    let ext = source.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let stem = source.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    match ext.as_str() {
        "zip" | "mcworld" | "mctemplate" => {
            let tmp = crate::util::serverhub_root().join("tmp").join(format!("import-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
            let mut st = Staged { root: tmp.clone(), name: clean_name(&stem), only_file: None, cleanup: Some(tmp.clone()) };
            extract_zip(source, &tmp)?;
            st.root = tmp;
            Ok(st)
        }
        "wld" => {
            let parent = source.parent().ok_or("Ruta no válida")?.to_path_buf();
            Ok(Staged {
                root: parent,
                name: clean_name(&stem),
                only_file: source.file_name().map(|n| n.to_string_lossy().to_string()),
                cleanup: None,
            })
        }
        _ => Err("Elige una carpeta, un .zip o un mundo de Terraria (.wld)".into()),
    }
}

fn list(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn wld_files(dir: &Path) -> Vec<PathBuf> {
    list(dir)
        .into_iter()
        .filter(|p| p.is_file() && p.extension().map(|e| e.eq_ignore_ascii_case("wld")).unwrap_or(false))
        .collect()
}

fn zomboid_names(dir: &Path) -> Vec<String> {
    let server = dir.join("Server");
    if !server.is_dir() {
        return vec![];
    }
    list(&server)
        .into_iter()
        .filter(|p| p.is_file() && p.extension().map(|e| e == "ini").unwrap_or(false))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .collect()
}

fn classify(dir: &Path, only_file: bool) -> Option<Kind> {
    if only_file || !wld_files(dir).is_empty() {
        return Some(Kind::Terraria);
    }
    if dir.join("server.properties").is_file() {
        let bedrock = dir.join("worlds").is_dir()
            || dir.join("bedrock_server").exists()
            || dir.join("bedrock_server.exe").exists()
            || fs::read_to_string(dir.join("server.properties")).map(|t| ini::get(&t, "server-name").is_some()).unwrap_or(false);
        return Some(if bedrock { Kind::BedrockServer } else { Kind::JavaServer });
    }
    if dir.join("level.dat").is_file() {
        return Some(if dir.join("db").is_dir() { Kind::BedrockWorld } else { Kind::JavaWorld });
    }
    if !zomboid_names(dir).is_empty() {
        return Some(Kind::Zomboid);
    }
    if dir.join("worlds").is_dir() && (dir.join("allowlist.json").is_file() || dir.join("permissions.json").is_file()) {
        return Some(Kind::BedrockServer);
    }
    None
}

/// Busca (hasta 3 niveles) la carpeta que contiene lo importable.
fn detect(st: &Staged) -> Option<(Kind, PathBuf)> {
    if st.only_file.is_some() {
        return Some((Kind::Terraria, st.root.clone()));
    }
    let mut level = vec![st.root.clone()];
    for _ in 0..4 {
        for d in &level {
            if let Some(k) = classify(d, false) {
                return Some((k, d.clone()));
            }
        }
        level = level.iter().flat_map(|d| list(d)).filter(|p| p.is_dir()).collect();
    }
    None
}

pub struct Plan {
    staged: Staged,
    kind: Kind,
    dir: PathBuf,
    /// Nombre de servidor impuesto por lo importado (Zomboid), si lo hay.
    pub server_name: Option<String>,
}

pub fn plan(provider_id: &str, source: &Path) -> Result<Plan, String> {
    let staged = stage(source)?;
    let (kind, dir) = detect(&staged).ok_or_else(|| {
        "No encontré nada importable ahí. Elige la carpeta del mundo o del servidor (o un .zip con ella).".to_string()
    })?;
    if kind.provider() != provider_id {
        return Err(format!("Eso es {}: elige ese juego en la lista.", kind.describe()));
    }
    let server_name = if kind == Kind::Zomboid {
        let names = zomboid_names(&dir);
        let with_save = names.iter().find(|n| dir.join("Saves/Multiplayer").join(n).is_dir());
        with_save.or(names.first()).cloned()
    } else {
        None
    };
    Ok(Plan { staged, kind, dir, server_name })
}

/// Copia sin los programas ni los registros (se vuelven a generar).
fn copy_filtered(src: &Path, dst: &Path, skip_top: &[&str]) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if skip_top.contains(&name.as_str()) {
            continue;
        }
        let ft = e.file_type()?;
        if ft.is_dir() {
            crate::util::copy_dir_all(&e.path(), &dst.join(&name))?;
        } else if name.ends_with(".jar") || name.ends_with(".sh") || name.ends_with(".bat") || name == "session.lock" {
            continue;
        } else {
            fs::copy(e.path(), dst.join(&name))?;
        }
    }
    Ok(())
}

fn io<T>(r: std::io::Result<T>) -> Result<T, String> {
    r.map_err(|e| e.to_string())
}

/// Vuelca lo detectado en la carpeta de la instancia. Devuelve avisos para el usuario.
pub fn apply(plan: &Plan, p: &dyn GameProvider, inst: &ServerInstance) -> Result<Vec<String>, String> {
    p.create_data(inst, &[])?;
    let dst = world_dir(inst);
    let src = &plan.dir;
    let mut notes = Vec::new();
    match plan.kind {
        Kind::JavaServer => {
            io(copy_filtered(src, &dst, &["logs", "cache", "libraries", "versions", "crash-reports"]))?;
            let props = fs::read_to_string(dst.join("server.properties")).unwrap_or_default();
            let level = ini::get(&props, "level-name").filter(|s| !s.is_empty()).unwrap_or_else(|| "world".into());
            if !dst.join(&level).join("level.dat").is_file() {
                notes.push(format!("No encontré la carpeta del mundo «{level}» dentro del servidor: se creará uno nuevo al iniciar."));
            } else if !level.starts_with("world") {
                notes.push(format!("El mundo se llama «{level}». Para compartirlo con amigos, ServerHub solo sincroniza carpetas cuyo nombre empiece por «world»."));
            }
        }
        Kind::JavaWorld => {
            io(crate::util::copy_dir_all(src, &dst.join("world")))?;
            let _ = fs::remove_file(dst.join("world/session.lock"));
        }
        Kind::BedrockServer => {
            for f in ["server.properties", "allowlist.json", "permissions.json"] {
                if src.join(f).is_file() {
                    io(fs::copy(src.join(f), dst.join(f)))?;
                }
            }
            for d in ["worlds", "config"] {
                if src.join(d).is_dir() {
                    io(crate::util::copy_dir_all(&src.join(d), &dst.join(d)))?;
                }
            }
        }
        Kind::BedrockWorld => {
            let name = &plan.staged.name;
            io(crate::util::copy_dir_all(src, &dst.join("worlds").join(name)))?;
            let path = dst.join("server.properties");
            let c = fs::read_to_string(&path).unwrap_or_default();
            io(fs::write(&path, ini::set(&c, "level-name", name)))?;
        }
        Kind::Terraria => {
            let wlds = match &plan.staged.only_file {
                Some(f) => vec![src.join(f)],
                None => wld_files(src),
            };
            let newest = wlds
                .iter()
                .max_by_key(|w| fs::metadata(w).and_then(|m| m.modified()).ok())
                .cloned()
                .ok_or("No hay ningún mundo (.wld)")?;
            if wlds.len() > 1 {
                notes.push(format!(
                    "Había {} mundos; se importó el más reciente ({}).",
                    wlds.len(),
                    newest.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
            let stem = newest.file_stem().unwrap_or_default().to_string_lossy().to_string();
            for suffix in [".wld", ".wld.bak", ".twld"] {
                let from = src.join(format!("{stem}{suffix}"));
                if from.is_file() {
                    io(fs::copy(&from, dst.join(format!("{}{suffix}", inst.server_name))))?;
                }
            }
            if src.join("serverconfig.txt").is_file() {
                let text = io(fs::read_to_string(src.join("serverconfig.txt")))?;
                // El mundo y su ruta los pone ServerHub al arrancar.
                let kept: String = text
                    .split_inclusive('\n')
                    .filter(|l| {
                        let k = l.trim_start().split('=').next().unwrap_or("").trim();
                        !matches!(k, "world" | "worldpath" | "banlist")
                    })
                    .collect();
                io(fs::write(dst.join("serverconfig.txt"), kept))?;
            }
            if src.join("banlist.txt").is_file() {
                io(fs::copy(src.join("banlist.txt"), dst.join("banlist.txt")))?;
            }
            if src.join("tml").is_dir() {
                io(crate::providers::common::copy_dir_except(&src.join("tml"), &dst.join("tml"), &["Logs"]))?;
            }
        }
        Kind::Zomboid => {
            let name = plan.server_name.clone().ok_or("No encontré el nombre del servidor")?;
            let dd = &inst.data_dir;
            io(fs::create_dir_all(dd.join("Server")))?;
            for suffix in [".ini", "_SandboxVars.lua", "_spawnpoints.lua", "_spawnregions.lua"] {
                let from = src.join("Server").join(format!("{name}{suffix}"));
                if from.is_file() {
                    io(fs::copy(&from, dd.join("Server").join(format!("{name}{suffix}"))))?;
                }
            }
            for n in [name.clone(), format!("{name}_player")] {
                let from = src.join("Saves/Multiplayer").join(&n);
                if from.is_dir() {
                    io(crate::util::copy_dir_all(&from, &dd.join("Saves/Multiplayer").join(&n)))?;
                }
            }
            let db = src.join("db").join(format!("{name}.db"));
            if db.is_file() {
                io(fs::create_dir_all(dd.join("db")))?;
                io(fs::copy(&db, dd.join("db").join(format!("{name}.db"))))?;
            }
            if !dd.join("Saves/Multiplayer").join(&name).is_dir() {
                notes.push("Solo había configuración, sin partida guardada: el mundo se creará al iniciar.".into());
            }
        }
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::Registry;
    use std::collections::HashSet;

    fn inst(dir: &Path, provider: &str, server_name: &str) -> ServerInstance {
        ServerInstance {
            id: "i".into(), name: "Importado".into(), provider: provider.into(), installation_id: "x".into(),
            server_name: server_name.into(), data_dir: dir.to_path_buf(), admin_password: "pw".into(),
            auto_update_on_start: false, extra_args: vec![], memory_gb: None, upnp_off: false,
            created_at: chrono::Utc::now(), shared: None,
        }
    }

    fn run(provider: &str, src: &Path, server_name: &str) -> (tempfile::TempDir, ServerInstance, Vec<String>) {
        let reg = Registry::new();
        let p = reg.get(provider).unwrap();
        let plan = plan(provider, src).unwrap();
        let out = tempfile::tempdir().unwrap();
        let i = inst(out.path(), provider, plan.server_name.as_deref().unwrap_or(server_name));
        let notes = apply(&plan, p, &i).unwrap();
        let ports = p.allocate_ports(&HashSet::new());
        p.apply_ports(&i, &ports).unwrap();
        (out, i, notes)
    }

    #[test]
    fn java_world_and_server() {
        let s = tempfile::tempdir().unwrap();
        let w = s.path().join("MiMundo");
        fs::create_dir_all(w.join("region")).unwrap();
        fs::write(w.join("level.dat"), "x").unwrap();
        let (o, i, _) = run("minecraft", &w, "mi_mundo");
        assert!(world_dir(&i).join("world/level.dat").is_file());
        assert!(world_dir(&i).join("world/region").is_dir());
        drop(o);

        let sv = s.path().join("srv");
        fs::create_dir_all(sv.join("mundo2")).unwrap();
        fs::create_dir_all(sv.join("plugins")).unwrap();
        fs::create_dir_all(sv.join("logs")).unwrap();
        fs::write(sv.join("mundo2/level.dat"), "x").unwrap();
        fs::write(sv.join("plugins/a.jar"), "x").unwrap();
        fs::write(sv.join("server.jar"), "x").unwrap();
        fs::write(sv.join("server.properties"), "level-name=mundo2\nserver-port=1234\n").unwrap();
        let (_o, i, notes) = run("minecraft", &sv, "srv");
        let d = world_dir(&i);
        assert!(d.join("mundo2/level.dat").is_file() && d.join("plugins/a.jar").is_file());
        assert!(!d.join("server.jar").exists() && !d.join("logs").exists());
        assert!(!notes.is_empty()); // nombre que no empieza por «world»
        let props = fs::read_to_string(d.join("server.properties")).unwrap();
        assert_eq!(ini::get(&props, "server-port").as_deref(), Some("25565"));
    }

    #[test]
    fn wrong_game_is_explained() {
        let s = tempfile::tempdir().unwrap();
        fs::write(s.path().join("Mundo.wld"), "x").unwrap();
        let e = plan("minecraft", s.path()).err().unwrap();
        assert!(e.contains("Terraria"));
        assert!(plan("minecraft", &s.path().join("nada")).is_err());
    }

    #[test]
    fn terraria_wld_file_and_zip() {
        let s = tempfile::tempdir().unwrap();
        let f = s.path().join("Mundo.wld");
        fs::write(&f, "w").unwrap();
        fs::write(s.path().join("Mundo.twld"), "t").unwrap();
        let (_o, i, _) = run("terraria", &f, "importado");
        assert!(world_dir(&i).join("importado.wld").is_file());
        assert!(world_dir(&i).join("importado.twld").is_file());

        let z = s.path().join("m.zip");
        {
            let mut w = zip::ZipWriter::new(fs::File::create(&z).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("carpeta/Otro.wld", o).unwrap();
            std::io::Write::write_all(&mut w, b"w").unwrap();
            w.finish().unwrap();
        }
        let (_o, i, _) = run("terraria", &z, "otro");
        assert!(world_dir(&i).join("otro.wld").is_file());
    }

    #[test]
    fn bedrock_world_zip_and_zomboid() {
        let s = tempfile::tempdir().unwrap();
        let z = s.path().join("Mi mundo.mcworld");
        {
            let mut w = zip::ZipWriter::new(fs::File::create(&z).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("level.dat", o).unwrap();
            w.start_file("db/000003.log", o).unwrap();
            w.finish().unwrap();
        }
        let (_o, i, _) = run("minecraft-bedrock", &z, "mi_mundo");
        assert!(world_dir(&i).join("worlds/Mi mundo/db/000003.log").is_file());
        let props = fs::read_to_string(world_dir(&i).join("server.properties")).unwrap();
        assert_eq!(ini::get(&props, "level-name").as_deref(), Some("Mi mundo"));

        let zb = s.path().join("zb");
        fs::create_dir_all(zb.join("Server")).unwrap();
        fs::create_dir_all(zb.join("Saves/Multiplayer/mapa")).unwrap();
        fs::write(zb.join("Server/mapa.ini"), "PublicName=x\n").unwrap();
        fs::write(zb.join("Saves/Multiplayer/mapa/map_t.bin"), "x").unwrap();
        let (_o, i, _) = run("zomboid", &zb, "ignorado");
        assert_eq!(i.server_name, "mapa");
        assert!(i.data_dir.join("Saves/Multiplayer/mapa/map_t.bin").is_file());
        assert!(i.data_dir.join("Server/mapa.ini").is_file());
    }
}
