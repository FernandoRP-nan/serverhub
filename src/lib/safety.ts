import { invoke } from "@tauri-apps/api/core";

export interface BackupPolicy {
  enabled: boolean;
  intervalMinutes: number;
  keep: number;
  onStop: boolean;
  beforeUpdate: boolean;
  beforeMods: boolean;
}
export interface RestartPolicy { enabled: boolean; maxAttempts: number }
export type BackupKind = "auto" | "manual" | "preUpdate" | "preMods" | "preRestore";
export interface BackupItem { name: string; createdAt: string; kind: BackupKind; note: string; size: number }
export interface BackupsView {
  policy: BackupPolicy;
  items: BackupItem[];
  totalSize: number;
  folder: string;
  busy: boolean;
  lastError: string | null;
  shared: boolean;
}
export interface RestartView {
  policy: RestartPolicy;
  used: number;
  pendingSecs: number | null;
  gaveUp: boolean;
  lastEvent: string | null;
}

export const KIND_LABEL: Record<BackupKind, string> = {
  auto: "Automática",
  manual: "Manual",
  preUpdate: "Antes de actualizar",
  preMods: "Antes de cambiar mods",
  preRestore: "Antes de restaurar",
};

export function fmtSize(n: number): string {
  if (n < 1024) return `${n} B`;
  const u = ["KB", "MB", "GB", "TB"];
  let v = n / 1024, i = 0;
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
  return `${v.toFixed(v >= 100 ? 0 : 1)} ${u[i]}`;
}

export const safetyApi = {
  getBackups: (id: string) => invoke<BackupsView>("get_backups", { id }),
  setBackupPolicy: (id: string, policy: BackupPolicy) => invoke<void>("set_backup_policy", { id, policy }),
  createBackup: (id: string, note?: string) => invoke<void>("create_backup", { id, note: note ?? null }),
  restoreBackup: (id: string, name: string) => invoke<string>("restore_backup", { id, name }),
  deleteBackup: (id: string, name: string) => invoke<void>("delete_backup", { id, name }),
  getRestart: (id: string) => invoke<RestartView>("get_restart", { id }),
  setRestartPolicy: (id: string, policy: RestartPolicy) => invoke<void>("set_restart_policy", { id, policy }),
  cancelRestart: (id: string) => invoke<void>("cancel_restart", { id }),
  openFolder: (path: string) => invoke<void>("open_folder", { path }),
};
