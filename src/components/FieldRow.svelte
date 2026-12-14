<script lang="ts">
  import type { ConfigField, FieldValue } from "../lib/types";
  import NumField from "./NumField.svelte";
  import ListField from "./ListField.svelte";

  let { f, value, locked, edited, error, onchange }: {
    f: ConfigField; value: FieldValue; locked: boolean; edited: boolean; error: string | null;
    onchange: (v: FieldValue) => void;
  } = $props();

  let info = $state(false);
  let show = $state(false);

  const k = $derived(f.kind);
  const same = (a: FieldValue | null, b: FieldValue | null) =>
    a === b || (typeof a === "number" && typeof b === "number" && Math.abs(a - b) < 1e-9);
  const modified = $derived(f.default !== null && !same(value, f.default));
  const defLabel = $derived.by(() => {
    if (f.default === null) return "";
    if (k.type === "enum") return k.options.find((o) => o.value === f.default)?.label ?? String(f.default);
    if (k.type === "bool") return f.default ? "activado" : "desactivado";
    return String(f.default);
  });
  const segmented = $derived(k.type === "enum" && k.options.length <= 4 && k.options.reduce((n, o) => n + o.label.length, 0) <= 44);
  const stacked = $derived(k.type === "list");
  const num = (v: FieldValue) => (typeof v === "number" ? v : Number(v));
</script>

<div class="row" class:edited class:stacked class:err={!!error}>
  <div class="top">
    <div class="l">
      <span class="name">{f.label}</span>
      <button type="button" class="i" class:on={info} title="Información" onclick={() => (info = !info)}>i</button>
      {#if modified}
        <button type="button" class="rs" title="Restablecer a «{defLabel}»" disabled={locked} onclick={() => onchange(f.default as FieldValue)}>↺</button>
      {/if}
    </div>
    {#if !stacked}
      <div class="c">
        {#if k.type === "bool"}
          <label class="sw"><input type="checkbox" disabled={locked} checked={value === true} onchange={(e) => onchange(e.currentTarget.checked)} /><i></i></label>
        {:else if k.type === "int" || k.type === "float"}
          <NumField value={num(value)} min={k.min} max={k.max} step={k.step} int={k.type === "int"} disabled={locked} invalid={!!error}
            onchange={(v) => onchange(v)} />
        {:else if k.type === "enum"}
          {#if segmented}
            <div class="seg">
              {#each k.options as o}
                <button type="button" class:on={value === o.value} disabled={locked} onclick={() => onchange(o.value)}>{o.label}</button>
              {/each}
            </div>
          {:else}
            <select disabled={locked} value={value} onchange={(e) => onchange(+e.currentTarget.value)}>
              {#each k.options as o}<option value={o.value}>{o.label}</option>{/each}
            </select>
          {/if}
        {:else if k.type === "password"}
          <div class="pw">
            <input type={show ? "text" : "password"} disabled={locked} value={String(value)} autocomplete="off" oninput={(e) => onchange(e.currentTarget.value)} />
            <button type="button" class="ghost" onclick={() => (show = !show)}>{show ? "Ocultar" : "Ver"}</button>
          </div>
        {:else}
          <input type="text" disabled={locked} value={String(value)} oninput={(e) => onchange(e.currentTarget.value)} />
        {/if}
      </div>
    {/if}
  </div>
  {#if stacked && k.type === "list"}
    <ListField value={String(value)} separator={k.separator} disabled={locked} onchange={(v) => onchange(v)} />
  {/if}
  {#if error}<div class="msg">{error}</div>{/if}
  {#if info}
    <div class="desc">
      {#if f.description}<p>{f.description}</p>{/if}
      <div class="meta"><code>{f.path}</code>{#if f.default !== null}<span>Por defecto: {defLabel}</span>{/if}</div>
    </div>
  {/if}
</div>

<style>
  .row { padding: 6px 4px 6px 10px; border-bottom: 1px solid var(--line); border-left: 2px solid transparent; display: grid; gap: 6px; }
  .row.edited { border-left-color: var(--accent); background: color-mix(in srgb, var(--accent) 5%, transparent); }
  .top { display: flex; align-items: center; gap: 14px; min-height: 30px; }
  .l { flex: 1; min-width: 0; display: flex; align-items: center; gap: 6px; }
  .name { overflow: hidden; text-overflow: ellipsis; }
  .c { width: 340px; flex: none; display: flex; justify-content: flex-end; }
  .c > input, .c > select, .pw { width: 100%; }
  .c select { max-width: 340px; }
  .i, .rs { background: transparent; border: 1px solid var(--line-2); color: var(--faint); border-radius: 50%; width: 16px; height: 16px;
    padding: 0; font-size: 10px; font-style: italic; line-height: 1; flex: none; }
  .rs { font-style: normal; font-size: 12px; color: var(--accent); border-color: transparent; width: 18px; height: 18px; }
  .i:hover, .i.on { color: var(--text); border-color: var(--dim); }
  .rs:hover:not(:disabled) { background: var(--panel-2); border-color: transparent; }
  .pw { display: flex; gap: 4px; }
  .msg { color: var(--bad); font-size: 11.5px; }
  .row.err { border-left-color: var(--bad); }
  .desc { font-size: 12px; color: var(--dim); background: var(--panel); border: 1px solid var(--line); border-radius: 6px; padding: 6px 10px; }
  .desc p { margin: 0 0 4px; white-space: pre-wrap; }
  .meta { display: flex; gap: 12px; color: var(--faint); font-size: 11.5px; }
  .meta code { font-family: var(--mono); }
  .sw { position: relative; display: inline-flex; width: 38px; height: 20px; }
  .sw input { position: absolute; inset: 0; opacity: 0; margin: 0; cursor: pointer; }
  .sw i { width: 38px; height: 20px; border-radius: 99px; background: var(--line-2); position: relative; transition: background .15s; }
  .sw i::after { content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%; background: #cfd5dc; transition: transform .15s; }
  .sw input:checked + i { background: var(--accent); }
  .sw input:checked + i::after { transform: translateX(18px); background: var(--accent-ink); }
  .sw input:disabled + i { opacity: .5; }
  .seg { display: inline-flex; border: 1px solid var(--line-2); border-radius: 6px; overflow: hidden; }
  .seg button { border: 0; border-radius: 0; background: #0f1215; padding: 4px 10px; font-size: 12px; color: var(--dim); }
  .seg button + button { border-left: 1px solid var(--line-2); }
  .seg button.on { background: var(--accent); color: var(--accent-ink); font-weight: 600; }
  .seg button:hover:not(:disabled):not(.on) { background: var(--panel-2); }
</style>
