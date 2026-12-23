import { api, events } from "./api";
import type { PendingShutdown, CloudStatus, InstanceInfo, ProviderInfo, ServerStatus, SharedStatus, SharingSnapshot } from "./types";

export type Dialog =
  | { kind: "new"; copyFrom?: string }
  | { kind: "clone"; id: string }
  | { kind: "rename"; id: string }
  | { kind: "delete"; id: string }
  | { kind: "share"; id: string }
  | { kind: "convert"; id: string }
  | { kind: "join" }
  | { kind: "import" }
  | { kind: "firewall"; id: string };

export interface Toast { id: number; text: string; level: "error" | "ok" }

export const app = $state({
  instances: [] as InstanceInfo[],
  providers: [] as ProviderInfo[],
  selectedId: null as string | null,
  loaded: false,
  dialog: null as Dialog | null,
  quitAsk: false,
  toasts: [] as Toast[],
});

/** Apagado en cuenta atrás (uno a la vez). */
export const shutdown = $state({ pending: null as PendingShutdown | null });

let toastSeq = 0;
export function toast(text: string, level: Toast["level"] = "error") {
  // Evita avisos duplicados: el evento server-error y el error del comando dicen lo mismo.
  const dup = app.toasts.find((t) => t.text.includes(text));
  if (dup) return;
  const longer = app.toasts.find((t) => text.includes(t.text));
  if (longer) dismiss(longer.id);
  const id = ++toastSeq;
  app.toasts.push({ id, text, level });
  setTimeout(() => dismiss(id), level === "error" ? 7000 : 3500);
}
export function dismiss(id: number) {
  const i = app.toasts.findIndex((t) => t.id === id);
  if (i >= 0) app.toasts.splice(i, 1);
}

/** Ejecuta una llamada al backend mostrando el error como toast. Devuelve undefined si falla. */
export async function run<T>(fn: () => Promise<T>, okMsg?: string): Promise<T | undefined> {
  try {
    const r = await fn();
    if (okMsg) toast(okMsg, "ok");
    return r;
  } catch (e) {
    toast(typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e));
    return undefined;
  }
}

/** Repara la instalación (actualizar con validate). */
export async function repair(id: string) {
  await run(() => api.repairInstallation(id), "Instalación reparada");
  await refreshOne(id);
}

export const sharing = $state<SharingSnapshot>({
  deviceName: "", myDeviceId: null, running: false, error: null, pending: [], statuses: [],
});
export const sharedStatus = (id: string): SharedStatus | null =>
  sharing.statuses.find((s) => s.instanceId === id) ?? null;
export function applySharing(s: SharingSnapshot) { Object.assign(sharing, s); }

export const cloud = $state({ statuses: [] as CloudStatus[] });
export const cloudStatus = (id: string): CloudStatus | null => cloud.statuses.find((s) => s.instanceId === id) ?? null;
export const isCloud = (i: { shared?: { syncMode?: string } | null } | null | undefined) => i?.shared?.syncMode === "cloud";
/** Hay una subida/descarga en curso o una subida pendiente tras parar el servidor. */
export const cloudBusy = () => cloud.statuses.some((s) =>
  s.phase === "pushing" || s.phase === "pulling" || (s.hosting && !app.instances.find((i) => i.id === s.instanceId && isActive(i.status))));

/** "hace 3 min" a partir de una fecha ISO. */
export function ago(iso: string | null | undefined): string {
  if (!iso) return "";
  const s = Math.max(0, (Date.now() - new Date(iso).getTime()) / 1000);
  if (s < 60) return "hace un momento";
  if (s < 3600) return `hace ${Math.floor(s / 60)} min`;
  if (s < 86400) return `hace ${Math.floor(s / 3600)} h`;
  return `hace ${Math.floor(s / 86400)} d`;
}

/** Pulsa "Iniciar" gestionando esperas y confirmaciones del modo amigos. */
let fwResolve: ((allow: boolean | null) => void) | null = null;
/** Respuesta del aviso de Firewall: true = permitir, false = continuar sin permitir. */
export function answerFirewall(allow: boolean) { const r = fwResolve; fwResolve = null; closeDialog(); r?.(allow); }

