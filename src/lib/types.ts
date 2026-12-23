export type ServerStatus = "stopped" | "updating" | "starting" | "running" | "stopping" | "crashed" | "updateFailed";

export interface BranchInfo { key: string; label: string }

export type SettingKind =
  | { type: "text" }
  | { type: "number" }
  | { type: "bool" }
  | { type: "password" }
  | { type: "select"; options: { value: string; label: string }[] };

export interface SettingDef {
  key: string;
  label: string;
  kind: SettingKind;
  fileId: string;
  help: string;
}

export interface ProviderInfo {
  id: string;
  displayName: string;
  steamAppId: number | null;
  branches: BranchInfo[];
  settings: SettingDef[];
  defaultBranch: string;
  /** Servidor de Java con memoria configurable. */
  usesMemory: boolean;
  protocol: "udp" | "tcp";
  supportsTunnel: boolean;
  /** Crear el servidor implica aceptar el EULA de Minecraft. */
  needsEula: boolean;
  joinHint: string;
  /** Tiene contraseña de administrador (solo Project Zomboid). */
  usesAdminPassword: boolean;
}

export interface ServerInstance {
  id: string;
  name: string;
  provider: string;
  installationId: string;
  serverName: string;
  dataDir: string;
  adminPassword: string;
  autoUpdateOnStart: boolean;
  extraArgs: string[];
  memoryGb?: number | null;
  createdAt: string;
  shared?: SharedInfo | null;
}

export interface Peer { deviceId: string; name: string }
export type SyncMode = "cloud" | "syncthing";
export interface SharedInfo { groupId: string; folderId: string; role: "owner" | "member"; peers: Peer[]; syncMode?: SyncMode; autoPull?: boolean }

export interface InstanceInfo extends ServerInstance {
  status: ServerStatus;
  ports: number[];
  branch: string;
  buildid: string | null;
  installPath: string;
  installed: boolean;
  installManaged: boolean;
  failure: Failure | null;
  reattached: boolean;
  extraArgsText: string;
  totalRamGb: number;
  autoMemoryGb: number;
  effectiveMemoryGb: number;
}

export interface Failure { message: string; lines: string[] }

export interface InstancePatch {
  adminPassword?: string;
  autoUpdateOnStart?: boolean;
  extraArgs?: string[];
  /** GB para este PC; 0 = automática. */
  memoryGb?: number;
  /** ServerHub abre los puertos por UPnP (juegos que no son Project Zomboid). */
  autoUpnp?: boolean;
}

export interface ConfigFile {
  id: string;
  label: string;
  path: string;
  kind: "ini" | "lua" | "text";
}

export type UpdateStatus =
  | { state: "upToDate"; buildid: string }
  | { state: "updateAvailable"; current: string | null; latest: string }
  | { state: "unknown"; reason: string };

export interface ServerLogEvent { id: string; line: string }
export interface ServerLogClearEvent { id: string }
export type EndKind = "manual" | "idle" | "remote" | "crashed" | "interrupted";
export interface HistorySession {
  id: string; host: string; startedAt: string; lastSeen: string; endedAt: string | null;
  endKind: EndKind | null; endReason: string | null; endBy: string | null; pcOff: boolean;
  peakPlayers: number; playersNow: number | null; players: string[]; hasLog: boolean;
}
export interface HistoryView {
  sessions: HistorySession[]; totalSecs: number; count: number; peakPlayers: number;
  uniquePlayers: number; active: string | null; cloudError: string | null;
}
export interface ServerStatusEvent { id: string; status: ServerStatus }
export interface ServerErrorEvent { id: string; message: string }

export type ShutdownAction = "server" | "restart" | "pc" | "suspend" | "hibernate";
export interface ShutdownPolicy {
  idleEnabled: boolean; idleMinutes: number; idleAction: ShutdownAction;
  remoteServer: boolean; remotePc: boolean;
  scheduleEnabled: boolean; scheduleTime: string; scheduleAction: ShutdownAction;
  protectEnabled: boolean; protectFrom: string; protectTo: string;
  maxHours: number; maxHoursAction: ShutdownAction;
  wolMac: string;
}
export interface PendingShutdown { id: string; action: ShutdownAction; reason: string; atMs: number }
export interface ShutdownView {
  policy: ShutdownPolicy;
  canCountPlayers: boolean;
  players: number | null;
  idleLeftSecs: number | null;
  cloud: boolean;
  pending: PendingShutdown | null;
}
export interface RemoteShutdownView { allowServer: boolean; allowPc: boolean; hostName: string }
export interface UpdateProgressEvent { id: string; percent: number | null; line: string }

export const STATUS_LABEL: Record<ServerStatus, string> = {
  stopped: "Detenido",
  updating: "Actualizando",
  starting: "Iniciando",
  running: "En marcha",
  stopping: "Deteniendo",
  crashed: "Caído",
  updateFailed: "Error de actualización",
};

// ---------- modo amigos ----------
export type StartEval =
  | { kind: "go" }
  | { kind: "wait"; message: string }
  | { kind: "blocked"; message: string }
  | { kind: "confirm"; messages: string[] };

export type StartOutcome =
  | { kind: "started" }
  | { kind: "wait"; message: string }
  | { kind: "confirm"; messages: string[] };

