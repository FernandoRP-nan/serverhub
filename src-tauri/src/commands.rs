use crate::import;
use crate::models::{Config, Installation, ServerInstance};
use crate::process::{ProcessManager, ServerStatus, StartPlan};
use crate::providers::{self, BranchInfo, ConfigFile, GameProvider, Registry, SettingDef};
use crate::steam::{self, UpdateStatus};
use crate::store::Store;
use crate::util::{self, serverhub_root, slugify};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};

pub struct AppState {
    pub store: Store,
    pub procs: ProcessManager,
    pub registry: Registry,
    pub sync: crate::sharing::SyncManager,
    pub cloud: crate::cloud::CloudManager,
    pub tunnel: crate::tunnel::TunnelManager,
    pub shutdown: crate::autoshutdown::AutoShutdown,
}

type Res<T> = Result<T, String>;

// ---------- tipos para el frontend ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: String,
    pub display_name: String,
    pub steam_app_id: Option<u32>,
    pub branches: Vec<BranchInfo>,
    pub settings: Vec<SettingDef>,
    /// Rama que se preselecciona al crear un servidor.
    pub default_branch: String,
    /// El servidor es de Java con memoria configurable.
    pub uses_memory: bool,
    /// Protocolo del puerto principal ("udp" | "tcp").
    pub protocol: String,
    pub supports_tunnel: bool,
    /// Crear el servidor implica aceptar un EULA (Minecraft).
    pub needs_eula: bool,
    pub uses_admin_password: bool,
    /// Cómo entra un jugador (para la tarjeta «Cómo unirse»).
    pub join_hint: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceInfo {
    #[serde(flatten)]
    pub instance: ServerInstance,
    pub status: ServerStatus,
    pub ports: Vec<u16>,
    pub branch: String,
    pub buildid: Option<String>,
    pub install_path: PathBuf,
    /// El directorio de instalación tiene el servidor descargado.
    pub installed: bool,
    pub install_managed: bool,
    /// Motivo del último fallo (caída o actualización) si el estado es crashed/updateFailed.
    pub failure: Option<crate::process::Failure>,
    /// Servidor recuperado tras reiniciar ServerHub: sin consola interactiva.
    pub reattached: bool,
    /// Argumentos extra con comillas estilo shell, para mostrar en el campo de texto.
    pub extra_args_text: String,
    /// RAM total de este PC (GB).
    pub total_ram_gb: u32,
    /// Memoria que se usaría en "Automático" (GB).
    pub auto_memory_gb: u32,
    /// Memoria (-Xmx) que se pasará realmente al arrancar (GB).
    pub effective_memory_gb: u32,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct InstancePatch {
    pub admin_password: Option<String>,
    pub auto_update_on_start: Option<bool>,
    pub extra_args: Option<Vec<String>>,
    /// Memoria del servidor en GB para este PC; 0 = automática.
    pub memory_gb: Option<u32>,
    /// ServerHub abre los puertos por UPnP (juegos distintos de Project Zomboid).
    pub auto_upnp: Option<bool>,
}

// ---------- helpers ----------

fn provider<'a>(s: &'a AppState, id: &str) -> Res<&'a dyn GameProvider> {
    s.registry.get(id)
}

fn info(s: &AppState, cfg: &Config, inst: &ServerInstance) -> Res<InstanceInfo> {
    let p = provider(s, &inst.provider)?;
    let ins = cfg.installation(&inst.installation_id)?;
    let installed = ins.is_installed();
    let build = ins.installed_build();
    Ok(InstanceInfo {
        instance: inst.clone(),
        status: s.procs.status(&inst.id),
        ports: p.ports(inst),
        branch: ins.branch.clone(),
        buildid: build.or_else(|| ins.buildid.clone()),
        install_path: ins.path.clone(),
        installed,
        install_managed: ins.managed,
        failure: s.procs.failure(&inst.id),
        reattached: s.procs.is_reattached(&inst.id),
        extra_args_text: join_args(&inst.extra_args),
        total_ram_gb: crate::memory::total_gb(crate::memory::total_bytes()),
        auto_memory_gb: crate::memory::auto_gb(crate::memory::total_bytes()),
        effective_memory_gb: crate::memory::effective_gb(inst.memory_gb, crate::memory::total_bytes()),
    })
}

fn used_ports(s: &AppState, cfg: &Config) -> HashSet<u16> {
    let mut set = HashSet::new();
    for i in &cfg.instances {
        if let Ok(p) = s.registry.get(&i.provider) {
            set.extend(p.ports(i));
        }
    }
    set
}

