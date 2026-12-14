import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { getVersion } from "@tauri-apps/api/app";
import { api } from "./api";
import { app, isActive, toast, cloudBusy } from "./store.svelte";

export const updater = $state({
  version: "",
  available: null as string | null,
  checking: false,
  installing: false,
  dismissed: false,
});

let pending: Update | null = null;

const msg = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e));

/** Busca una versión nueva. `silent`: no avisa si no hay nada ni si falla (comprobación automática). */
export async function checkForUpdate(silent = true) {
  if (updater.checking || updater.installing) return;
  updater.checking = true;
  try {
    const u = await check();
    if (u) {
      if (pending?.version !== u.version) updater.dismissed = false;
      pending = u;
      updater.available = u.version;
    } else {
      pending = null;
      updater.available = null;
      if (!silent) toast("ServerHub está al día", "ok");
    }
  } catch (e) {
    if (!silent) toast(`No se pudo buscar actualizaciones: ${msg(e)}`);
  } finally {
    updater.checking = false;
  }
}

export const runningServers = () => app.instances.filter((i) => isActive(i.status));

/** Detiene los servidores (si los hay), descarga e instala la actualización y reinicia la app. */
export async function installUpdate() {
  if (!pending || updater.installing) return;
  const running = runningServers();
  if (running.length && !confirm(
    `Se detendrán los servidores encendidos (${running.map((s) => s.name).join(", ")}) y se sincronizarán antes de actualizar.\n\n¿Continuar?`)) return;
  updater.installing = true;
  try {
    // También espera a las subidas a la nube pendientes; si fallan, la actualización se aborta.
    if (running.length || cloudBusy()) await api.stopAllServers();
    await pending.downloadAndInstall();
    await relaunch();
  } catch (e) {
    toast(`No se pudo actualizar: ${msg(e)}`);
    updater.installing = false;
  }
}

let started = false;
export async function initUpdater() {
  if (started) return;
  started = true;
  try { updater.version = await getVersion(); } catch { /* sin versión */ }
  setTimeout(() => checkForUpdate(true), 5000);
  setInterval(() => checkForUpdate(true), 6 * 60 * 60 * 1000);
}
