<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { api, events } from "../lib/api";
  import { run, isActive, isCloud, editing } from "../lib/store.svelte";
  import type { ConfigDoc, ConfigField, ConfigSection, FieldValue, InstanceInfo } from "../lib/types";
  import FieldRow from "./FieldRow.svelte";
  import LocalPane from "./LocalPane.svelte";
  import FilesTab from "./FilesTab.svelte";

  let { inst, docId, local = false }: { inst: InstanceInfo; docId: "server" | "world"; local?: boolean } = $props();

  const locked = $derived(isActive(inst.status));
  const cloud = $derived(isCloud(inst));

  let doc = $state<ConfigDoc | null>(null);
  let loading = $state(true);
  let pending = $state<Record<string, FieldValue>>({});
  let q = $state("");
  let onlyChanged = $state(false);
  let selId = $state<string | null>(null);
  let textMode = $state(false);
  let saving = $state(false);
  let pane = $state<LocalPane>();
  let localCount = $state(0);
  let listEl = $state<HTMLDivElement>();

  const PC = "__pc";
  const ALL = "*";

  async function load() {
    const docs = await run(() => api.getConfigSchema(inst.id));
    loading = false;
    doc = docs?.find((d) => d.id === docId) ?? null;
  }
  onMount(() => {
    load();
    // Tras descargar una versión nueva de la nube, los valores cambian: se vuelve a leer.
    const un = events.onCloudPulled((e) => { if (e.id === inst.id && !editing.dirty) load(); });
    return () => { un.then((f) => f()); };
  });

  const sections = $derived(doc?.sections ?? []);
  const same = (a: FieldValue | null, b: FieldValue | null) =>
    a === b || (typeof a === "number" && typeof b === "number" && Math.abs(a - b) < 1e-9);
  const val = (f: ConfigField): FieldValue => (f.path in pending ? pending[f.path] : f.value);
  const differs = (f: ConfigField) => f.default !== null && !same(val(f), f.default);

  const hay = $derived.by(() => {
    const m = new Map<string, string>();
    for (const s of sections) for (const f of s.fields) m.set(f.path, `${f.label}\n${f.path}\n${f.description}`.toLowerCase());
    return m;
  });
  const needle = $derived(q.trim().toLowerCase());
  const filtering = $derived(needle !== "" || onlyChanged);
  const matches = (f: ConfigField) =>
    (!needle || hay.get(f.path)?.includes(needle)) && (!onlyChanged || differs(f) || f.path in pending);

  $effect(() => {
    const on = filtering;
    untrack(() => {
      if (on) selId = ALL;
      else if (selId === ALL) selId = sections[0]?.id ?? (local ? PC : null);
    });
  });

  const effSel = $derived.by(() => {
    if (selId === ALL && filtering) return ALL;
    if (selId === PC && local && !filtering) return PC;
    if (selId && selId !== ALL && selId !== PC && sections.some((s) => s.id === selId)) return selId;
    return sections[0]?.id ?? (local ? PC : ALL);
  });

  const view = $derived.by((): { s: ConfigSection; fields: ConfigField[] }[] => {
    if (effSel === PC) return [];
    const src = effSel === ALL ? sections : sections.filter((s) => s.id === effSel);
    return src.map((s) => ({ s, fields: filtering ? s.fields.filter(matches) : s.fields })).filter((x) => x.fields.length);
  });

  const secCount = (s: ConfigSection) => (filtering ? s.fields.filter(matches).length : s.fields.filter(differs).length);
  const secPending = (s: ConfigSection) => s.fields.some((f) => f.path in pending);
  const listSections = $derived(filtering ? sections.filter((s) => s.fields.some(matches)) : sections);
  const totalMatches = $derived(filtering ? sections.reduce((n, s) => n + s.fields.filter(matches).length, 0) : 0);

  function validate(f: ConfigField, v: FieldValue): string | null {
    const k = f.kind;
    if ((k.type === "int" || k.type === "float") && typeof v === "number") {
      if (!Number.isFinite(v)) return "Número no válido";
      if (k.min !== null && v < k.min - 1e-9) return k.max !== null ? `Entre ${k.min} y ${k.max}` : `Mínimo ${k.min}`;
      if (k.max !== null && v > k.max + 1e-9) return k.min !== null ? `Entre ${k.min} y ${k.max}` : `Máximo ${k.max}`;
    }
    return null;
  }
  const byPath = $derived.by(() => {
    const m = new Map<string, ConfigField>();
    for (const s of sections) for (const f of s.fields) m.set(f.path, f);
    return m;
  });
  const errors = $derived.by(() => {
    const e: Record<string, string> = {};
    for (const [p, v] of Object.entries(pending)) {
      const f = byPath.get(p);
      const m = f ? validate(f, v) : null;
      if (m) e[p] = m;
    }
    return e;
  });

  function set(f: ConfigField, v: FieldValue) {
    if (same(v, f.value)) delete pending[f.path];
    else pending[f.path] = v;
  }

  const count = $derived(Object.keys(pending).length + localCount);
  const hasErrors = $derived(Object.keys(errors).length > 0);
  $effect(() => {
    editing.dirty = count > 0;
    return () => { editing.dirty = false; };
  });

  function discard() {
    pending = {};
    pane?.revert();
  }
  async function save() {
    saving = true;
    let ok = true;
    if (local && localCount > 0) ok = (await pane?.save()) ?? false;
    if (ok && Object.keys(pending).length) {
      const r = await run(() => api.saveConfigChanges(inst.id, docId, { ...pending }),
        cloud ? "Guardado y subido a la nube" : "Guardado (copia anterior en .bak)");
      ok = r !== undefined;
      if (ok) pending = {};
      await load();
    }
    saving = false;
  }

  function openText() {
    if (count > 0 && !confirm("Los cambios sin guardar de este editor se perderán. ¿Continuar?")) return;
    discard();
    editing.dirty = false;
    textMode = true;
  }
  async function backFromText() {
    textMode = false;
    loading = true;
    await load();
  }
  $effect(() => { void effSel; listEl?.scrollTo({ top: 0 }); });
