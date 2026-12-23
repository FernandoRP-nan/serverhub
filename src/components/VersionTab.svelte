<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { api, events } from "../lib/api";
  import { run, isActive, providerOf, refreshOne, repair } from "../lib/store.svelte";
  import type { InstanceInfo, UpdateStatus } from "../lib/types";
  import McVersion from "./McVersion.svelte";

  let { inst }: { inst: InstanceInfo } = $props();
  let busy = $state(false);
  const prov = $derived(providerOf(inst));
  const steam = $derived(!!prov?.steamAppId);
  const locked = $derived(isActive(inst.status) && inst.status !== "updating");
  const updating = $derived(inst.status === "updating" || busy);
  let status = $state<UpdateStatus | null>(null);
  let checking = $state(false);
  let percent = $state<number | null>(null);
  let upLog = $state<string[]>([]);
  let logBox = $state<HTMLDivElement>();

  const CUSTOM = "__custom";
  // svelte-ignore state_referenced_locally
  let pick = $state(inst.branch.split(":")[0]);
  // svelte-ignore state_referenced_locally
  let ver = $state(inst.branch.split(":")[1] ?? "");
  let custom = $state("");
  let ack = $state(false);
  const instBase = $derived(inst.branch.split(":")[0]);
  const target = $derived((pick === CUSTOM ? custom.trim() : pick + (ver ? `:${ver}` : "")) || inst.branch);
  $effect(() => { pick; untrack(() => { if (pick !== instBase) ver = ""; }); });
  const branchChanged = $derived(target !== inst.branch);
  /** Nombre legible del destino («Fabric (mods) · 1.21.4») en vez de la clave interna. */
  const targetLabel = $derived(
    pick === CUSTOM ? target : (prov?.branches.find((b) => b.key === pick)?.label ?? pick) + (ver ? ` · ${ver}` : ""),
  );

  $effect(() => {
    if (prov && !prov.branches.some((b) => b.key === instBase) && pick === instBase) {
      pick = CUSTOM; custom = inst.branch;
    }
  });

  onMount(() => {
    let off: (() => void) | undefined; let dead = false;
    events.onUpdateProgress((e) => {
      if (e.id !== inst.id) return;
      if (e.percent !== null) percent = e.percent;
      if (e.line) { upLog.push(e.line); if (upLog.length > 500) upLog.splice(0, 100); }
      queueMicrotask(() => logBox && (logBox.scrollTop = logBox.scrollHeight));
    }).then((u) => (dead ? u() : (off = u)));
    return () => { dead = true; off?.(); };
  });

  async function check() {
    checking = true;
    const r = await run(() => api.checkUpdates(inst.id));
    checking = false;
    if (r) status = r;
  }
  async function update() {
    busy = true; percent = null; upLog = [];
    const ok = await run(() => api.updateInstallation(inst.id), "Instalación actualizada");
    busy = false;
    await refreshOne(inst.id);
    if (ok !== undefined) { percent = 100; status = null; }
  }
  async function doRepair() {
    busy = true; percent = null; upLog = [];
    await repair(inst.id);
    busy = false;
  }
  async function changeBranch() {
    const r = await run(() => api.changeBranch(inst.id, target), "Rama cambiada");
    ack = false;
    if (r) { await refreshOne(inst.id); status = null; }
  }
</script>