pub fn ensure_installation(
    cfg: &mut Config,
    p: &dyn GameProvider,
    branch: &str,
) -> Res<String> {
    let branch = if branch.trim().is_empty() { p.default_branch() } else { branch.trim() };
    // Los juegos que no usan Steam llevan app_id 0 (se instalan con el instalador propio).
    let app_id = p.steam_app_id().unwrap_or(0);
    if let Some(i) = cfg
        .installations
        .iter()
        .find(|i| i.provider == p.id() && i.branch == branch)
    {
        return Ok(i.id.clone());
    }
    let id = uuid::Uuid::new_v4().to_string();
    cfg.installations.push(Installation {
        id: id.clone(),
        provider: p.id().into(),
        app_id,
        branch: branch.into(),
        path: serverhub_root()
            .join("installs")
            .join(format!("{}-{}", p.id(), slugify(branch))),
        buildid: None,
        managed: true,
    });
    Ok(id)
}

fn is_inside(child: &Path, parent: &Path) -> bool {
    child.starts_with(parent) && child != parent
}

fn ensure_stopped(s: &AppState, id: &str) -> Res<()> {
    if s.procs.status(id).is_active() {
        Err("Detén el servidor antes de hacer esto".into())
    } else {
        Ok(())
    }
}

fn config_file(p: &dyn GameProvider, inst: &ServerInstance, file_id: &str) -> Res<ConfigFile> {
    p.config_files(inst)
        .into_iter()
        .find(|f| f.id == file_id)
        .ok_or_else(|| format!("Fichero desconocido: {file_id}"))
}

fn other_running_on_install(s: &AppState, cfg: &Config, inst: &ServerInstance) -> bool {
    cfg.instances.iter().any(|o| {
        o.id != inst.id
            && o.installation_id == inst.installation_id
            && s.procs.status(&o.id).is_active()
    })
}

/// Divide un texto en argumentos con comillas estilo shell (simples y dobles).
pub fn split_args(text: &str) -> Res<Vec<String>> {
    shlex::split(text).ok_or_else(|| "Comillas sin cerrar en los argumentos".to_string())
}

/// Une argumentos citando los que lo necesiten (inverso de `split_args`).
pub fn join_args(args: &[String]) -> String {
    shlex::try_join(args.iter().map(String::as_str)).unwrap_or_else(|_| args.join(" "))
}

#[tauri::command]
pub fn parse_args(text: String) -> Res<Vec<String>> {
    split_args(&text)
}

#[tauri::command]
pub fn get_autostart(app: AppHandle) -> Res<bool> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Res<()> {
    use tauri_plugin_autostart::ManagerExt;
    let m = app.autolaunch();
    if enabled { m.enable() } else { m.disable() }.map_err(|e| e.to_string())
}

// ---------- comandos ----------

#[tauri::command]
pub fn list_providers(s: State<'_, AppState>) -> Vec<ProviderInfo> {
    s.registry
        .all()
        .map(|p| ProviderInfo {
            id: p.id().into(),
            display_name: p.display_name().into(),
            steam_app_id: p.steam_app_id(),
            branches: p.known_branches(),
            settings: p.common_settings(),
            default_branch: p.default_branch().into(),
            uses_memory: p.uses_memory(),
            protocol: p.protocol().as_str().into(),
            supports_tunnel: p.supports_tunnel(),
            needs_eula: p.needs_eula(),
            uses_admin_password: p.uses_admin_password(),
            join_hint: p.join_hint().into(),
        })
        .collect()
}

#[tauri::command]
pub fn list_instances(s: State<'_, AppState>) -> Res<Vec<InstanceInfo>> {
    s.store
        .read(|cfg| cfg.instances.iter().map(|i| info(&s, cfg, i)).collect())
}

#[tauri::command]
pub fn get_instance(s: State<'_, AppState>, id: String) -> Res<InstanceInfo> {
    s.store.read(|cfg| info(&s, cfg, cfg.instance(&id)?))
}

fn do_clone(s: &AppState, src_id: &str, new_name: &str) -> Res<String> {
    do_clone_to(s, src_id, new_name, None)
}

/// Clona una instancia; `data_dir` fija el destino (por defecto `instances/<id>/<carpeta del juego>`).
pub fn do_clone_to(s: &AppState, src_id: &str, new_name: &str, data_dir: Option<PathBuf>) -> Res<String> {
    s.store.write(|cfg| {
        let src = cfg.instance(src_id)?.clone();
        let p = provider(s, &src.provider)?;
        let id = uuid::Uuid::new_v4().to_string();
        let server_name = slugify(new_name);
        let dst = ServerInstance {
            id: id.clone(),
            name: new_name.trim().to_string(),
            server_name: server_name.clone(),
            data_dir: data_dir
                .clone()
                .unwrap_or_else(|| serverhub_root().join("instances").join(&id).join(p.data_dir_name())),
            created_at: chrono::Utc::now(),
            shared: None,
            ..src.clone()
        };
        p.clone_data(&src, &dst, &server_name)?;
        let ports = p.allocate_ports(&used_ports(s, cfg));
        p.apply_ports(&dst, &ports)?;
        cfg.instances.push(dst);
        Ok(id)
    })
}

