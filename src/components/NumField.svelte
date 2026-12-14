<script lang="ts">
  let { value, min, max, step, int, disabled, invalid, onchange }: {
    value: number; min: number | null; max: number | null; step: number; int: boolean;
    disabled: boolean; invalid: boolean; onchange: (v: number) => void;
  } = $props();

  const dec = $derived(int ? 0 : Math.max(0, Math.round(-Math.log10(step))));
  const round = (v: number) => Number(v.toFixed(dec));
  const slider = $derived(min !== null && max !== null && (max - min) / step <= 1000);
  // Texto escrito mientras se edita (puede estar vacío o a medias).
  let text = $state<string | null>(null);

  function input(e: Event) {
    text = (e.currentTarget as HTMLInputElement).value;
    const n = parseFloat(text);
    if (Number.isFinite(n)) onchange(round(n));
  }
  const nudge = (d: number) => { text = null; onchange(round(value + d * step)); };
</script>

<div class="num" class:bad={invalid}>
  {#if slider}
    <input type="range" min={min ?? 0} max={max ?? 0} {step} {disabled} value={value}
      oninput={(e) => { text = null; onchange(round(+e.currentTarget.value)); }} />
  {/if}
  <div class="box">
    <button type="button" class="s" tabindex="-1" {disabled} onclick={() => nudge(-1)}>−</button>
    <input type="number" class="mono" {step} min={min ?? undefined} max={max ?? undefined} {disabled}
      value={text ?? value} oninput={input} onblur={() => (text = null)} />
    <button type="button" class="s" tabindex="-1" {disabled} onclick={() => nudge(1)}>+</button>
  </div>
</div>

<style>
  .num { display: flex; align-items: center; gap: 10px; justify-content: flex-end; }
  .box { display: flex; flex: none; }
  .box input { width: 84px; border-radius: 0; text-align: center; padding: 5px 4px; -moz-appearance: textfield; appearance: textfield; }
  .box input::-webkit-outer-spin-button, .box input::-webkit-inner-spin-button { -webkit-appearance: none; margin: 0; }
  .s { padding: 0 8px; border-radius: 0; background: var(--panel-2); line-height: 1; }
  .s:first-child { border-radius: 6px 0 0 6px; } .s:last-child { border-radius: 0 6px 6px 0; }
  .num.bad input[type=number] { border-color: var(--bad); }
  input[type=range] { flex: 1; min-width: 80px; max-width: 160px; accent-color: var(--accent); height: 4px; }
</style>
