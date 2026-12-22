<script lang="ts">
  import { onMount } from "svelte";
  import { api, events } from "../lib/api";
  import { run } from "../lib/store.svelte";
  import type { EndKind, HistorySession, HistoryView, InstanceInfo } from "../lib/types";

  let { inst }: { inst: InstanceInfo } = $props();
  let view = $state<HistoryView | null>(null);
  let open = $state<string | null>(null);
  let now = $state(Date.now());
  let logOf = $state<string | null>(null);
  let logLines = $state<string[]>([]);
  let limit = $state(20);
  const logged = $derived(view ? view.sessions.filter((s) => s.hasLog).length : 0);

  async function showLog(s: HistorySession) {
    if (logOf === s.id) { logOf = null; return; }
    const l = await run(() => api.readSessionLog(inst.id, s.id));
    if (l) { logLines = l; logOf = s.id; }
  }
  async function delLog(s: HistorySession) {
    if (!confirm("¿Borrar el registro de esta sesión? El resto del historial se conserva.")) return;
    if (await run(() => api.deleteSessionLog(inst.id, s.id), "Registro borrado") !== undefined) { if (logOf === s.id) logOf = null; load(); }
  }
  async function delAll() {
    if (!confirm("¿Borrar todos los registros de sesión de este servidor? (El historial de sesiones se conserva.)")) return;
    logOf = null;
    await run(() => api.deleteAllSessionLogs(inst.id), "Registros borrados");
    load();
  }
  async function saveLimit() {
    const n = Math.max(1, Math.min(200, Math.floor(Number(limit) || 20)));
    limit = n;
    await run(() => api.setLogLimit(n), `Se conservan los últimos ${n} registros`);
    load();
  }

  async function load() {
    const v = await run(() => api.getHistory(inst.id));
    if (v) view = v;
  }

  onMount(() => {
    load();
    api.getLogLimit().then((n) => (limit = n)).catch(() => {});
    const t = setInterval(() => { now = Date.now(); }, 1000);
    const r = setInterval(load, 30000);
    let off: (() => void) | undefined;
    let dead = false;
    events.onHistory((id) => { if (id === inst.id) load(); }).then((u) => (dead ? u() : (off = u)));
    return () => { dead = true; off?.(); clearInterval(t); clearInterval(r); };
  });

  function dur(secs: number): string {
    const s = Math.max(0, Math.floor(secs));
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
    if (h > 0) return `${h} h ${m} min`;
    if (m > 0) return `${m} min`;
    return `${s} s`;
  }
  const secsOf = (s: HistorySession) =>
    ((s.endedAt ? new Date(s.endedAt).getTime() : now) - new Date(s.startedAt).getTime()) / 1000;
  const total = $derived(view ? view.sessions.reduce((a, s) => a + secsOf(s), 0) : 0);
  const when = (iso: string) => new Date(iso).toLocaleString([], { day: "2-digit", month: "short", hour: "2-digit", minute: "2-digit" });

  const KIND: Record<EndKind, string> = {
    manual: "Detenido", idle: "Por inactividad", remote: "Apagado a petición", crashed: "Se cayó", interrupted: "Cortado",
  };
  function ending(s: HistorySession): string {
    if (!s.endedAt) return "En marcha";
    const k = s.endKind ? KIND[s.endKind] : "Terminó";
    const by = s.endBy ? ` · ${s.endBy}` : "";
    return `${k}${by}${s.pcOff ? " · y se apagó la PC" : ""}`;
  }
</script>