#[tauri::command]
pub fn create_instance(
    s: State<'_, AppState>,
    provider: String,
    name: String,
    branch: String,
    copy_from: Option<String>,
) -> Res<InstanceInfo> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Escribe un nombre".into());
    }
    let id = if let Some(src) = copy_from {
        let id = do_clone(&s, &src, &name)?;
        let want = if branch.trim().is_empty() { None } else { Some(branch.trim().to_string()) };
        if let Some(b) = want {
            let cur = s.store.read(|c| {
                c.instance(&id)
                    .and_then(|i| c.installation(&i.installation_id).map(|x| x.branch.clone()))
            })?;
            if cur != b {
                move_to_branch(&s, &id, &b)?;
            }
        }
        id
    } else {
        s.store.write(|cfg| {
            let p = s.registry.get(&provider)?;
            let ins_id = ensure_installation(cfg, p, &branch)?;
            let id = uuid::Uuid::new_v4().to_string();
            let inst = ServerInstance {
                id: id.clone(),
                name: name.clone(),
                provider: provider.clone(),
                installation_id: ins_id,
                server_name: slugify(&name),
                data_dir: serverhub_root().join("instances").join(&id).join(p.data_dir_name()),
                admin_password: util::random_password(),
                auto_update_on_start: true,
                extra_args: vec![],
                memory_gb: None,
                upnp_off: false,
                created_at: chrono::Utc::now(),
                shared: None,
            };
            let ports = p.allocate_ports(&used_ports(&s, cfg));
            p.create_data(&inst, &ports)?;
            cfg.instances.push(inst);
            Ok(id)
        })?
    };
    get_instance(s, id)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub instance: InstanceInfo,
    pub notes: Vec<String>,
}

/// Crea un servidor nuevo a partir de un mundo o servidor existente (carpeta o .zip). El origen no se toca.
#[tauri::command]
pub async fn import_instance(
    s: State<'_, AppState>,
    provider: String,
    name: String,
    branch: String,
    source: String,
) -> Res<ImportResult> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Escribe un nombre".into());
    }
    let p = s.registry.get(&provider)?;
    let id = uuid::Uuid::new_v4().to_string();
    let inst_root = serverhub_root().join("instances").join(&id);
    let notes = tokio::task::block_in_place(|| -> Res<Vec<String>> {
        let plan = crate::world_import::plan(&provider, Path::new(source.trim()))?;
        let inst = ServerInstance {
            id: id.clone(),
            name: name.clone(),
            provider: provider.clone(),
            installation_id: String::new(),
            server_name: plan.server_name.clone().unwrap_or_else(|| slugify(&name)),
            data_dir: inst_root.join(p.data_dir_name()),
            admin_password: util::random_password(),
            auto_update_on_start: true,
            extra_args: vec![],
            memory_gb: None,
            upnp_off: false,
            created_at: chrono::Utc::now(),
            shared: None,
        };
        let notes = crate::world_import::apply(&plan, p, &inst)?;
        s.store.write(|cfg| {
            let mut inst = inst;
            inst.installation_id = ensure_installation(cfg, p, &branch)?;
            let ports = p.allocate_ports(&used_ports(&s, cfg));
            p.apply_ports(&inst, &ports)?;
            cfg.instances.push(inst);
            Ok(())
        })?;
        Ok(notes)
    })
    .inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&inst_root);
    })?;
    let instance = s.store.read(|cfg| info(&s, cfg, cfg.instance(&id)?))?;
    Ok(ImportResult { instance, notes })
}

#[tauri::command]
pub fn clone_instance(s: State<'_, AppState>, id: String, new_name: String) -> Res<InstanceInfo> {
    let new_name = new_name.trim().to_string();
    if new_name.is_empty() {
        return Err("Escribe un nombre".into());
    }
    let nid = do_clone(&s, &id, &new_name)?;
    get_instance(s, nid)
}

#[tauri::command]
pub fn rename_instance(s: State<'_, AppState>, id: String, name: String) -> Res<()> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Escribe un nombre".into());
    }
    s.store.write(|cfg| {
        cfg.instances
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or("Servidor no encontrado")?
            .name = name;
        Ok(())
    })
}

