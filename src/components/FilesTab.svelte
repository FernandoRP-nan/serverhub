<script lang="ts">
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import { run, isActive, editing } from "../lib/store.svelte";
  import type { ConfigFile, InstanceInfo } from "../lib/types";

  let { inst, fileId = null, onback }: { inst: InstanceInfo; fileId?: string | null; onback?: () => void } = $props();
  let files = $state<ConfigFile[]>([]);
  let cur = $state<string | null>(null);
  let text = $state("");
  let saved = $state("");
  let gutter: HTMLDivElement;
  let saving = $state(false);
  const locked = $derived(isActive(inst.status));
  const dirty = $derived(text !== saved);
  const count = $derived(Math.max(1, text.split("\n").length));
  const current = $derived(files.find((f) => f.id === cur) ?? null);

  async function open(id: string) {
    if (dirty && !confirm("Hay cambios sin guardar. ¿Descartarlos?")) return;
    const t = await run(() => api.readConfigFile(inst.id, id));
    if (t === undefined) return;
    cur = id; text = t; saved = t;
  }
  onMount(async () => {
    const l = await run(() => api.listConfigFiles(inst.id));
    if (l) { files = l; const first = l.find((f) => f.id === fileId) ?? l[0]; if (first) open(first.id); }
  });
  $effect(() => {
    editing.dirty = dirty;
    return () => { editing.dirty = false; };
  });
  function back() {
    if (dirty && !confirm("Hay cambios sin guardar. ¿Descartarlos?")) return;
    editing.dirty = false;
    onback?.();
  }
  async function save() {
    if (!cur) return;
    saving = true;
    const ok = await run(() => api.writeConfigFile(inst.id, cur!, text), "Guardado (copia anterior en .bak)");
    saving = false;
    if (ok !== undefined) saved = text;
  }
  const revert = () => { text = saved; };
  function tab(e: KeyboardEvent) {
    if (e.key === "Tab") {
      e.preventDefault();
      const t = e.currentTarget as HTMLTextAreaElement;
      const s = t.selectionStart;
      text = text.slice(0, s) + "  " + text.slice(t.selectionEnd);
      queueMicrotask(() => (t.selectionStart = t.selectionEnd = s + 2));
    } else if ((e.ctrlKey || e.metaKey) && e.key === "s") {
      e.preventDefault();
      if (dirty && !locked) save();
    }
  }
</script>

<div class="wrap">
  <div class="bar">
    {#if onback}<button class="ghost" onclick={back}>← Editor visual</button>{/if}
    <select class="sel" value={cur} onchange={(e) => open(e.currentTarget.value)}>
      {#each files as f}<option value={f.id}>{f.label}</option>{/each}
    </select>
    {#if current}<span class="mono dim small path" title={current.path}>{current.path}</span>{/if}
    <span class="grow"></span>
    {#if dirty}<span class="small" style="color:var(--warn)">● sin guardar</span>{/if}
    <button onclick={revert} disabled={!dirty}>Revertir</button>
    <button class="primary" onclick={save} disabled={!dirty || locked || saving}>Guardar</button>
  </div>
  {#if locked}<div class="notice">El servidor está activo: el archivo es de solo lectura.</div>{/if}
  <div class="ed">
    <div class="gutter mono" bind:this={gutter}>{#each { length: count } as _, i}<div>{i + 1}</div>{/each}</div>
    <textarea class="mono" spellcheck="false" wrap="off" readonly={locked} bind:value={text}
      onscroll={(e) => (gutter.scrollTop = e.currentTarget.scrollTop)} onkeydown={tab}></textarea>
  </div>
</div>

<style>
  .wrap { flex: 1; min-height: 0; display: flex; flex-direction: column; padding: 12px 22px 16px; gap: 8px; }
  .bar { display: flex; gap: 8px; align-items: center; }
  .sel { width: auto; min-width: 200px; }
  .path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
  .ed { flex: 1; min-height: 0; display: flex; border: 1px solid var(--line); border-radius: 8px; background: #090b0d; overflow: hidden; }
  .ed:focus-within { border-color: var(--accent); }
  .gutter { overflow: hidden; padding: 8px 8px 8px 12px; text-align: right; color: var(--faint); font-size: 12px; line-height: 18px;
    background: #0c0f12; border-right: 1px solid var(--line); user-select: none; min-width: 48px; }
  textarea { flex: 1; border: 0; border-radius: 0; background: transparent; resize: none; padding: 8px 12px; font-size: 12px;
    line-height: 18px; white-space: pre; overflow: auto; tab-size: 2; }
  textarea:focus { border: 0; }
</style>