/** En Windows, si no hay regla (o hay un bloqueo) pregunta antes de arrancar. `false` = cancelar. */
async function ensureFirewall(id: string): Promise<boolean> {
  const inst = app.instances.find((i) => i.id === id);
  if (!inst) return true;
  // Por túnel el agente conecta hacia fuera: no hace falta ninguna regla de entrada.
  if (cloudStatus(id)?.tunnel?.useTunnel) return true;
  const st = await api.getFirewallStatus(id).catch(() => null);
  // Solo "no hay regla" o "bloqueado": nunca con "desconocido" ni "permitido".
  if (!st || st.kind !== "windows" || (st.allowed && !st.blocked)) return true;
  const key = `sh.fwDeclined.${inst.installationId}`;
  if (Number(localStorage.getItem(key) ?? 0) >= 2) return true;
  const answer = await new Promise<boolean | null>((res) => { fwResolve = res; app.dialog = { kind: "firewall", id }; });
  if (answer === null) return false;
  if (answer) {
    await run(() => api.allowFirewall(id), "Firewall configurado");
  } else {
    localStorage.setItem(key, String(Number(localStorage.getItem(key) ?? 0) + 1));
  }
  return true;
}

export async function startServer(id: string) {
  if (!(await ensureFirewall(id))) return;
  let r = await run(() => api.start(id));
  if (r?.kind === "confirm") {
    if (!confirm(r.messages.join("\n\n") + "\n\n¿Arrancar de todos modos?")) return;
    r = await run(() => api.start(id, true));
  }
  if (r?.kind === "wait") toast(r.message, "ok");
}

export const selected = () => app.instances.find((i) => i.id === app.selectedId) ?? null;
export const providerOf = (inst: InstanceInfo | null) =>
  inst ? app.providers.find((p) => p.id === inst.provider) ?? null : null;
export const isActive = (s: ServerStatus) => s !== "stopped" && s !== "crashed" && s !== "updateFailed";

export async function refresh() {
  const list = await run(api.listInstances);
  if (!list) return;
  app.instances = list;
  if (!app.selectedId || !list.some((i) => i.id === app.selectedId)) {
    app.selectedId = list[0]?.id ?? null;
  }
}

export async function refreshOne(id: string) {
  const info = await run(() => api.getInstance(id));
  if (!info) return;
  const i = app.instances.findIndex((x) => x.id === id);
  if (i >= 0) app.instances[i] = info;
  else app.instances.push(info);
}

/** Hay cambios sin guardar en un editor de ajustes. */
export const editing = $state({ dirty: false });
/** Pide confirmación si se va a abandonar un editor con cambios sin guardar. */
export function canLeave(): boolean {
  if (!editing.dirty) return true;
  if (!confirm("Hay cambios sin guardar. ¿Descartarlos?")) return false;
  editing.dirty = false;
  return true;
}

export function select(id: string) {
  if (id !== app.selectedId && !canLeave()) return;
  app.selectedId = id;
}
export const openDialog = (d: Dialog) => { app.dialog = d; };
export const closeDialog = () => {
  if (app.dialog?.kind === "firewall" && fwResolve) { const r = fwResolve; fwResolve = null; app.dialog = null; r(null); return; }
  app.dialog = null;
};

let started = false;
export async function init() {
  if (started) return;
  started = true;
  const provs = await run(api.listProviders);
  if (provs) app.providers = provs;
  await refresh();
  app.loaded = true;
  await events.onStatus((e) => {
    const inst = app.instances.find((i) => i.id === e.id);
    if (inst) inst.status = e.status;
    // buildid/puertos pueden cambiar tras actualizar o arrancar
    if (e.status === "stopped" || e.status === "running" || e.status === "crashed" || e.status === "updateFailed") refreshOne(e.id);
  });
  await events.onError((e) => {
    const name = app.instances.find((i) => i.id === e.id)?.name;
    toast(name ? `${name}: ${e.message}` : e.message);
  });
  applySharing(await api.sharingStatus());
  await events.onSharing(applySharing);
  cloud.statuses = (await run(api.cloudStatus)) ?? [];
  await events.onCloud((v) => { cloud.statuses = v; });
  await events.onHandoffDone((e) => toast(`Ya puedes apagar la PC: «${e.name}» está sincronizado con tus amigos.`, "ok"));
  await events.onShutdownPending((p) => { shutdown.pending = p; });
  await events.onShutdownCancelled(() => { shutdown.pending = null; });
  await events.onShutdownFailed((m) => { shutdown.pending = null; toast(m); });
  await events.onQuitRequested(() => { app.quitAsk = true; });
}