#[tauri::command]
pub async fn delete_instance(s: State<'_, AppState>, id: String, delete_files: bool) -> Res<()> {
    ensure_stopped(&s, &id)?;
    // Si se comparte, se quita primero de Syncthing: si no, borrar ficheros se propagaría a los amigos.
    let shared = s.store.read(|c| c.instance(&id).map(|i| i.shared.clone()))?;
    let syncthing = shared.as_ref().map(|sh| sh.sync_mode == crate::models::SyncMode::Syncthing).unwrap_or(false);
    if let Some(sh) = shared.as_ref().filter(|_| syncthing) {
        s.sync.remove_folder_everywhere(&sh.folder_id).await?;
    }
    if shared.is_some() && !syncthing && s.cloud.busy_for(&id) {
        return Err("Espera a que termine la subida a la nube antes de eliminarlo".into());
    }
    s.store.write(|cfg| {
        let inst = cfg.instance(&id)?.clone();
        let root = serverhub_root();
        cfg.instances.retain(|i| i.id != id);
        cfg.discord.remove(&id);
        if delete_files {
            // Solo se borran datos creados por ServerHub; nunca ~/Zomboid ni instalaciones externas.
            let inst_root = root.join("instances").join(&inst.id);
            if is_inside(&inst.data_dir, &root.join("instances")) && inst_root.is_dir() {
                std::fs::remove_dir_all(&inst_root).map_err(|e| e.to_string())?;
            }
            if let Some(sh) = &inst.shared {
                if sh.sync_mode == crate::models::SyncMode::Cloud
                    && !cfg.instances.iter().any(|i| i.shared.as_ref().map(|x| x.group_id == sh.group_id).unwrap_or(false))
                {
                    cfg.cloud.remove(&sh.group_id);
                }
                let shared_root = root.join("shared").join(&sh.folder_id);
                if is_inside(&inst.data_dir, &root.join("shared")) && shared_root.is_dir() {
                    std::fs::remove_dir_all(&shared_root).map_err(|e| e.to_string())?;
                }
            }
            let still_used = cfg.instances.iter().any(|i| i.installation_id == inst.installation_id);
            if !still_used {
                if let Some(ins) = cfg.installations.iter().find(|i| i.id == inst.installation_id) {
                    if ins.managed && is_inside(&ins.path, &root.join("installs")) {
                        let _ = std::fs::remove_dir_all(&ins.path);
                        let iid = ins.id.clone();
                        cfg.installations.retain(|i| i.id != iid);
                    }
                }
            }
        }
        Ok(())
    })?;
    if delete_files {
        crate::backup::forget_instance(&id);
    }
    if syncthing {
        s.sync.after_instance_removed().await;
    }
    Ok(())
}

#[tauri::command]
pub fn update_instance_settings(s: State<'_, AppState>, id: String, patch: InstancePatch) -> Res<()> {
    s.store.write(|cfg| {
        let i = cfg
            .instances
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or("Servidor no encontrado")?;
        if let Some(v) = patch.admin_password {
            i.admin_password = v;
        }
        if let Some(v) = patch.auto_update_on_start {
            i.auto_update_on_start = v;
        }
        if let Some(v) = patch.extra_args {
            i.extra_args = v;
        }
        if let Some(v) = patch.memory_gb {
            i.memory_gb = if v == 0 { None } else { Some(v) };
        }
        if let Some(v) = patch.auto_upnp {
            i.upnp_off = !v;
        }
        Ok(())
    })
}

#[tauri::command]
pub fn get_settings(s: State<'_, AppState>, id: String) -> Res<HashMap<String, String>> {
    let inst = s.store.read(|c| c.instance(&id).cloned())?;
    Ok(providers::read_settings(provider(&s, &inst.provider)?, &inst))
}

#[tauri::command]
pub fn set_settings(s: State<'_, AppState>, id: String, values: HashMap<String, String>) -> Res<()> {
    ensure_stopped(&s, &id)?;
    let inst = s.store.read(|c| c.instance(&id).cloned())?;
    providers::write_settings(provider(&s, &inst.provider)?, &inst, &values)
}

/// Datos para que otros se unan a este servidor (IP pública solo si se pide).
#[tauri::command]
pub async fn get_host_info(s: State<'_, AppState>, id: String, with_public_ip: bool) -> Res<Option<crate::hostinfo::HostInfo>> {
    let inst = s.store.read(|c| c.instance(&id).cloned())?;
    let p = provider(&s, &inst.provider)?;
    let ready = s.procs.status(&id) == ServerStatus::Running;
    Ok(crate::hostinfo::collect(p, &inst, &s.sync.device_name(), with_public_ip, ready).await)
}

#[tauri::command]
pub fn list_config_files(s: State<'_, AppState>, id: String) -> Res<Vec<ConfigFile>> {
    let inst = s.store.read(|c| c.instance(&id).cloned())?;
    Ok(provider(&s, &inst.provider)?.config_files(&inst))
}

