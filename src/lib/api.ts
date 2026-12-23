import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  CloudInput, CloudStatus, ConnMode, TunnelPairEvent, TunnelView, FirewallStatus, HostInfo, ProbeResult, TestReport, VersionInfo,
  ConfigFile, ConfigDoc, FieldValue, HandoffDoneEvent, InstanceInfo, SharingSnapshot, StartOutcome, InstancePatch, ProviderInfo, ServerLogEvent, ServerLogClearEvent, HistoryView, ModsView, ModHit,
  ServerStatusEvent, ServerErrorEvent, UpdateProgressEvent, UpdateStatus,
  DiscordView, MetricsView, ShutdownAction, ShutdownPolicy, ShutdownView, PendingShutdown, RemoteShutdownView,
} from "./types";

export const api = {
  listProviders: () => invoke<ProviderInfo[]>("list_providers"),
  listInstances: () => invoke<InstanceInfo[]>("list_instances"),
  getInstance: (id: string) => invoke<InstanceInfo>("get_instance", { id }),
  createInstance: (provider: string, name: string, branch: string, copyFrom?: string) =>
    invoke<InstanceInfo>("create_instance", { provider, name, branch, copyFrom: copyFrom ?? null }),
  importInstance: (provider: string, name: string, branch: string, source: string) =>
    invoke<{ instance: InstanceInfo; notes: string[] }>("import_instance", { provider, name, branch, source }),
  cloneInstance: (id: string, newName: string) => invoke<InstanceInfo>("clone_instance", { id, newName }),
  renameInstance: (id: string, name: string) => invoke<void>("rename_instance", { id, name }),
  deleteInstance: (id: string, deleteFiles: boolean) => invoke<void>("delete_instance", { id, deleteFiles }),
  updateInstanceSettings: (id: string, patch: InstancePatch) =>
    invoke<void>("update_instance_settings", { id, patch }),
  getSettings: (id: string) => invoke<Record<string, string>>("get_settings", { id }),
  setSettings: (id: string, values: Record<string, string>) => invoke<void>("set_settings", { id, values }),
  listConfigFiles: (id: string) => invoke<ConfigFile[]>("list_config_files", { id }),
  readConfigFile: (id: string, fileId: string) => invoke<string>("read_config_file", { id, fileId }),
  writeConfigFile: (id: string, fileId: string, content: string) =>
    invoke<void>("write_config_file", { id, fileId, content }),
  listGameVersions: (provider: string, branch: string) => invoke<string[]>("list_game_versions", { provider, branch }),
  searchMods: (id: string, query: string) => invoke<ModHit[]>("search_mods", { id, query }),
  installModProject: (id: string, projectId: string) => invoke<string[]>("install_mod_project", { id, projectId }),
  exportModPack: (id: string, dest: string) => invoke<number>("export_mod_pack", { id, dest }),
  listMods: (id: string) => invoke<ModsView>("list_mods", { id }),
  addModFiles: (id: string, paths: string[]) => invoke<number>("add_mod_files", { id, paths }),
  addModUrl: (id: string, url: string) => invoke<string>("add_mod_url", { id, url }),
  addModId: (id: string, group: string, value: string) => invoke<void>("add_mod_id", { id, group, value }),
  setModEnabled: (id: string, key: string, enabled: boolean) => invoke<void>("set_mod_enabled", { id, key, enabled }),
  removeMod: (id: string, key: string, group: string) => invoke<void>("remove_mod", { id, key, group }),
  getConfigSchema: (id: string) => invoke<ConfigDoc[]>("get_config_schema", { id }),
  saveConfigChanges: (id: string, docId: string, changes: Record<string, FieldValue>) =>
    invoke<void>("save_config_changes", { id, docId, changes }),
  changeBranch: (id: string, branch: string) => invoke<InstanceInfo>("change_branch", { id, branch }),
  updateInstallation: (id: string, validate = false) => invoke<void>("update_installation", { id, validate }),
  repairInstallation: (id: string) => invoke<void>("repair_installation", { id }),
  openLog: (id: string) => invoke<void>("open_log", { id }),
  checkUpdates: (id: string) => invoke<UpdateStatus>("check_updates", { id }),
  ensureSteamcmd: () => invoke<string>("ensure_steamcmd"),
  start: (id: string, confirmed = false) => invoke<StartOutcome>("start_instance", { id, confirmed }),
  stop: (id: string) => invoke<void>("stop_instance", { id }),
  kill: (id: string) => invoke<void>("kill_instance", { id }),
  sendCommand: (id: string, text: string) => invoke<void>("send_command", { id, text }),
  getLogs: (id: string) => invoke<string[]>("get_logs", { id }),
  anyRunning: () => invoke<boolean>("any_running"),
  redetectServers: () => invoke<boolean>("redetect_servers"),
  stopAllServers: () => invoke<void>("stop_all_servers"),
  quitApp: (stopFirst: boolean, force = false) => invoke<void>("quit_app", { stopFirst, force }),
  parseArgs: (text: string) => invoke<string[]>("parse_args", { text }),
  getAutostart: () => invoke<boolean>("get_autostart"),
  setAutostart: (enabled: boolean) => invoke<void>("set_autostart", { enabled }),
  // apagado
  getDiscord: (id: string) => invoke<DiscordView>("get_discord", { id }),
  setDiscord: (id: string, webhook: string | null, onOpen: boolean, onClose: boolean, onCrash: boolean) =>
    invoke<DiscordView>("set_discord", { id, webhook, onOpen, onClose, onCrash }),
  testDiscord: (id: string, webhook: string | null) => invoke<void>("test_discord", { id, webhook }),
  getShutdown: (id: string) => invoke<ShutdownView>("get_shutdown", { id }),
  setShutdownPolicy: (id: string, policy: ShutdownPolicy) => invoke<void>("set_shutdown_policy", { id, policy }),
  shutdownNow: (id: string, action: ShutdownAction) => invoke<void>("shutdown_now", { id, action }),
  cancelShutdown: () => invoke<void>("cancel_shutdown"),
  remoteShutdownState: (id: string) => invoke<RemoteShutdownView | null>("remote_shutdown_state", { id }),
  remoteShutdownRequest: (id: string, action: ShutdownAction) => invoke<void>("remote_shutdown_request", { id, action }),
  wakePc: (mac: string) => invoke<void>("wake_pc", { mac }),
  getMetrics: (id: string) => invoke<MetricsView>("get_metrics", { id }),
  getHistory: (id: string) => invoke<HistoryView>("get_history", { id }),
  readSessionLog: (id: string, session: string) => invoke<string[]>("read_session_log", { id, session }),
  deleteSessionLog: (id: string, session: string) => invoke<void>("delete_session_log", { id, session }),
  deleteAllSessionLogs: (id: string) => invoke<void>("delete_all_session_logs", { id }),
  getLogLimit: () => invoke<number>("get_log_limit"),
  setLogLimit: (keep: number) => invoke<void>("set_log_limit", { keep }),
  openFolder: (path: string) => invoke<void>("open_folder", { path }),
  // modo amigos
  sharingStatus: () => invoke<SharingSnapshot>("sharing_status"),
  sharingRefresh: () => invoke<SharingSnapshot>("sharing_refresh"),
  setDeviceName: (name: string) => invoke<void>("set_device_name", { name }),
  shareInstance: (id: string) => invoke<InstanceInfo>("share_instance", { id }),
  createInvite: (id: string) => invoke<string>("create_invite", { id }),
  joinGroup: (code: string) => invoke<InstanceInfo>("join_group", { code }),
  leaveGroup: (id: string) => invoke<void>("leave_group", { id }),
  acceptPeer: (instanceId: string, deviceId: string) => invoke<void>("accept_peer", { instanceId, deviceId }),
  rejectPeer: (deviceId: string) => invoke<void>("reject_peer", { deviceId }),
  getPublicIp: () => invoke<string>("get_public_ip"),
  // nube del grupo
  cloudStatus: () => invoke<CloudStatus[]>("cloud_status"),
  cloudRefresh: (id?: string) => invoke<CloudStatus[]>("cloud_refresh", { id: id ?? null }),
  cloudTest: (input: CloudInput) => invoke<TestReport>("cloud_test", { input }),
  shareInstanceCloud: (id: string, input: CloudInput) => invoke<InstanceInfo>("share_instance_cloud", { id, input }),
  cloudConvert: (id: string, input: CloudInput) => invoke<InstanceInfo>("cloud_convert", { id, input }),
  cloudSaveConfig: (id: string, input: CloudInput) => invoke<void>("cloud_save_config", { id, input }),
  cloudUploadWorld: (id: string) => invoke<void>("cloud_upload_world", { id }),
  cloudRetryPush: (id: string) => invoke<void>("cloud_retry_push", { id }),
  cloudListVersions: (id: string) => invoke<VersionInfo[]>("cloud_list_versions", { id }),
  cloudRefreshMembers: (id: string) => invoke<CloudStatus[]>("cloud_refresh_members", { id }),
  cloudRemoveMember: (id: string, deviceId: string) => invoke<void>("cloud_remove_member", { id, deviceId }),
  cloudForceRelease: (id: string) => invoke<void>("cloud_force_release", { id }),
  getFirewallStatus: (id: string) => invoke<FirewallStatus>("get_firewall_status", { id }),
  recheckNetwork: (id: string) => invoke<void>("recheck_network", { id }),
  allowFirewall: (id: string) => invoke<FirewallStatus>("allow_firewall", { id }),
  probeConnection: (host: string | null, lanIp: string | null, port: number) =>
    invoke<ProbeResult>("probe_connection", { host, lanIp, port }),
  cloudCheckNow: (id: string) => invoke<number | null>("cloud_check_now", { id }),
  cloudSetAutoPull: (id: string, enabled: boolean) => invoke<void>("cloud_set_auto_pull", { id, enabled }),
  getHostInfo: (id: string, withPublicIp: boolean) => invoke<HostInfo | null>("get_host_info", { id, withPublicIp }),
  cloudRestore: (id: string, generation: number) => invoke<void>("cloud_restore", { id, generation }),
  // túnel (playit.gg)
  tunnelStatus: (id: string) => invoke<TunnelView>("tunnel_status", { id }),
  tunnelPair: (id: string) => invoke<TunnelView>("tunnel_pair", { id }),
  tunnelCancelPair: (id: string) => invoke<void>("tunnel_cancel_pair", { id }),
  tunnelUnlink: (id: string) => invoke<void>("tunnel_unlink", { id }),
  tunnelSetMode: (id: string, mode: ConnMode) => invoke<void>("tunnel_set_mode", { id, mode }),
};