</script>

{#if textMode}
  <FilesTab {inst} fileId={doc?.fileId ?? null} onback={backFromText} />
{:else}
  <div class="ed">
    <div class="tools">
      <input class="search" type="text" placeholder="Buscar ajuste…" bind:value={q} />
      <label class="chk" title="Mostrar solo lo que no está en su valor por defecto"><input type="checkbox" bind:checked={onlyChanged} /> Solo cambiados</label>
      <span class="grow"></span>
      <button class="ghost small" onclick={openText}>Editar como texto</button>
    </div>
    {#if locked}<div class="notice lock">El servidor está activo: los ajustes son de solo lectura. Detenlo para editarlos; se aplican al siguiente arranque.</div>{/if}

    <div class="main">
      <aside>
        {#if local && !filtering}
          <button class="cat" class:on={effSel === PC} onclick={() => (selId = PC)}>
            <span class="n">Esta PC</span>
            {#if localCount}<span class="dot"></span>{/if}
          </button>
        {/if}
        {#if filtering}
          <button class="cat" class:on={effSel === ALL} onclick={() => (selId = ALL)}>
            <span class="n">Todas</span><span class="cnt">{totalMatches}</span>
          </button>
        {/if}
        {#each listSections as s (s.id)}
          {@const c = secCount(s)}
          <button class="cat" class:on={effSel === s.id} onclick={() => (selId = s.id)}>
            <span class="n">{s.label}</span>
            {#if secPending(s)}<span class="dot"></span>{/if}
            {#if c}<span class="cnt" class:mod={!filtering}>{c}</span>{/if}
          </button>
        {/each}
      </aside>

      <div class="list" bind:this={listEl}>
        {#if local}
          <div class="pc" hidden={effSel !== PC}>
            <LocalPane {inst} {locked} bind:this={pane} bind:count={localCount} />
          </div>
        {/if}
        {#if effSel !== PC}
          {#if loading}
            <div class="empty">Cargando…</div>
          {:else if doc?.error}
            <div class="notice">{doc.error}</div>
          {:else if !view.length}
            <div class="empty">{filtering ? "Nada coincide con la búsqueda." : "Sin ajustes."}</div>
          {/if}
          {#each view as { s, fields } (s.id)}
            {#if effSel === ALL}<h3>{s.label}</h3>{/if}
            {#each fields as f (f.path)}
              <FieldRow {f} value={val(f)} {locked} edited={f.path in pending} error={errors[f.path] ?? null}
                onchange={(v) => set(f, v)} />
            {/each}
          {/each}
        {/if}
      </div>
    </div>

    {#if count > 0}
      <div class="pending">
        <span>{count} {count === 1 ? "cambio" : "cambios"}{hasErrors ? " · hay valores fuera de rango" : ""}</span>
        <span class="grow"></span>
        {#if saving && cloud}<span class="dim small">Sincronizando con la nube…</span>{/if}
        <button onclick={discard} disabled={saving}>Descartar</button>
        <button class="primary" onclick={save} disabled={saving || locked || hasErrors}>{saving ? "Guardando…" : "Guardar"}</button>
      </div>
    {/if}
  </div>
{/if}

<style>
  .ed { flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .tools { display: flex; align-items: center; gap: 12px; padding: 10px 22px 8px; }
  .search { max-width: 280px; }
  .chk { display: inline-flex; align-items: center; gap: 6px; color: var(--dim); cursor: pointer; white-space: nowrap; }
  .chk input { accent-color: var(--accent); }
  .lock { margin: 0 22px 8px; }
  .main { flex: 1; min-height: 0; display: flex; border-top: 1px solid var(--line); }
  aside { width: 210px; flex: none; overflow-y: auto; padding: 8px 6px; border-right: 1px solid var(--line); display: flex; flex-direction: column; gap: 1px; }
  .cat { display: flex; align-items: center; gap: 6px; text-align: left; background: transparent; border: 0; border-radius: 6px; padding: 5px 10px; color: var(--dim); }
  .cat:hover:not(:disabled) { background: var(--panel); border: 0; color: var(--text); }
  .cat.on { background: var(--panel-2); color: var(--text); }
  .n { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .cnt { font-size: 11px; color: var(--faint); background: #0f1215; border-radius: 99px; padding: 0 7px; }
  .cnt.mod { color: var(--accent); }
  .dot { width: 6px; height: 6px; border-radius: 50%; background: var(--accent); flex: none; }
  .list { flex: 1; min-width: 0; overflow-y: auto; padding: 8px 22px 16px 14px; }
  .list h3 { margin: 14px 0 2px; font-size: 11px; text-transform: uppercase; letter-spacing: .08em; color: var(--faint); font-weight: 650; }
  .empty { color: var(--faint); padding: 24px 8px; text-align: center; }
  .pc[hidden] { display: none; }
  .pending { flex: none; display: flex; align-items: center; gap: 8px; padding: 10px 22px; border-top: 1px solid var(--line-2);
    background: var(--panel); box-shadow: 0 -8px 20px rgba(0,0,0,.25); }
</style>
