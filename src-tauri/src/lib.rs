mod autorestart;
mod autoshutdown;
mod backup;
mod cloud;
mod config;
mod discord;
mod commands;
mod history;
mod installer;
mod firewall;
mod hostinfo;
mod import;
mod logfile;
mod memory;
mod metrics;
mod modrinth;
mod mods;
mod models;
mod netdiag;
mod netprobe;
mod orphan;
mod players;
mod process;
mod remote_console;
mod providers;
mod safety;
mod remote;
mod scheduled;
mod sharing;
mod steam;
mod world_import;
mod store;
mod tunnel;
mod util;
mod vdf;

use commands::AppState;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WindowEvent};

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--minimized"]),
        ))
        .setup(|app| {
            let (store, _existed) = store::Store::load(&store::Store::default_path())?;
            commands::first_run_import(&store);
            app.manage(AppState {
                store,
                procs: process::ProcessManager::new(app.handle().clone()),
                registry: providers::Registry::new(),
                sync: sharing::SyncManager::new(app.handle().clone()),
                cloud: cloud::CloudManager::new(app.handle().clone()),
                tunnel: tunnel::TunnelManager::new(app.handle().clone()),
                shutdown: autoshutdown::AutoShutdown::new(app.handle().clone()),
            });

            let known: Vec<String> = app
                .state::<AppState>()
                .store
                .read(|c| c.instances.iter().map(|i| i.id.clone()).collect());
            app.state::<AppState>().procs.reattach_orphans(&known);
            app.state::<AppState>().sync.resume_sessions();
            app.state::<AppState>().sync.spawn_loop();
            app.state::<AppState>().cloud.resume_sessions();
            app.state::<AppState>().cloud.spawn_loop();
            app.state::<AppState>().cloud.spawn_auto_pull_loop();
            app.state::<AppState>().shutdown.spawn_loops();
            history::spawn_loop(app.handle().clone());
            backup::spawn_loop(app.handle().clone());
            autorestart::spawn_loop(app.handle().clone());
            app.manage(remote::RemoteManager::new(app.handle().clone()));
            app.state::<remote::RemoteManager>().spawn_start(app.handle());
            metrics::spawn_loop(app.handle().clone());
            scheduled::spawn_loop(app.handle().clone());
            if std::env::args().any(|a| a == "--minimized") {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }

            let show = MenuItem::with_id(app, "show", "Mostrar", true, None::<&str>)?;
            let stop_quit = MenuItem::with_id(app, "stop_quit", "Detener todos y salir", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Salir", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &stop_quit, &quit])?;
            let mut tray = TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("ServerHub")
                .on_menu_event(|app, ev| match ev.id.as_ref() {
                    "show" => show_main(app),
                    "stop_quit" => {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let procs = app.state::<AppState>().procs.clone();
                            procs.stop_all_and_wait().await;
                            let sync = app.state::<AppState>().sync.clone();
                            sync.finalize_pending().await;
                            sync.wait_handoffs(std::time::Duration::from_secs(30)).await;
                            let cloud = app.state::<AppState>().cloud.clone();
                            cloud.finalize_pending().await;
                            if cloud.wait_pushes().await.is_err() {
                                // La subida falló: no se cierra; la interfaz explica qué hacer.
                                show_main(&app);
                                let _ = tauri::Emitter::emit(&app, "quit-requested", ());
                                return;
                            }
                            app.exit(0);
                        });
                    }
                    "quit" => {
                        let running = app.state::<AppState>().procs.any_running() || app.state::<AppState>().cloud.busy();
                        if running {
                            // Hay servidores en marcha: se pregunta en la interfaz.
                            show_main(app);
                            let _ = tauri::Emitter::emit(app, "quit-requested", ());
                        } else {
                            app.exit(0);
                        }
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = ev
                    {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<AppState>().procs.any_running() || window.state::<AppState>().cloud.busy() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_providers,
            commands::list_instances,
            commands::get_instance,
            commands::create_instance,
            commands::import_instance,
            commands::clone_instance,
            commands::rename_instance,
            commands::delete_instance,
            commands::update_instance_settings,
            commands::get_settings,
            commands::set_settings,
            commands::list_config_files,
            commands::list_game_versions,
            commands::list_mods,
            commands::search_mods,
            commands::install_mod_project,
            commands::export_mod_pack,
            commands::add_mod_files,
            commands::add_mod_url,
            commands::add_mod_id,
            commands::set_mod_enabled,
            commands::remove_mod,
            commands::read_config_file,
            commands::write_config_file,
            commands::get_config_schema,
            commands::save_config_changes,
            commands::change_branch,
            commands::update_installation,
            commands::check_updates,
            commands::ensure_steamcmd,
            commands::start_instance,
            commands::stop_instance,
            commands::kill_instance,
            commands::send_command,
            commands::get_logs,
            commands::any_running,
            commands::redetect_servers,
            commands::repair_installation,
            commands::open_log,
            commands::quit_app,
            commands::stop_all_servers,
            commands::open_folder,
            commands::parse_args,
            commands::get_autostart,
            commands::set_autostart,
            sharing::sharing_status,
            sharing::sharing_refresh,
            sharing::set_device_name,
            sharing::share_instance,
            sharing::create_invite,
            sharing::join_group,
            sharing::leave_group,
            sharing::accept_peer,
            sharing::reject_peer,
            sharing::get_public_ip,
            cloud::cloud_status,
            cloud::cloud_refresh,
            cloud::cloud_test,
            cloud::share_instance_cloud,
            cloud::cloud_convert,
            cloud::cloud_save_config,
            cloud::cloud_upload_world,
            cloud::cloud_retry_push,
            cloud::cloud_list_versions,
            cloud::cloud_restore,
            cloud::cloud_refresh_members,
            cloud::cloud_remove_member,
            cloud::cloud_force_release,
            commands::get_host_info,
            firewall::get_firewall_status,
            firewall::allow_firewall,
            netdiag::recheck_network,
            netprobe::probe_connection,
            cloud::cloud_check_now,
            cloud::cloud_set_auto_pull,
            tunnel::tunnel_status,
            tunnel::tunnel_pair,
            tunnel::tunnel_cancel_pair,
            tunnel::tunnel_unlink,
            tunnel::tunnel_set_mode,
            autoshutdown::get_shutdown,
            autoshutdown::set_shutdown_policy,
            autoshutdown::shutdown_now,
            autoshutdown::cancel_shutdown,
            autoshutdown::remote_shutdown_state,
            autoshutdown::remote_shutdown_request,
            autoshutdown::wake_pc,
            history::get_history,
            history::read_session_log,
            history::delete_session_log,
            history::delete_all_session_logs,
            history::get_log_limit,
            history::set_log_limit,
            backup::get_backups,
            backup::set_backup_policy,
            backup::create_backup,
            backup::restore_backup,
            backup::delete_backup,
            autorestart::get_restart,
            autorestart::set_restart_policy,
            autorestart::cancel_restart,
            remote::remote_get,
            remote::remote_set,
            remote::remote_regenerate,
            discord::get_discord,
            discord::set_discord,
            discord::test_discord,
            metrics::get_metrics,
            players::get_players,
            players::refresh_players,
            players::player_action,
            scheduled::get_schedule,
            scheduled::set_schedule,
            scheduled::run_quick,
            scheduled::send_announcement,
            scheduled::run_task_now,
        ])
        .build(tauri::generate_context!())
        .expect("error al construir ServerHub")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                // Syncthing se cierra con la aplicación (no mientras esté en la bandeja).
                app.state::<AppState>().tunnel.shutdown_all();
                let sync = app.state::<AppState>().sync.clone();
                tauri::async_runtime::block_on(async move {
                    sync.finalize_pending().await;
                    sync.shutdown().await;
                });
            }
        });
}
