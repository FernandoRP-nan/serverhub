<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { api } from "../lib/api";
  import { run, isActive } from "../lib/store.svelte";
  import type { InstanceInfo, ModItem, ModsView } from "../lib/types";

  let { inst }: { inst: InstanceInfo } = $props();
  let view = $state<ModsView | null>(null);
  let url = $state("");
  let busy = $state(false);
  let drop = $state(false);
  let ids = $state<Record<string, string>>({});
  let filter = $state("");
  const locked = $derived(isActive(inst.status));
  const shown = $derived(
    view ? view.items.filter((m) => m.name.toLowerCase().includes(filter.trim().toLowerCase())) : [],
  );
  const enabledCount = $derived(view ? view.items.filter((m) => m.enabled).length : 0);

  async function load() {
    const v = await run(() => api.listMods(inst.id));
    if (v) view = v;
  }
  onMount(() => {
    load();
    let off: (() => void) | undefined;
    let dead = false;
    // Arrastrar archivos desde el explorador a la ventana.
    getCurrentWebview()
      .onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === "enter" || p.type === "over") drop = view?.kind === "files" && !locked;
        else if (p.type === "leave") drop = false;
        else if (p.type === "drop") { drop = false; if (view?.kind === "files" && !locked) addFiles(p.paths); }
      })
      .then((u) => (dead ? u() : (off = u)))
      .catch(() => {});
    return () => { dead = true; off?.(); };
  });
  // Al detener el servidor, vuelve a leer la lista.
  $effect(() => { inst.status; load(); });

  async function act<T>(fn: () => Promise<T>, ok?: string) {
    busy = true;
    const r = await run(fn, ok);
    busy = false;
    await load();
    return r;
  }
  const addFiles = (paths: string[]) => act(() => api.addModFiles(inst.id, paths), "Añadido");
  async function addUrl() {
    const u = url.trim();
    if (!u) return;
    const r = await act(() => api.addModUrl(inst.id, u));
    if (r !== undefined) { url = ""; }
  }
  const toggle = (m: ModItem) => act(() => api.setModEnabled(inst.id, m.key, !m.enabled));
  async function remove(m: ModItem) {
    if (!confirm(`¿Quitar «${m.name}»? Se borra el archivo del servidor.`)) return;
    await act(() => api.removeMod(inst.id, m.key, m.group), "Quitado");
  }
  const removeId = (m: ModItem) => act(() => api.removeMod(inst.id, m.key, m.group), "Quitado");
  async function addId(g: string) {
    const v = (ids[g] ?? "").trim();
    if (!v) return;
    const r = await act(() => api.addModId(inst.id, g, v));
    if (r !== undefined || !view) ids[g] = "";
  }
  const size = (n: number) => (n >= 1048576 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);
</script>

<div class="pane" class:drop>
  {#if !view}
    <div class="empty">Cargando…</div>
  {:else if view.kind === "none"}
    <div class="empty">{view.note}</div>
  {:else}
    {#if locked}<div class="notice">El servidor está activo: detenlo para cambiar los mods.</div>{/if}

    {#if view.kind === "files"}
      <div class="bar">
        <b>{view.items.length} {view.ext === "jar" ? "plugin(s)" : "mod(s)"}</b>
        <span class="dim small">{enabledCount} activo(s)</span>
        <span class="grow"></span>
        {#if view.items.length > 6}<input type="text" placeholder="Buscar…" bind:value={filter} style="width:160px" />{/if}
        {#if view.folder}<button class="ghost" onclick={() => run(() => api.openFolder(view!.folder!))}>Abrir carpeta</button>{/if}
      </div>
      <div class="add">
        <input type="text" placeholder="https://… dirección de descarga de un archivo .{view.ext}" bind:value={url} disabled={locked || busy}
          onkeydown={(e) => e.key === "Enter" && addUrl()} />
        <button class="primary" onclick={addUrl} disabled={locked || busy || !url.trim()}>{busy ? "Descargando…" : "Descargar y añadir"}</button>
      </div>
      <p class="hint">También puedes arrastrar archivos .{view.ext} a esta ventana.</p>
      <div class="list">
        {#each shown as m (m.key)}
          <div class="item" class:off={!m.enabled}>
            <label class="sw" title={m.enabled ? "Desactivar" : "Activar"}>
              <input type="checkbox" checked={m.enabled} disabled={locked || busy} onchange={() => toggle(m)} />
            </label>
            <div class="nm"><span class="n">{m.name}</span>
              <span class="dim small">{m.enabled ? "" : "desactivado · "}{size(m.size)}{m.locked ? " · lo instala ServerHub" : ""}</span></div>
            <button class="ghost bad" onclick={() => remove(m)} disabled={locked || busy || m.locked}>Quitar</button>
          </div>
        {:else}
          <div class="empty">{view.items.length ? "Nada coincide con la búsqueda." : "Todavía no hay nada. Descarga uno o arrastra archivos aquí."}</div>
        {/each}
      </div>
    {:else}
      {#each view.groups as g (g.id)}
        {@const list = view.items.filter((m) => m.group === g.id)}
        <section>
          <div class="bar"><b>{g.label}</b><span class="dim small">{list.length}</span></div>
          <p class="hint">{g.hint}</p>
          <div class="add">
            <input type="text" placeholder={g.placeholder} bind:value={ids[g.id]} disabled={locked || busy}
              onkeydown={(e) => e.key === "Enter" && addId(g.id)} />
            <button class="primary" onclick={() => addId(g.id)} disabled={locked || busy || !(ids[g.id] ?? "").trim()}>Añadir</button>
          </div>
          <div class="list">
            {#each list as m (m.key)}
              <div class="item">
                <div class="nm"><span class="n mono">{m.name}</span></div>
                <button class="ghost bad" onclick={() => removeId(m)} disabled={locked || busy}>Quitar</button>
              </div>
            {:else}
              <div class="empty">Ninguno.</div>
            {/each}
          </div>
        </section>
      {/each}
    {/if}

    <p class="hint">{view.note}{inst.shared ? " En un servidor compartido, quien lo aloje necesita tener los mismos mods." : ""}</p>
  {/if}
  {#if drop}<div class="dz">Suelta los archivos para añadirlos</div>{/if}
</div>

<style>
  .pane { position: relative; flex: 1; min-height: 0; overflow: auto; padding: 14px 22px 20px; display: flex; flex-direction: column; gap: 10px; }
  .bar { display: flex; align-items: center; gap: 10px; }
  .grow { flex: 1; }
  .add { display: flex; gap: 8px; } .add input { flex: 1; }
  .list { display: flex; flex-direction: column; gap: 6px; }
  .item { display: flex; align-items: center; gap: 12px; background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 8px 14px; }
  .item.off .n { color: var(--faint); text-decoration: line-through; }
  .nm { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
  .n { font-weight: 550; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .small { font-size: 11.5px; } .dim { color: var(--faint); }
  .hint { margin: 0; color: var(--faint); font-size: 11.5px; }
  .empty { color: var(--faint); padding: 8px 0; }
  .bad { color: var(--bad); }
  .notice { border: 1px solid var(--warn); background: color-mix(in srgb, var(--warn) 10%, var(--panel)); border-radius: 8px; padding: 8px 12px; }
  .pane.drop { outline: 2px dashed var(--accent); outline-offset: -8px; }
  .dz { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; font-size: 16px; font-weight: 600;
    background: color-mix(in srgb, var(--accent) 12%, transparent); pointer-events: none; }
  section { display: flex; flex-direction: column; gap: 8px; margin-bottom: 8px; }
</style>
