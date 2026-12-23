<script lang="ts">
  import { playersApi } from "../lib/playersApi";
  import { run } from "../lib/store.svelte";
  import type { InstanceInfo } from "../lib/types";
  import type { PlayerAction, PlayersView } from "../lib/playersTypes";

  let { inst }: { inst: InstanceInfo } = $props();
  let view = $state<PlayersView | null>(null);
  let busy = $state(false);
  let who = $state("");
  let reason = $state("");

  const down = $derived(!view?.running);
  const ops = $derived(new Set((view?.lists.ops ?? []).map((n) => n.toLowerCase())));
  const white = $derived(new Set((view?.lists.whitelist ?? []).map((n) => n.toLowerCase())));
  const name = $derived(who.trim());

  async function load() {
    const v = await run(() => playersApi.getPlayers(inst.id));
    if (v) view = v;
  }
  /** Pide la lista al servidor y la vuelve a leer cuando ya contestó. */
  async function refresh() {
    await run(() => playersApi.refreshPlayers(inst.id));
    await new Promise((r) => setTimeout(r, 900));
    await load();
  }

  $effect(() => {
    void inst.id; void inst.status;
    load();
    if (inst.status === "running") refresh();
    const t = setInterval(() => (inst.status === "running" ? refresh() : load()), 10000);
    return () => clearInterval(t);
  });

  async function act(action: PlayerAction, n: string, ask?: string, why?: string) {
    if (ask && !confirm(ask)) return;
    busy = true;
    const msg = await run(() => playersApi.playerAction(inst.id, action, n, why));
    busy = false;
    if (msg) {
      // El servidor tarda un momento en escribir sus listas.
      await new Promise((r) => setTimeout(r, 800));
      await load();
      if (action === "kick" || action === "ban") reason = "";
    }
    return msg;
  }
  const kick = (n: string) => act("kick", n, undefined, reason);
  const ban = (n: string) => act("ban", n, `¿Bloquear a ${n}? No podrá volver a entrar hasta que lo desbloquees.`, reason);
  const toggleOp = (n: string) =>
    ops.has(n.toLowerCase())
      ? act("deop", n)
      : act("op", n, `¿Dar permisos de administrador a ${n}? Podrá usar comandos en el servidor.`);
  const addWhite = (n: string) => act("wl_add", n);
  const addByName = async (a: PlayerAction) => {
    if (!name) return;
    const m = await act(a, name, a === "op" ? `¿Dar permisos de administrador a ${name}?` : a === "ban" ? `¿Bloquear a ${name}?` : undefined, reason);
    if (m) who = "";
  };
</script>