export const events = {
  onLog: (cb: (e: ServerLogEvent) => void): Promise<UnlistenFn> =>
    listen<ServerLogEvent>("server-log", (e) => cb(e.payload)),
  onLogClear: (cb: (e: ServerLogClearEvent) => void): Promise<UnlistenFn> =>
    listen<ServerLogClearEvent>("server-log-clear", (e) => cb(e.payload)),
  onMetricsAlert: (cb: (id: string) => void): Promise<UnlistenFn> =>
    listen<string>("metrics-alert", (e) => cb(e.payload)),
  onHistory: (cb: (id: string) => void): Promise<UnlistenFn> =>
    listen<string>("history-update", (e) => cb(e.payload)),
  onStatus: (cb: (e: ServerStatusEvent) => void): Promise<UnlistenFn> =>
    listen<ServerStatusEvent>("server-status", (e) => cb(e.payload)),
  onError: (cb: (e: ServerErrorEvent) => void): Promise<UnlistenFn> =>
    listen<ServerErrorEvent>("server-error", (e) => cb(e.payload)),
  onUpdateProgress: (cb: (e: UpdateProgressEvent) => void): Promise<UnlistenFn> =>
    listen<UpdateProgressEvent>("update-progress", (e) => cb(e.payload)),
  onSharing: (cb: (e: SharingSnapshot) => void): Promise<UnlistenFn> =>
    listen<SharingSnapshot>("sharing-update", (e) => cb(e.payload)),
  onCloud: (cb: (e: CloudStatus[]) => void): Promise<UnlistenFn> =>
    listen<CloudStatus[]>("cloud-update", (e) => cb(e.payload)),
  onCloudPulled: (cb: (e: { id: string }) => void): Promise<UnlistenFn> =>
    listen<{ id: string }>("cloud-pulled", (e) => cb(e.payload)),
  onTunnelPair: (cb: (e: TunnelPairEvent) => void): Promise<UnlistenFn> =>
    listen<TunnelPairEvent>("tunnel-pair", (e) => cb(e.payload)),
  onHandoffDone: (cb: (e: HandoffDoneEvent) => void): Promise<UnlistenFn> =>
    listen<HandoffDoneEvent>("handoff-done", (e) => cb(e.payload)),
  onShutdownPending: (cb: (e: PendingShutdown) => void): Promise<UnlistenFn> =>
    listen<PendingShutdown>("shutdown-pending", (e) => cb(e.payload)),
  onShutdownCancelled: (cb: () => void): Promise<UnlistenFn> => listen("shutdown-cancelled", () => cb()),
  onShutdownFailed: (cb: (msg: string) => void): Promise<UnlistenFn> =>
    listen<string>("shutdown-failed", (e) => cb(e.payload)),
  /** Pulsaron "Salir" en la bandeja con servidores en marcha: preguntar al usuario. */
  onQuitRequested: (cb: () => void): Promise<UnlistenFn> => listen("quit-requested", () => cb()),
};