<div class="pane">
  {#if view}
    <div class="stats">
      <div><b>{dur(total)}</b><span>tiempo encendido en total</span></div>
      <div><b>{view.count}</b><span>sesiones</span></div>
      <div><b>{view.peakPlayers}</b><span>máx. jugadores a la vez</span></div>
      <div><b>{view.uniquePlayers}</b><span>jugadores distintos</span></div>
    </div>
    {#if view.cloudError}
      <div class="notice">No se pudo leer el historial de los demás en la nube; se muestra lo de esta PC. ({view.cloudError})</div>
    {/if}
    {#if !view.sessions.length}
      <div class="empty">Aún no hay sesiones. Aquí aparecerá quién enciende el servidor, cuánto dura y cuántos jugadores entran.</div>
    {/if}
    <div class="list">
      {#each view.sessions as s (s.id)}
        <button class="row" class:live={!s.endedAt} onclick={() => (open = open === s.id ? null : s.id)}>
          <div class="main">
            <b>{s.host || "—"}</b>
            <span class="dim">{when(s.startedAt)}{s.endedAt ? ` → ${when(s.endedAt)}` : ""}</span>
          </div>
          <div class="meta">
            <span class="dur">{dur(secsOf(s))}</span>
            <span class="pl" title="Máximo de jugadores a la vez">👥 {s.endedAt ? s.peakPlayers : (s.playersNow ?? s.peakPlayers)}{!s.endedAt && s.playersNow != null ? " ahora" : ""}</span>
            <span class="end {s.endKind ?? (s.endedAt ? '' : 'on')}">{ending(s)}</span>
          </div>
          {#if open === s.id}
            <div class="detail">
              {#if s.endReason}<div><span class="dim">Motivo:</span> {s.endReason}</div>{/if}
              <div><span class="dim">Máximo a la vez:</span> {s.peakPlayers}</div>
              <div><span class="dim">Jugadores:</span> {s.players.length ? s.players.join(", ") : "sin nombres registrados"}</div>
              <div class="acts">
                {#if s.hasLog}
                  <span role="button" tabindex="0" class="lnk" onclick={(e) => { e.stopPropagation(); showLog(s); }} onkeydown={(e) => e.key === "Enter" && showLog(s)}>{logOf === s.id ? "Ocultar registro" : "Ver registro"}</span>
                  {#if s.id !== view?.active}<span role="button" tabindex="0" class="lnk bad" onclick={(e) => { e.stopPropagation(); delLog(s); }} onkeydown={(e) => e.key === "Enter" && delLog(s)}>Borrar registro</span>{/if}
                {:else}<span class="dim">Sin registro guardado en esta PC.</span>{/if}
              </div>
              {#if logOf === s.id}<pre class="mono logv">{logLines.join("\n")}</pre>{/if}
            </div>
          {/if}
        </button>
      {/each}
    </div>
    <div class="limit">
      <span>Registros de sesión guardados: {logged}. Conservar los últimos</span>
      <input type="number" min="1" max="200" bind:value={limit} onchange={saveLimit} style="width:70px" />
      <span>por servidor (los más antiguos se borran solos).</span>
      <button class="ghost" disabled={!logged} onclick={delAll}>Borrar todos los registros</button>
    </div>
    <p class="note">Los jugadores se leen del comando «players» del servidor cada minuto, por eso un jugador que entra y sale entre dos lecturas puede no aparecer.{inst.shared ? " En servidores compartidos en la nube ves también las sesiones de los demás." : ""}</p>
  {:else}
    <div class="empty">Cargando…</div>
  {/if}
</div>

<style>
  .pane { flex: 1; min-height: 0; overflow: auto; padding: 14px 22px 20px; display: flex; flex-direction: column; gap: 12px; }
  .stats { display: grid; grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); gap: 10px; }
  .stats div { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 10px 14px; display: flex; flex-direction: column; gap: 2px; }
  .stats b { font-size: 20px; font-weight: 650; }
  .stats span { font-size: 11.5px; color: var(--faint); }
  .list { display: flex; flex-direction: column; gap: 6px; }
  .row { display: flex; flex-wrap: wrap; justify-content: space-between; gap: 6px 16px; text-align: left; background: var(--panel);
    border: 1px solid var(--line); border-radius: 8px; padding: 9px 14px; }
  .row.live { border-color: var(--ok); }
  .main { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .meta { display: flex; align-items: center; gap: 14px; flex-wrap: wrap; }
  .dur { font-weight: 600; }
  .dim { color: var(--faint); font-size: 12px; }
  .end { font-size: 12px; color: var(--dim); }
  .end.on { color: var(--ok); } .end.crashed { color: var(--bad); } .end.interrupted { color: var(--warn); }
  .detail { flex-basis: 100%; border-top: 1px solid var(--line); padding-top: 8px; margin-top: 4px; font-size: 12.5px; display: flex; flex-direction: column; gap: 3px; }
  .acts { display: flex; gap: 14px; margin-top: 4px; }
  .lnk { color: var(--accent); cursor: pointer; } .lnk.bad { color: var(--bad); }
  .logv { max-height: 260px; overflow: auto; background: #090b0d; border: 1px solid var(--line); border-radius: 6px; padding: 8px; font-size: 11.5px; white-space: pre-wrap; word-break: break-all; margin: 6px 0 0; color: #b9c1cb; cursor: text; user-select: text; }
  .limit { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; font-size: 12.5px; color: var(--dim); }
  .empty { color: var(--faint); padding: 8px 0; }
  .note { color: var(--faint); font-size: 11.5px; margin: 0; }
</style>