#[tauri::command]
pub fn read_config_file(s: State<'_, AppState>, id: String, file_id: String) -> Res<String> {
    let inst = s.store.read(|c| c.instance(&id).cloned())?;
    let f = config_file(provider(&s, &inst.provider)?, &inst, &file_id)?;
    match std::fs::read_to_string(&f.path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
pub fn write_config_file(
    s: State<'_, AppState>,
    id: String,
    file_id: String,
    content: String,
) -> Res<()> {
    ensure_stopped(&s, &id)?;
    let inst = s.store.read(|c| c.instance(&id).cloned())?;
    let f = config_file(provider(&s, &inst.provider)?, &inst, &file_id)?;
    if f.path.is_file() {
        let mut bak = f.path.clone().into_os_string();
        bak.push(".bak");
        std::fs::copy(&f.path, PathBuf::from(bak)).map_err(|e| format!("No se pudo crear la copia .bak: {e}"))?;
    } else if let Some(parent) = f.path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&f.path, content).map_err(|e| e.to_string())
}

/// Esquema del editor visual (Servidor y Mundo).
#[tauri::command]
pub fn get_config_schema(s: State<'_, AppState>, id: String) -> Res<Vec<crate::config::ConfigDoc>> {
    let inst = s.store.read(|c| c.instance(&id).cloned())?;
    Ok(provider(&s, &inst.provider)?.config_schema(&inst))
}

/// Guarda cambios `ruta -> valor` del editor visual. En grupos con nube toma el bloqueo,
/// pone el mundo al día, aplica y sube una versión nueva.
#[tauri::command]
pub async fn save_config_changes(
    s: State<'_, AppState>,
    id: String,
    doc_id: String,
    changes: HashMap<String, serde_json::Value>,
) -> Res<()> {
    ensure_stopped(&s, &id)?;
    let inst = s.store.read(|c| c.instance(&id).cloned())?;
    let p = provider(&s, &inst.provider)?;
    if changes.is_empty() {
        return Ok(());
    }
    p.apply_config_changes(&inst, &doc_id, &changes, false)?;
    if crate::cloud::manager::is_cloud(&inst) {
        let inst2 = inst.clone();
        s.cloud
            .edit_config(&id, || p.apply_config_changes(&inst2, &doc_id, &changes, true))
            .await
    } else {
        p.apply_config_changes(&inst, &doc_id, &changes, true)
    }
}

fn move_to_branch(s: &AppState, id: &str, branch: &str) -> Res<()> {
    ensure_stopped(s, id)?;
    s.store.write(|cfg| {
        let prov = cfg.instance(id)?.provider.clone();
        let p = s.registry.get(&prov)?;
        let ins = ensure_installation(cfg, p, branch)?;
        cfg.instances
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or("Servidor no encontrado")?
            .installation_id = ins;
        Ok(())
    })
}

#[tauri::command]
pub async fn change_branch(app: AppHandle, s: State<'_, AppState>, id: String, branch: String) -> Res<InstanceInfo> {
    ensure_stopped(&s, &id)?;
    crate::backup::before(&app, &id, crate::backup::Kind::PreUpdate, "Antes de cambiar de versión").await;
    move_to_branch(&s, &id, &branch)?;
    get_instance(s, id)
}

#[tauri::command]
pub async fn update_installation(app: AppHandle, s: State<'_, AppState>, id: String, validate: Option<bool>) -> Res<()> {
    if validate != Some(true) && !s.procs.status(&id).is_active() {
        crate::backup::before(&app, &id, crate::backup::Kind::PreUpdate, "Antes de actualizar el servidor").await;
    }
    do_update_installation(&s, id, validate.unwrap_or(false)).await
}

/// Reparar la instalación = actualizar con `validate`.
#[tauri::command]
pub async fn repair_installation(s: State<'_, AppState>, id: String) -> Res<()> {
    do_update_installation(&s, id, true).await
}

async fn do_update_installation(s: &AppState, id: String, validate: bool) -> Res<()> {
    let (inst, ins) = s.store.read(|c| {
        let i = c.instance(&id)?.clone();
        let n = c.installation(&i.installation_id)?.clone();
        Ok::<_, String>((i, n))
    })?;
    if s.store.read(|c| other_running_on_install(s, c, &inst)) {
        return Err("Otro servidor que usa esta instalación está en marcha".into());
    }
    let procs = s.procs.clone();
    procs.update(&id, &ins, validate).await?;
    if let Some(build) = ins.installed_build() {
        let _ = s.store.write(|c| {
            if let Some(x) = c.installations.iter_mut().find(|x| x.id == ins.id) {
                x.buildid = Some(build);
            }
            Ok(())
        });
    }
    Ok(())
}

#[tauri::command]
pub async fn check_updates(s: State<'_, AppState>, id: String) -> Res<UpdateStatus> {
    let ins = s.store.read(|c| {
        let i = c.instance(&id)?;
        c.installation(&i.installation_id).cloned()
    })?;
    if !ins.is_steam() {
        return Ok(crate::installer::check_update(&ins).await);
    }
    let Some(cmd) = steam::find_steamcmd() else {
        return Ok(UpdateStatus::Unknown { reason: "steamcmd no está instalado todavía".into() });
    };
    Ok(steam::check_update_available(&cmd, &ins).await)
}

#[tauri::command]
pub async fn ensure_steamcmd() -> Res<String> {
    steam::ensure_steamcmd().await.map(|p| p.display().to_string())
}

fn build_plan(app: &AppHandle, s: &AppState, id: &str) -> Res<StartPlan> {
    // Sin contraseña de admin el servidor la pediría por consola: se genera y se guarda una.
    s.store.write(|cfg| {
        let i = cfg.instances.iter_mut().find(|i| i.id == id).ok_or("Servidor no encontrado")?;
        if i.admin_password.trim().is_empty() {
            i.admin_password = util::random_password();
        }
        Ok(())
    })?;
    s.store.read(|cfg| {
        let inst = cfg.instance(id)?;
        let ins = cfg.installation(&inst.installation_id)?;
        let p = provider(s, &inst.provider)?;
        let manifest = if ins.is_steam() { steam::read_manifest(&ins.path, ins.app_id) } else { None };
        let installed = ins.is_installed();
        let busy = other_running_on_install(s, cfg, inst);
        let update = if (inst.auto_update_on_start || !installed) && !busy {
            Some(ins.clone())
        } else {
            None
        };
        if !installed && busy {
            return Err("La instalación aún no está lista".to_string());
        }
        // Sin auto-actualización no hay nadie que complete una instalación a medias.
        if update.is_none() && manifest.as_ref().and_then(|m| m.is_complete()) == Some(false) {
            return Err(format!(
                "La instalación está incompleta (StateFlags {}). Usa «Reparar instalación» en la pestaña Versión.",
                manifest.and_then(|m| m.state_flags).unwrap_or(0)
            ));
        }
        Ok::<_, String>(StartPlan {
            id: id.to_string(),
            launch: {
                let app = app.clone();
                let id = id.to_string();
                Box::new(move || {
                    let s = app.state::<AppState>();
                    s.store.read(|c| {
                        let inst = c.instance(&id)?;
                        let ins = c.installation(&inst.installation_id)?;
                        s.registry.get(&inst.provider)?.build_launch(inst, ins)
                    })
                })
            },
            admin_password: inst.admin_password.clone(),
            ready_pattern: p.ready_line_pattern().map(str::to_string),
            stop_commands: p.graceful_stop_commands(),
            fatal_patterns: p.fatal_line_patterns().into_iter().map(str::to_string).collect(),
            update,
            server_name: inst.server_name.clone(),
            tail_file: p.console_log_path(inst),
            player_parser: p.player_count_parser(),
            remote: p.remote_console(inst),
        })
    })
}

/// Resultado de pulsar "Iniciar".
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StartOutcome {
    Started,
    /// Servidor compartido: sincronizando todavía.
    Wait { message: String },
    /// Servidor compartido: el usuario debe confirmar los avisos y volver a pulsar.
    Confirm { messages: Vec<String> },
}

#[tauri::command]
pub async fn start_instance(app: AppHandle, s: State<'_, AppState>, id: String, confirmed: Option<bool>) -> Res<StartOutcome> {
    use crate::sharing::eval::StartEval;
    let (shared, cloud) = s.store.read(|c| {
        c.instance(&id).map(|i| (crate::sharing::manager::is_syncthing(i), crate::cloud::manager::is_cloud(i)))
    })?;
    if shared {
        match s.sync.preflight(&id).await? {
            StartEval::Blocked { message } => return Err(message),
            StartEval::Wait { message } => return Ok(StartOutcome::Wait { message }),
            StartEval::Confirm { messages } if confirmed != Some(true) => {
                return Ok(StartOutcome::Confirm { messages })
            }
            _ => {}
        }
    }
    let plan = build_plan(&app, &s, &id)?;
    if cloud {
        // Reserva el servidor en la nube y descarga la última versión del mundo.
        match s.cloud.begin_start(&id, confirmed == Some(true)).await? {
            crate::cloud::manager::StartPrep::Confirm(messages) => return Ok(StartOutcome::Confirm { messages }),
            crate::cloud::manager::StartPrep::Ready => {}
        }
    }
    if shared {
        s.sync.acquire_lock(&id)?;
    }
    if plan.update.is_some() {
        crate::backup::before(&app, &id, crate::backup::Kind::PreUpdate, "Antes de actualizar al iniciar").await;
    }
    if let Err(e) = s.procs.start(plan) {
        if shared {
            s.sync.release_lock_quiet(&id);
        }
        if cloud {
            s.cloud.cancel_start(&id).await;
        }
        return Err(e);
    }
    crate::netdiag::spawn_session(app, id.clone());
    if shared {
        s.sync.begin_hosting(id, false);
    } else if cloud {
        s.cloud.begin_hosting(id);
    }
    Ok(StartOutcome::Started)
}

#[tauri::command]
pub fn stop_instance(s: State<'_, AppState>, id: String) -> Res<()> {
    s.procs.stop(&id)
}

#[tauri::command]
pub fn kill_instance(s: State<'_, AppState>, id: String) -> Res<()> {
    s.procs.kill(&id)
}

#[tauri::command]
pub async fn send_command(s: State<'_, AppState>, id: String, text: String) -> Res<()> {
    let procs = s.procs.clone();
    procs.send_command(&id, &text).await
}

#[tauri::command]
pub fn get_logs(s: State<'_, AppState>, id: String) -> Vec<String> {
    s.procs.logs(&id)
}

#[tauri::command]
pub fn any_running(s: State<'_, AppState>) -> bool {
    s.procs.any_running() || s.cloud.busy()
}

/// Vuelve a buscar el servidor existente (solo Linux). Devuelve true si se importó algo.
#[tauri::command]
pub fn redetect_servers(s: State<'_, AppState>) -> Res<bool> {
    s.store.write(|cfg| {
        cfg.import_attempted = true;
        import::import_server1(&util::home_dir(), cfg)
    })
}

#[tauri::command]
pub async fn quit_app(app: AppHandle, s: State<'_, AppState>, stop_first: bool, force: Option<bool>) -> Res<()> {
    if stop_first {
        let procs = s.procs.clone();
        procs.stop_all_and_wait().await;
        s.sync.finalize_pending().await;
        s.sync.wait_handoffs(std::time::Duration::from_secs(30)).await;
        s.cloud.finalize_pending().await;
        // Nunca se cierra a mitad de una subida salvo que el usuario lo fuerce.
        if let Err(e) = s.cloud.wait_pushes().await {
            if force != Some(true) {
                return Err(e);
            }
        }
    }
    app.exit(0);
    Ok(())
}

/// Detiene todos los servidores (con traspaso compartido incluido) sin cerrar la app; se usa antes de actualizar.
#[tauri::command]
pub async fn stop_all_servers(s: State<'_, AppState>) -> Res<()> {
    let procs = s.procs.clone();
    procs.stop_all_and_wait().await;
    s.sync.finalize_pending().await;
    s.sync.wait_handoffs(std::time::Duration::from_secs(30)).await;
    s.cloud.finalize_pending().await;
    s.cloud.wait_pushes().await
}

/// Abre el fichero de log persistente de la instancia con el programa por defecto.
#[tauri::command]
pub fn open_log(id: String) -> Res<()> {
    let path = crate::logfile::log_path(&id);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if !path.exists() {
        std::fs::write(&path, "").map_err(|e| e.to_string())?;
    }
    open_folder(path.display().to_string())
}

#[tauri::command]
pub fn open_folder(path: String) -> Res<()> {
    #[cfg(windows)]
    let prog = "explorer";
    #[cfg(not(windows))]
    let prog = "xdg-open";
    std::process::Command::new(prog)
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("No se pudo abrir la carpeta: {e}"))
}

