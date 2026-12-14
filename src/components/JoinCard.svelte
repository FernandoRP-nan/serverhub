<script lang="ts">
  import { api } from "../lib/api";
  import { run, toast, isActive } from "../lib/store.svelte";
  import type { HostInfo, InstanceInfo } from "../lib/types";

  /** `host`: lo calcula este PC; `guest`: lo publicó quien hospeda. */
  let { inst, mode, info: given = null, compact = false }:
    { inst: InstanceInfo; mode: "host" | "guest"; info?: HostInfo | null; compact?: boolean } = $props();

  let local = $state<HostInfo | null>(null);
  let password = $state("");
  let showPw = $state(false);
  // svelte-ignore state_referenced_locally
  let open = $state(!compact);
  const info = $derived(mode === "guest" ? given : local);
  const active = $derived(isActive(inst.status));
  const ip = $derived(info?.publicIp ?? null);

  async function load() {
    if (mode === "host") local = (await run(() => api.getHostInfo(inst.id, active))) ?? null;
    const s = await run(() => api.getSettings(inst.id));
    password = s?.Password ?? "";
  }
  // Se recalcula al cambiar el estado del servidor (p. ej. al quedar listo).
  $effect(() => { inst.status; inst.id; load(); });

  const copy = async (t: string) => {
    try { await navigator.clipboard.writeText(t); toast("Copiado", "ok"); }
    catch { toast("No se pudo copiar: selecciona el texto y cópialo a mano"); }
  };
  const enableUpnp = async () => {
    if ((await run(() => api.setSettings(inst.id, { UPnP: "true" }), "UPnP activado")) !== undefined) await load();
  };
</script>

{#if info}
  <div class="card">
    <div class="top">
      <h3>{mode === "host" ? (active ? "Comparte estos datos" : "Datos de conexión") : `Cómo unirse a ${info.hostName}`}</h3>
      {#if compact}<button class="ghost" onclick={() => (open = !open)}>{open ? "Ocultar" : "Cómo unirse"}</button>{/if}
    </div>

    {#if mode === "host" && info.upnpEnabled === false}
      <div class="notice small">
        UPnP está desactivado: tus amigos de fuera de tu red quizá no puedan entrar si no abres los puertos en el router.
        <button onclick={enableUpnp} disabled={active} title={active ? "Detén el servidor para activarlo" : ""}>Activar UPnP</button>
        {#if active}<span class="hint">Detén el servidor para activarlo.</span>{/if}
      </div>
    {/if}

    {#if ip}
      <div class="row"><span class="dim">IP pública</span><b class="mono">{ip}:{info.port}</b>
        <button class="ghost" onclick={() => copy(`${ip}:${info.port}`)}>Copiar</button></div>
    {:else if mode === "host" && !active}
      <p class="dim small">La IP pública se muestra cuando el servidor esté prendido.</p>
    {:else}
      <p class="dim small">No se pudo averiguar la IP pública; pídesela a quien hospeda.</p>
    {/if}
    {#if open || !compact}
      {#each info.lanIps as l}
        <div class="row"><span class="dim">Misma red / casa</span><b class="mono">{l}:{info.port}</b>
          <button class="ghost" onclick={() => copy(`${l}:${info.port}`)}>Copiar</button></div>
      {/each}
      {#if info.serverPasswordRequired}
        <div class="row"><span class="dim">Contraseña del servidor</span>
          <b class="mono">{showPw ? password || "(no disponible)" : "••••••••"}</b>
          <button class="ghost" onclick={() => (showPw = !showPw)}>{showPw ? "Ocultar" : "Ver"}</button>
          {#if password}<button class="ghost" onclick={() => copy(password)}>Copiar</button>{/if}</div>
      {:else}
        <div class="row"><span class="dim">Contraseña del servidor</span><span>sin contraseña</span></div>
      {/if}
      <ol class="small steps">
        <li>En Project Zomboid: <b>Unirse</b> → añadir servidor (Favoritos / Internet).</li>
        <li>Pon la IP {ip ?? "del anfitrión"}, puerto <b class="mono">{info.port}</b>{info.serverPasswordRequired ? ", la contraseña del servidor" : ""}, y tu usuario y contraseña de cuenta del servidor.</li>
        <li>Si no conecta: el anfitrión debe tener abiertos en el router los puertos UDP <b class="mono">{info.port}</b> y <b class="mono">{info.udpPort}</b> (o UPnP activado). {info.steamHint}</li>
      </ol>
    {/if}
  </div>
{/if}

<style>
  .card { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 12px 14px; display: grid; gap: 8px; }
  .top { display: flex; justify-content: space-between; align-items: center; gap: 8px; }
  h3 { margin: 0; font-size: 13px; font-weight: 650; }
  p { margin: 0; }
  .row { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .row .dim { min-width: 150px; }
  .steps { margin: 0; padding-left: 18px; display: grid; gap: 3px; color: var(--dim); }
  .notice button { margin-left: 6px; }
</style>