export interface PeerStatus { deviceId: string; name: string; connected: boolean; completion: number }
export interface HostView { deviceId: string; name: string; startedAt: string; heartbeatAt: string; isMe: boolean; stale: boolean }
export interface HandoffView { phase: "syncing" | "done" | "nobody"; percent: number; message: string }
export interface SharedStatus {
  instanceId: string;
  folderId: string;
  state: string;
  syncPercent: number;
  needItems: number;
  peers: PeerStatus[];
  host: HostView | null;
  conflicts: string[];
  handoff: HandoffView | null;
  start: StartEval;
  error: string | null;
}
export interface PendingDevice { deviceId: string; name: string; address: string; time: string }
export interface SharingSnapshot {
  deviceName: string;
  myDeviceId: string | null;
  running: boolean;
  error: string | null;
  pending: PendingDevice[];
  statuses: SharedStatus[];
}
export interface HandoffDoneEvent { id: string; name: string }

// ---------- nube del grupo ----------
export type CloudProvider = "r2" | "b2" | "s3";
export interface CloudInput {
  provider: CloudProvider;
  accountId: string;
  endpoint: string;
  region: string;
  bucket: string;
  accessKeyId: string;
  secret: string;
}
export interface TestStep { name: string; ok: boolean; detail: string }
export interface TestReport { ok: boolean; atomicLock: boolean; steps: TestStep[]; message: string }
export interface RemoteInfo { generation: number; hostName: string | null; updatedAt: string | null }
export interface HostInfo {
  hostName: string;
  publicIp: string | null;
  lanIps: string[];
  port: number;
  udpPort: number;
  serverPasswordRequired: boolean;
  publicName: string;
  upnpEnabled: boolean | null;
  steamHint: string;
  /** Id del juego (proveedor) y protocolo del puerto principal. */
  game?: string;
  protocol?: "udp" | "tcp";
  ready?: boolean;
  upnpStatus?: "checking" | "ok" | "failed" | "disabled" | "unknown" | null;
  gatewayExternalIp?: string | null;
  cgnatSuspected?: boolean;
  doubleRouterSuspected?: boolean;
  firewallStatus?: "allowed" | "blocked" | "unknown" | null;
  /** `ip:puerto` del túnel de playit si el anfitrión conecta por túnel. */
  tunnelAddress?: string | null;
  tunnelReady?: boolean;
  tunnelError?: string | null;
}
export type ConnMode = "auto" | "direct" | "tunnel";
export interface TunnelView {
  configured: boolean; host: string; hostname: string; port: number; udpPort: number;
  mode: ConnMode; useTunnel: boolean; linked: boolean; canPair: boolean; agentError?: string | null;
}
export interface TunnelPairEvent { id: string; message: string; url: string | null }
export interface FirewallStatus { kind: "windows" | "firewalld" | "none" | "error"; allowed: boolean; blocked: boolean; ports: string; message?: string | null }
export interface ProbeTarget { addr: string; ok: boolean; rttMs: number | null; pong: boolean }
export interface ProbeResult { public: ProbeTarget | null; lan: ProbeTarget | null }
export interface CloudHost {
  deviceId: string; name: string; startedAt: string; heartbeatAt: string; isMe: boolean; stale: boolean;
  info: HostInfo | null;
}
export interface MemberView {
  deviceId: string; name: string; role: "owner" | "member"; isMe: boolean;
  status: "hosting" | "online" | "offline";
  lastSeen: string; joinedAt: string; appVersion: string; os: string;
  upToDate: boolean | null;
}
export interface CloudStatus {
  instanceId: string;
  provider: string;
  bucket: string;
  endpoint: string;
  atomicLock: boolean;
  phase: "idle" | "acquiring" | "pulling" | "pushing" | "error";
  percent: number;
  message: string;
  remote: RemoteInfo | null;
  localGeneration: number;
  host: CloudHost | null;
  hosting: boolean;
  pushFailed: boolean;
  error: string | null;
  start: StartEval;
  checkedAt: string | null;
  lastResult: string | null;
  members: MemberView[];
  removed: boolean;
  tunnel: TunnelView | null;
}
export interface VersionInfo { generation: number; createdAt: string; isCurrent: boolean }

// ---------- editor visual de ajustes ----------
export type FieldValue = string | number | boolean;
export type FieldKind =
  | { type: "bool" }
  | { type: "int"; min: number | null; max: number | null; step: number }
  | { type: "float"; min: number | null; max: number | null; step: number }
  | { type: "enum"; options: { value: number; label: string }[] }
  | { type: "text" }
  | { type: "password" }
  | { type: "list"; separator: string };
export interface ConfigField {
  path: string;
  label: string;
  description: string;
  kind: FieldKind;
  value: FieldValue;
  default: FieldValue | null;
  secret: boolean;
}
export interface ConfigSection { id: string; label: string; icon: string | null; fields: ConfigField[] }
export interface ConfigDoc { id: string; label: string; fileId: string; sections: ConfigSection[]; error: string | null }

export interface ModItem { key: string; name: string; enabled: boolean; size: number; group: string; locked: boolean }
export interface ModGroup { id: string; label: string; hint: string; placeholder: string }
export interface ModsView {
  kind: "files" | "ids" | "none"; note: string; folder: string | null; ext: string; canToggle: boolean; canSearch: boolean; canExport: boolean; mcVersion: string | null;
  groups: ModGroup[]; items: ModItem[];
}
export interface ModHit { projectId: string; title: string; description: string; author: string; downloads: number }

export interface DiscordView { hasWebhook: boolean; hint: string; onOpen: boolean; onClose: boolean; onCrash: boolean }
export interface MetricSample { t: number; cpu: number; ramMb: number; players: number | null }
export interface MetricsAlert { kind: "cpu" | "ram"; message: string }
export interface MetricsView { samples: MetricSample[]; alert: MetricsAlert | null; totalRamMb: number; cpuThreads: number; intervalSecs: number }
