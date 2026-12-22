<script lang="ts">
  import { api } from "../lib/api";
  import { app, run, openDialog, sharing, sharedStatus, toast, refresh } from "../lib/store.svelte";
  import type { InstanceInfo } from "../lib/types";
  import CloudTab from "./CloudTab.svelte";

  let { inst }: { inst: InstanceInfo } = $props();
  const sh = $derived(inst.shared ?? null);
  const ss = $derived(sharedStatus(inst.id));
  const owner = $derived(sh?.role === "owner");
  const running = $derived(inst.status !== "stopped" && inst.status !== "crashed" && inst.status !== "updateFailed");

  let name = $state(sharing.deviceName);
  let nameEdited = false;
  $effect(() => { if (!nameEdited) name = sharing.deviceName; });
  const saveName = async () => {
    if ((await run(() => api.setDeviceName(name), "Nombre guardado")) !== undefined) nameEdited = false;
  };

  let code = $state("");
  let busy = $state(false);
  const gen = async () => {
    busy = true;
    code = (await run(() => api.createInvite(inst.id))) ?? "";
    busy = false;
  };
  const copy = async () => {
    try { await navigator.clipboard.writeText(code); toast("Código copiado", "ok"); }
    catch { toast("No se pudo copiar: selecciona el texto y cópialo a mano"); }
  };

  let ip = $state("");
  const showIp = async () => { ip = (await run(api.getPublicIp)) ?? ""; };

  const leave = async () => {
    const msg = owner
      ? "Dejarás de compartir este servidor. Tus archivos se conservan, pero tus amigos dejarán de recibir cambios. ¿Continuar?"
      : "Saldrás del grupo. Tus archivos se conservan en este PC, pero ya no se sincronizarán. ¿Continuar?";
    if (!confirm(msg)) return;
    busy = true;
    if ((await run(() => api.leaveGroup(inst.id), owner ? "Ya no se comparte" : "Has salido del grupo")) !== undefined) await refresh();
    busy = false;
  };
  const pct = (n: number) => `${Math.floor(n)}%`;
</script>

{#if sh?.syncMode === "cloud"}
  <CloudTab {inst} />
{:else}
<div class="wrap">
  {#if !sh}
    <div class="card">
      <h3>Comparte este servidor con tus amigos</h3>
      <p class="dim">Cualquiera del grupo puede prender el servidor en su PC y los demás entran como siempre.
        El mundo se sincroniza solo entre vosotros; no hace falta configurar nada más.</p>
      <div><button class="primary" onclick={() => openDialog({ kind: "share", id: inst.id })} disabled={running}>Compartir con amigos</button>
        {#if running}<span class="hint"> Detén el servidor primero.</span>{/if}</div>
    </div>
  {:else}
    {#if sharing.error}<div class="notice bad">{sharing.error}</div>{/if}

    <div class="card">
      <h3>Amigos</h3>
      {#if ss?.peers.length}
        <ul class="peers">
          {#each ss.peers as p (p.deviceId)}
            <li>
              <span class="dot" class:on={p.connected}></span>
              <b>{p.name}</b>
              <span class="dim">{p.connected ? "conectado" : "desconectado"}</span>
              <span class="grow"></span>
              <span class="dim mono small">{pct(p.completion)} sincronizado</span>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="dim">Todavía no hay nadie más en el grupo.{owner ? " Genera un código y pásaselo a tus amigos." : ""}</p>
      {/if}
      {#if ss && ss.needItems > 0}<span class="hint">Tu copia recibe cambios ({ss.needItems} pendientes, {pct(ss.syncPercent)}).</span>{/if}
    </div>

    {#if owner}
      <div class="card">
        <h3>Invitar</h3>
        {#if code}
          <textarea class="mono" readonly rows="3" value={code} onfocus={(e) => e.currentTarget.select()}></textarea>
          <div class="row"><button onclick={copy}>Copiar código</button><button class="ghost" onclick={() => (code = "")}>Ocultar</button></div>
        {:else}
          <div><button onclick={gen} disabled={busy}>Generar código de invitación</button></div>
        {/if}
        <span class="notice small">El código incluye la contraseña de administrador del servidor: pásalo solo a amigos de confianza.
          Cuando tu amigo lo pegue en ServerHub, aparecerá aquí un aviso para aceptarlo.</span>
      </div>
    {/if}

    <div class="card">
      <h3>Tu nombre</h3>
      <div class="row">
        <input type="text" bind:value={name} oninput={() => (nameEdited = true)} placeholder="Cómo te ven tus amigos" />
        <button onclick={saveName} disabled={!name.trim() || name.trim() === sharing.deviceName}>Guardar</button>
      </div>
    </div>

    <div class="card">
      <h3>Cómo se conectan los jugadores</h3>
      <p class="dim">{#if inst.provider === "zomboid"}Tus amigos se unen como siempre desde Steam (invitación o «Unirse a la partida») o con tu IP pública y el puerto
        <b class="mono">{inst.ports[0] ?? 16261}</b>.{:else}Tus amigos se unen con tu IP pública y el puerto <b class="mono">{inst.ports[0]}</b>.{/if}</p>
      <div class="row">
        <button class="ghost" onclick={showIp}>Mostrar mi IP</button>
        {#if ip}<span class="mono">{ip}:{inst.ports[0] ?? "—"}</span>{/if}
      </div>
    </div>

    {#if ss?.conflicts.length}
      <div class="card warn">
        <h3>Conflictos de sincronización</h3>
        <p class="dim">Dos personas cambiaron el mismo archivo a la vez. Syncthing guardó ambas versiones; revisa cuál conservar (no se resuelve solo).</p>
        <ul class="conf mono small">{#each ss.conflicts as c}<li>{c}</li>{/each}</ul>
        <div><button class="ghost" onclick={() => api.openFolder(inst.dataDir)}>Abrir carpeta</button></div>
      </div>
    {/if}

    {#if owner}
      <div class="card">
        <h3>Pasar a la nube</h3>
        <p class="dim">Con la nube del grupo el mundo siempre está disponible aunque nadie tenga el PC encendido, y solo uno puede hospedar a la vez.
          Tus amigos tendrán que volver a unirse con un código nuevo.</p>
        <div><button onclick={() => openDialog({ kind: "convert", id: inst.id })} disabled={running}>Pasar este grupo a la nube</button></div>
      </div>
    {/if}

    <div><button class="danger" onclick={leave} disabled={busy || running}>{owner ? "Dejar de compartir" : "Salir del grupo"}</button></div>
  {/if}
</div>
{/if}

<style>
  .wrap { padding: 16px 22px; display: grid; gap: 12px; overflow: auto; align-content: start; max-width: 760px; }
  .card { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 12px 14px; display: grid; gap: 8px; }
  .card.warn { border-color: color-mix(in srgb, var(--warn) 45%, var(--line)); }
  h3 { margin: 0; font-size: 13px; font-weight: 650; }
  p { margin: 0; }
  .peers { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .peers li { display: flex; align-items: center; gap: 8px; }
  .dot { width: 8px; height: 8px; border-radius: 99px; background: var(--off); flex: none; }
  .dot.on { background: var(--ok); }
  textarea { width: 100%; resize: none; background: #0f1215; border: 1px solid var(--line-2); border-radius: 6px; padding: 6px 9px; word-break: break-all; }
  .conf { margin: 0; padding-left: 18px; }
</style>
