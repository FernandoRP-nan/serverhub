import { invoke } from "@tauri-apps/api/core";

export interface RemoteView {
  enabled: boolean;
  port: number;
  listening: boolean;
  token: string;
  allowPc: boolean;
  /** Direcciones con el código incluido, para abrir en el celular. */
  urls: string[];
  error: string | null;
}

export const remoteApi = {
  get: () => invoke<RemoteView>("remote_get"),
  set: (enabled: boolean, port: number, allowPc: boolean) => invoke<RemoteView>("remote_set", { enabled, port, allowPc }),
  regenerate: () => invoke<RemoteView>("remote_regenerate"),
};