pub fn first_run_import(store: &Store) {
    let _ = store.write(|cfg| {
        if !cfg.import_attempted && cfg.instances.is_empty() {
            cfg.import_attempted = true;
            import::import_server1(&util::home_dir(), cfg)?;
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_args_handles_quotes() {
        assert_eq!(split_args("-Xmx8g -debug").unwrap(), vec!["-Xmx8g", "-debug"]);
        assert_eq!(
            split_args(r#"-Dname="Mi Servidor" 'a b' c\ d"#).unwrap(),
            vec!["-Dname=Mi Servidor", "a b", "c d"]
        );
        assert_eq!(split_args("").unwrap(), Vec::<String>::new());
        assert!(split_args("\"unterminated").is_err());
    }

    #[test]
    fn join_args_quotes_and_roundtrips() {
        let args: Vec<String> = ["-Xmx8g", "a b", "it's", ""].iter().map(|s| s.to_string()).collect();
        let text = join_args(&args);
        assert!(text.contains("\"a b\"") || text.contains("'a b'"));
        assert_eq!(split_args(&text).unwrap(), args);
        assert_eq!(join_args(&[]), "");
    }
}

// ---------- mods y plugins ----------

fn mods_ctx(s: &AppState, id: &str) -> Res<(ServerInstance, crate::mods::Layout)> {
    let (inst, ins) = s.store.read(|c| -> Res<(ServerInstance, Installation)> {
        let inst = c.instance(id).cloned()?;
        let ins = c.installation(&inst.installation_id)?.clone();
        Ok((inst, ins))
    })?;
    let lay = crate::mods::layout(&inst, &ins);
    Ok((inst, lay))
}

#[tauri::command]
pub fn list_mods(s: State<'_, AppState>, id: String) -> Res<crate::mods::ModsView> {
    let (inst, lay) = mods_ctx(&s, &id)?;
    let ins = s.store.read(|c| c.installation(&inst.installation_id).cloned())?;
    let mut v = crate::mods::view(provider(&s, &inst.provider)?, &inst, &lay);
    crate::mods::decorate(&mut v, &ins);
    Ok(v)
}

#[tauri::command]
pub async fn add_mod_files(app: AppHandle, s: State<'_, AppState>, id: String, paths: Vec<String>) -> Res<usize> {
    ensure_stopped(&s, &id)?;
    let (_, lay) = mods_ctx(&s, &id)?;
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    crate::backup::before(&app, &id, crate::backup::Kind::PreMods, "Antes de cambiar mods").await;
    crate::mods::add_files(&lay, &paths)
}

#[tauri::command]
pub async fn add_mod_url(app: AppHandle, s: State<'_, AppState>, id: String, url: String) -> Res<String> {
    ensure_stopped(&s, &id)?;
    let (_, lay) = mods_ctx(&s, &id)?;
    crate::backup::before(&app, &id, crate::backup::Kind::PreMods, "Antes de cambiar mods").await;
    crate::mods::add_from_url(&lay, &url).await
}

#[tauri::command]
pub async fn add_mod_id(app: AppHandle, s: State<'_, AppState>, id: String, group: String, value: String) -> Res<()> {
    ensure_stopped(&s, &id)?;
    let (inst, _) = mods_ctx(&s, &id)?;
    crate::backup::before(&app, &id, crate::backup::Kind::PreMods, "Antes de cambiar mods").await;
    crate::mods::add_id(provider(&s, &inst.provider)?, &inst, &group, &value)
}

#[tauri::command]
pub async fn set_mod_enabled(app: AppHandle, s: State<'_, AppState>, id: String, key: String, enabled: bool) -> Res<()> {
    ensure_stopped(&s, &id)?;
    let (_, lay) = mods_ctx(&s, &id)?;
    crate::backup::before(&app, &id, crate::backup::Kind::PreMods, "Antes de cambiar mods").await;
    crate::mods::set_enabled(&lay, &key, enabled)
}

#[tauri::command]
pub async fn remove_mod(app: AppHandle, s: State<'_, AppState>, id: String, key: String, group: String) -> Res<()> {
    ensure_stopped(&s, &id)?;
    let (inst, lay) = mods_ctx(&s, &id)?;
    crate::backup::before(&app, &id, crate::backup::Kind::PreMods, "Antes de cambiar mods").await;
    match lay {
        crate::mods::Layout::Ids => crate::mods::remove_id(provider(&s, &inst.provider)?, &inst, &group, &key),
        _ => crate::mods::remove_file(&lay, &key),
    }
}

/// Versiones de Minecraft que se pueden elegir para una rama (vacío = solo la última).
#[tauri::command]
pub async fn list_game_versions(provider: String, branch: String) -> Res<Vec<String>> {
    crate::installer::list_versions(&provider, &branch).await
}

fn modrinth_target(s: &AppState, id: &str) -> Res<crate::modrinth::Target> {
    let (inst, ins) = s.store.read(|c| -> Res<(ServerInstance, Installation)> {
        let inst = c.instance(id).cloned()?;
        let ins = c.installation(&inst.installation_id)?.clone();
        Ok((inst, ins))
    })?;
    let _ = inst;
    crate::modrinth::target_for(&ins.branch, crate::installer::installed_version(&ins.path).as_deref())
        .ok_or_else(|| "Instala el servidor (pulsa «Iniciar» una vez) para saber qué versión de Minecraft usa".to_string())
}

#[tauri::command]
pub async fn search_mods(s: State<'_, AppState>, id: String, query: String) -> Res<Vec<crate::modrinth::Hit>> {
    let t = modrinth_target(&s, &id)?;
    crate::modrinth::search(&t, &query).await
}

#[tauri::command]
pub async fn install_mod_project(s: State<'_, AppState>, id: String, project_id: String) -> Res<Vec<String>> {
    ensure_stopped(&s, &id)?;
    let t = modrinth_target(&s, &id)?;
    let (_, lay) = mods_ctx(&s, &id)?;
    crate::modrinth::install(&lay, &t, &project_id).await
}

#[tauri::command]
pub fn export_mod_pack(s: State<'_, AppState>, id: String, dest: String) -> Res<usize> {
    let (inst, lay) = mods_ctx(&s, &id)?;
    let ins = s.store.read(|c| c.installation(&inst.installation_id).cloned())?;
    crate::mods::export_pack(provider(&s, &inst.provider)?, &inst, &ins, &lay, Path::new(&dest))
}
