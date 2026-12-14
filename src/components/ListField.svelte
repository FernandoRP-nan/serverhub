<script lang="ts">
  let { value, separator, disabled, onchange }: {
    value: string; separator: string; disabled: boolean; onchange: (v: string) => void;
  } = $props();

  const core = $derived(separator.trim());
  const items = $derived(value.split(core).map((s) => s.trim()).filter(Boolean));
  let draft = $state("");
  let dragFrom = $state<number | null>(null);
  let dragOver = $state<number | null>(null);

  const emit = (arr: string[]) => onchange(arr.join(separator));
  // «Muldraugh, KY» lleva coma: en listas con «;» solo se separa por «;» y saltos de línea.
  const splitter = $derived(core === ";" ? /[;\n]+/ : /[,;\n]+/);
  function add(text: string) {
    const parts = text.split(splitter).map((s) => s.trim()).filter(Boolean);
    if (parts.length) emit([...items, ...parts]);
    draft = "";
  }
  function key(e: KeyboardEvent) {
    if (e.key === "Enter" || (e.key === core && core !== ",") || (e.key === "," && core === ",")) {
      e.preventDefault();
      add(draft);
    } else if (e.key === "Backspace" && !draft && items.length) {
      emit(items.slice(0, -1));
    }
  }
  function paste(e: ClipboardEvent) {
    const t = e.clipboardData?.getData("text") ?? "";
    if (splitter.test(t)) { e.preventDefault(); add(draft + t); }
  }
  const remove = (i: number) => emit(items.filter((_, k) => k !== i));
  function move(i: number, d: number) {
    const j = i + d;
    if (j < 0 || j >= items.length) return;
    const a = [...items];
    [a[i], a[j]] = [a[j], a[i]];
    emit(a);
  }
  function drop(to: number) {
    if (dragFrom === null || dragFrom === to) { dragFrom = dragOver = null; return; }
    const a = [...items];
    const [x] = a.splice(dragFrom, 1);
    a.splice(to, 0, x);
    dragFrom = dragOver = null;
    emit(a);
  }
</script>

<div class="list" class:disabled>
  {#each items as it, i (i + it)}
    <span class="chip" class:over={dragOver === i && dragFrom !== i} draggable={!disabled} role="listitem"
      ondragstart={() => (dragFrom = i)} ondragover={(e) => { e.preventDefault(); dragOver = i; }}
      ondrop={() => drop(i)} ondragend={() => (dragFrom = dragOver = null)}>
      <span class="t" title={it}>{it}</span>
      {#if !disabled}
        <button type="button" class="m" title="Mover antes" disabled={i === 0} onclick={() => move(i, -1)}>‹</button>
        <button type="button" class="m" title="Mover después" disabled={i === items.length - 1} onclick={() => move(i, 1)}>›</button>
        <button type="button" class="m x" title="Quitar" onclick={() => remove(i)}>×</button>
      {/if}
    </span>
  {/each}
  {#if !disabled}
    <input type="text" class="add" placeholder={items.length ? "Añadir…" : "Añadir (puedes pegar varios)"} bind:value={draft}
      onkeydown={key} onpaste={paste} onblur={() => draft.trim() && add(draft)} />
  {/if}
</div>

<style>
  .list { display: flex; flex-wrap: wrap; gap: 4px; max-height: 150px; overflow-y: auto; padding: 4px; background: #0f1215;
    border: 1px solid var(--line-2); border-radius: 6px; }
  .list:focus-within { border-color: var(--accent); }
  .chip { display: inline-flex; align-items: center; background: var(--panel-2); border: 1px solid var(--line-2); border-radius: 5px;
    padding: 0 2px 0 7px; max-width: 100%; font-size: 12px; cursor: grab; }
  .chip.over { border-color: var(--accent); }
  .t { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 240px; }
  .m { background: transparent; border: 0; padding: 0 3px; color: var(--faint); line-height: 1.6; border-radius: 3px; }
  .m:hover:not(:disabled) { background: var(--line-2); color: var(--text); }
  .m.x:hover:not(:disabled) { color: var(--bad); }
  .add { flex: 1; min-width: 110px; border: 0; background: transparent; padding: 2px 4px; }
  .add:focus { border: 0; }
</style>