<div class="wrap">
  <div class="card">
    <h3>Instalación</h3>
    <dl>
      <dt>{steam ? "Rama" : "Tipo"}</dt><dd>{prov?.branches.find((b) => b.key === instBase)?.label ?? instBase}{inst.branch.includes(":") ? ` · Minecraft ${inst.branch.split(":")[1]}` : ""} <span class="mono dim small">({inst.branch})</span></dd>
      <dt>{steam ? "Build" : "Versión"}</dt><dd class="mono">{inst.buildid ?? "no instalado"}</dd>
      <dt>Carpeta</dt><dd class="mono small">{inst.installPath}{#if !inst.installManaged} <span class="dim">(externa)</span>{/if}</dd>
    </dl>

    <div class="row">
      <button onclick={check} disabled={checking || updating}>{checking ? "Buscando…" : "Buscar actualizaciones"}</button>
      <button class="primary" onclick={update} disabled={locked || updating}>
        {updating ? "Actualizando…" : inst.installed ? "Actualizar ahora" : "Instalar ahora"}
      </button>
      <button onclick={doRepair} disabled={locked || updating || !inst.installed}
        title="Vuelve a descargar y valida todos los ficheros del servidor">Reparar instalación</button>
    </div>

    {#if status}
      {#if status.state === "upToDate"}
        <div class="res ok">Estás al día. <span class="mono small">{steam ? "build" : "versión"} {status.buildid}</span></div>
      {:else if status.state === "updateAvailable"}
        <div class="notice">Hay una actualización: <span class="mono">{status.current ?? "—"}</span> → <span class="mono">{status.latest}</span></div>
      {:else}
        <div class="notice">No se pudo comprobar: {status.reason}</div>
      {/if}
    {/if}
    {#if locked}<div class="hint">Detén el servidor para actualizar.</div>{/if}

    {#if updating || upLog.length}
      <div class="bar"><div class="fill" class:indet={percent === null && updating} style="width:{percent ?? 100}%"></div></div>
      <div class="small dim">{percent !== null ? `${percent.toFixed(0)} %` : updating ? "Trabajando…" : ""}</div>
      <div class="ulog mono" bind:this={logBox}>{#each upLog as l}<div>{l}</div>{/each}</div>
    {/if}
  </div>

  <div class="card">
    <h3>{steam ? "Cambiar de rama" : "Cambiar de tipo de servidor"}</h3>
    <div class="notice bad">
      {#if steam}
        Los mundos pueden ser incompatibles entre ramas (por ejemplo, estable e inestable): un mundo guardado en la
        inestable puede no abrirse al volver a la estable.
      {:else}
        Los mundos pueden ser incompatibles entre tipos (por ejemplo, vanilla y Paper, o una instantánea y la versión estable):
        un mundo guardado en una versión nueva puede no abrirse en una anterior.
      {/if}
      Recomendado: <b>clona el servidor antes</b> y cambia en la copia.
    </div>
    <div class="row">
      <select class="grow" bind:value={pick} disabled={locked || updating}>
        {#each prov?.branches ?? [] as b}<option value={b.key}>{b.label}{steam ? ` (${b.key})` : ""}</option>{/each}
        {#if steam}<option value={CUSTOM}>Otra rama…</option>{/if}
      </select>
      {#if pick === CUSTOM}<input class="grow mono" type="text" placeholder="nombre de la rama" bind:value={custom} />{/if}
    </div>
    <McVersion provider={inst.provider} base={pick} bind:value={ver} disabled={locked || updating} />
    <label class="row small"><input type="checkbox" bind:checked={ack} /> Entiendo que mis mundos podrían dejar de funcionar</label>
    <div class="row">
      <button class="danger" disabled={!branchChanged || !ack || locked || updating} onclick={changeBranch}>Cambiar a «{targetLabel}»</button>
      <span class="hint">Se descargará la rama nueva al iniciar o con «Actualizar ahora».</span>
    </div>
  </div>
</div>

<style>
  .wrap { flex: 1; overflow-y: auto; padding: 14px 22px 22px; display: grid; gap: 14px; align-content: start; max-width: 760px; }
  .card { background: var(--panel); border: 1px solid var(--line); border-radius: 10px; padding: 14px 16px; display: grid; gap: 10px; }
  h3 { margin: 0; font-size: 11.5px; text-transform: uppercase; letter-spacing: .08em; color: var(--faint); font-weight: 650; }
  dl { display: grid; grid-template-columns: 70px 1fr; gap: 4px 12px; margin: 0; }
  dt { color: var(--dim); } dd { margin: 0; word-break: break-all; }
  .res.ok { color: var(--ok); }
  .bar { height: 6px; background: var(--line); border-radius: 99px; overflow: hidden; }
  .fill { height: 100%; background: var(--accent); transition: width .25s; }
  .fill.indet { background: repeating-linear-gradient(45deg, var(--accent) 0 8px, #b97f20 8px 16px); animation: slide 1s linear infinite; background-size: 22px 22px; }
  @keyframes slide { to { background-position: 22px 0; } }
  .ulog { max-height: 180px; overflow: auto; background: #090b0d; border: 1px solid var(--line); border-radius: 6px; padding: 6px 10px; font-size: 11.5px; color: #9aa4b0; }
  .ulog div { white-space: pre-wrap; word-break: break-all; }
  .row input[type=checkbox] { width: auto; }
</style>