<div class="pane">
  {#if !view}
    <div class="empty">Cargando…</div>
  {:else if !view.caps.kick && !view.caps.whitelist}
    <div class="empty">{view.note}</div>
  {:else}
    {#if down}<div class="notice">El servidor está apagado: enciéndelo para expulsar, bloquear o cambiar permisos.{view.game === "terraria" ? " Los bloqueos sí se pueden quitar ahora." : " Las listas de abajo son las guardadas."}</div>{/if}

    <section>
      <div class="bar">
        <b>Conectados ahora</b><span class="dim small">{down ? "" : view.online.length}</span>
        <span class="grow"></span>
        {#if view.caps.kick || view.caps.ban}
          <input type="text" placeholder="Motivo (opcional)" bind:value={reason} maxlength="120" style="width:200px" disabled={down} />
        {/if}
        <button class="ghost" onclick={refresh} disabled={down}>Actualizar</button>
      </div>
      <div class="list">
        {#each view.online as n (n)}
          <div class="item">
            <div class="nm"><span class="n">{n}</span>
              <span class="dim small">{ops.has(n.toLowerCase()) ? "administrador" : ""}{view.caps.whitelist && view.lists.whitelist && white.has(n.toLowerCase()) ? " · en la lista blanca" : ""}</span></div>
            {#if view.caps.kick}<button onclick={() => kick(n)} disabled={busy}>Expulsar</button>{/if}
            {#if view.caps.ban}<button class="bad" onclick={() => ban(n)} disabled={busy}>Bloquear</button>{/if}
            {#if view.caps.op}<button onclick={() => toggleOp(n)} disabled={busy}>{ops.has(n.toLowerCase()) ? "Quitar admin" : "Hacer admin"}</button>{/if}
            {#if view.caps.whitelist && !(view.lists.whitelist && white.has(n.toLowerCase()))}<button onclick={() => addWhite(n)} disabled={busy}>A la lista blanca</button>{/if}
          </div>
        {:else}
          <div class="empty">{down ? "—" : "No hay nadie conectado."}</div>
        {/each}
      </div>
    </section>

    <section>
      <div class="bar"><b>Por nombre</b><span class="dim small">para quien no está conectado</span></div>
      <div class="add">
        <input type="text" placeholder="Nombre del jugador" bind:value={who} maxlength="48" disabled={busy}
          onkeydown={(e) => e.key === "Enter" && view?.caps.whitelist && addByName("wl_add")} />
        {#if view.caps.whitelist}<button class="primary" onclick={() => addByName("wl_add")} disabled={busy || down || !name}>Añadir a la lista blanca</button>{/if}
        {#if view.caps.op}<button onclick={() => addByName("op")} disabled={busy || down || !name}>Hacer admin</button>{/if}
        {#if view.caps.ban}<button class="bad" onclick={() => addByName("ban")} disabled={busy || down || !name}>Bloquear</button>{/if}
      </div>
    </section>

    {#if view.caps.whitelist}
      <section>
        <div class="bar">
          <b>Lista blanca</b><span class="dim small">{view.lists.whitelist ? view.lists.whitelist.length : ""}</span>
          <span class="grow"></span>
          {#if view.caps.whitelistToggle}
            <button class="ghost" onclick={() => act("wl_on", "")} disabled={busy || down}>Activar</button>
            <button class="ghost" onclick={() => act("wl_off", "")} disabled={busy || down}>Desactivar</button>
          {/if}
        </div>
        {#if view.lists.whitelist}
          <div class="list">
            {#each view.lists.whitelist as n (n)}
              <div class="item"><div class="nm"><span class="n">{n}</span></div>
                <button class="ghost bad" onclick={() => act("wl_remove", n)} disabled={busy || down}>Quitar</button></div>
            {:else}<div class="empty">Vacía.</div>{/each}
          </div>
        {/if}
      </section>
    {/if}

    {#if view.caps.op && view.lists.ops}
      <section>
        <div class="bar"><b>Administradores</b><span class="dim small">{view.lists.ops.length}</span></div>
        <div class="list">
          {#each view.lists.ops as n (n)}
            <div class="item"><div class="nm"><span class="n">{n}</span></div>
              <button class="ghost bad" onclick={() => act("deop", n)} disabled={busy || down}>Quitar admin</button></div>
          {:else}<div class="empty">Ninguno.</div>{/each}
        </div>
      </section>
    {/if}

    {#if view.caps.ban && view.lists.banned}
      <section>
        <div class="bar"><b>Bloqueados</b><span class="dim small">{view.lists.banned.length}</span></div>
        <div class="list">
          {#each view.lists.banned as n (n)}
            <div class="item"><div class="nm"><span class="n">{n}</span></div>
              <button class="ghost" onclick={() => act("unban", n)} disabled={busy || (down ? view.game !== "terraria" : view.game === "terraria")}>Desbloquear</button></div>
          {:else}<div class="empty">Nadie está bloqueado.</div>{/each}
        </div>
      </section>
    {:else if view.caps.unban && view.game === "zomboid"}
      <section>
        <div class="bar"><b>Desbloquear</b></div>
        <div class="add">
          <input type="text" placeholder="Nombre del jugador" bind:value={who} maxlength="48" disabled={busy} />
          <button onclick={() => addByName("unban")} disabled={busy || down || !name}>Desbloquear</button>
        </div>
      </section>
    {/if}

    <p class="hint">{view.note}</p>
  {/if}
</div>

<style>
  .pane { flex: 1; min-height: 0; overflow: auto; padding: 14px 22px 20px; display: flex; flex-direction: column; gap: 10px; }
  section { display: flex; flex-direction: column; gap: 8px; margin-bottom: 6px; }
  .bar { display: flex; align-items: center; gap: 10px; }
  .grow { flex: 1; }
  .add { display: flex; gap: 8px; flex-wrap: wrap; } .add input { flex: 1; min-width: 180px; }
  .list { display: flex; flex-direction: column; gap: 6px; }
  .item { display: flex; align-items: center; gap: 8px; background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 8px 14px; }
  .nm { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
  .n { font-weight: 550; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .small { font-size: 11.5px; } .dim { color: var(--faint); }
  .hint { margin: 0; color: var(--faint); font-size: 11.5px; }
  .empty { color: var(--faint); padding: 8px 0; }
  .bad { color: var(--bad); }
  .notice { border: 1px solid var(--warn); background: color-mix(in srgb, var(--warn) 10%, var(--panel)); border-radius: 8px; padding: 8px 12px; }
</style>
