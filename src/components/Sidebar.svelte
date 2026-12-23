<script lang="ts">
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import { app, select, openDialog, providerOf, run } from "../lib/store.svelte";
  import { updater, checkForUpdate } from "../lib/updater.svelte";
  import StatusDot from "./StatusDot.svelte";
  import RemotePanel from "./RemotePanel.svelte";

  let gearOpen = $state(false);
  let remoteOpen = $state(false);
  let autostart = $state(false);
  onMount(async () => { autostart = (await run(api.getAutostart)) ?? false; });
  async function toggleAutostart() {
    const want = !autostart;
    if ((await run(() => api.setAutostart(want))) !== undefined) autostart = want;
  }

  let menuId = $state<string | null>(null);
  let menuPos = $state({ x: 0, y: 0 });

  function openMenu(e: MouseEvent, id: string) {
    e.stopPropagation();
    e.preventDefault();
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menuPos = { x: Math.min(r.left, window.innerWidth - 170), y: r.bottom + 2 };
    menuId = id;
  }
  function act(kind: "clone" | "rename" | "delete" | "share") {
    if (menuId) openDialog({ kind, id: menuId });
    menuId = null;
  }
  const tag = (p: string) => (providerOf({ provider: p } as never)?.displayName ?? p);
  const initials = (n: string) => n.split(/\s+/).map((w) => w[0]).join("").slice(0, 2).toUpperCase();
</script>

<svelte:window onclick={() => { menuId = null; gearOpen = false; }} />

<aside>
  <div class="brand"><span class="mark">▣</span> ServerHub</div>
  <div class="list">
    {#each app.instances as s (s.id)}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <div class="item" class:sel={s.id === app.selectedId} onclick={() => select(s.id)}
        oncontextmenu={(e) => openMenu(e, s.id)}>
        <span class="ico" title={tag(s.provider)}>{initials(tag(s.provider))}</span>
        <span class="meta">
          <span class="name">{s.name}</span>
          <span class="sub mono">{s.ports[0] ? `:${s.ports[0]}` : "—"}{s.shared ? " · compartido" : ""}</span>
        </span>
        <StatusDot status={s.status} />
        <button class="ghost kebab" title="Más acciones" onclick={(e) => openMenu(e, s.id)}>⋮</button>
      </div>
    {/each}
  </div>
  <div class="foot">
    <div class="adds">
      <button class="add" onclick={() => openDialog({ kind: "new" })}>+ Nuevo servidor</button>
      <button class="add" onclick={() => openDialog({ kind: "import" })}>Importar mundo o servidor</button>
      <button class="add" onclick={() => openDialog({ kind: "join" })}>Unirse con código</button>
    </div>
    <button class="ghost gear" title="Ajustes generales" onclick={(e) => { e.stopPropagation(); gearOpen = !gearOpen; }}>⚙</button>
    {#if gearOpen}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <div class="gmenu" onclick={(e) => e.stopPropagation()}>
        <label class="opt">
          <input type="checkbox" checked={autostart} onchange={toggleAutostart} />
          <span>Iniciar con el sistema</span>
        </label>
        <span class="hint">Arranca minimizado en la bandeja.</span>
        <button onclick={() => { remoteOpen = true; gearOpen = false; }}>Control desde el celular…</button>
        <hr />
        <span class="hint">ServerHub {updater.version ? `v${updater.version}` : ""}</span>
        <button onclick={() => checkForUpdate(false)} disabled={updater.checking || updater.installing}>
          {updater.checking ? "Buscando…" : "Buscar actualizaciones de la app"}
        </button>
      </div>
    {/if}
  </div>
</aside>

{#if remoteOpen}<RemotePanel onclose={() => (remoteOpen = false)} />{/if}

{#if menuId}
  <div class="menu" style="left:{menuPos.x}px;top:{menuPos.y}px">
    <button class="ghost" onclick={() => act("clone")}>Clonar</button>
    {#if !app.instances.find((i) => i.id === menuId)?.shared}
      <button class="ghost" onclick={() => act("share")}>Compartir con amigos</button>
    {/if}
    <button class="ghost" onclick={() => act("rename")}>Renombrar</button>
    <button class="ghost danger" onclick={() => act("delete")}>Eliminar</button>
  </div>
{/if}

<style>
  aside { width: 248px; flex: none; background: var(--bg-side); border-right: 1px solid var(--line);
    display: flex; flex-direction: column; min-height: 0; }
  .brand { padding: 14px 16px 10px; font-weight: 700; letter-spacing: .06em; text-transform: uppercase; font-size: 11.5px; color: var(--dim); }
  .mark { color: var(--accent); margin-right: 4px; }
  .list { flex: 1; overflow-y: auto; padding: 4px 8px; display: grid; gap: 2px; align-content: start; }
  .item { display: flex; align-items: center; gap: 10px; padding: 8px 6px 8px 10px; border-radius: 7px; cursor: pointer;
    border: 1px solid transparent; }
  .item:hover { background: var(--panel); }
  .item.sel { background: var(--panel-2); border-color: var(--line-2); box-shadow: inset 2px 0 0 var(--accent); }
  .ico { width: 28px; height: 28px; border-radius: 6px; display: grid; place-items: center; flex: none;
    background: #1d232a; border: 1px solid var(--line-2); font: 700 10px var(--mono); color: var(--accent); }
  .meta { display: grid; min-width: 0; flex: 1; }
  .name { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-weight: 550; }
  .sub { font-size: 11px; color: var(--faint); }
  .kebab { padding: 0 6px; font-size: 16px; line-height: 1.4; visibility: hidden; }
  .item:hover .kebab, .item.sel .kebab { visibility: visible; }
  .foot { position: relative; display: flex; align-items: center; gap: 4px; padding-right: 8px; }
  .adds { flex: 1; display: grid; }
  .adds .add { margin: 8px 8px 0; }
  .adds .add:last-child { margin-bottom: 8px; }
  .gear { font-size: 16px; padding: 4px 8px; }
  .gmenu { position: absolute; bottom: 100%; left: 8px; right: 8px; margin-bottom: 4px; z-index: 60; display: grid; gap: 4px;
    background: var(--panel-2); border: 1px solid var(--line-2); border-radius: 8px; padding: 10px 12px; box-shadow: 0 12px 30px rgba(0,0,0,.5); }
  hr { border: 0; border-top: 1px solid var(--line-2); margin: 6px 0 2px; width: 100%; }
  .opt { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  .add { border-style: dashed; color: var(--dim); }
  .add:hover:not(:disabled) { color: var(--accent); border-color: var(--accent); background: transparent; }
  .menu { position: fixed; z-index: 60; background: var(--panel-2); border: 1px solid var(--line-2); border-radius: 8px;
    padding: 4px; display: grid; min-width: 150px; box-shadow: 0 12px 30px rgba(0,0,0,.5); }
  .menu button { text-align: left; }
</style>
