<script lang="ts">
  import type { Snippet } from "svelte";
  let { title, onclose, children, width = 440 }:
    { title: string; onclose: () => void; children: Snippet; width?: number } = $props();
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && onclose()} />
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="scrim" onmousedown={(e) => e.target === e.currentTarget && onclose()}>
  <div class="box" style="width:{width}px" role="dialog" aria-label={title}>
    <h2>{title}</h2>
    {@render children()}
  </div>
</div>

<style>
  .scrim { position: fixed; inset: 0; background: rgba(4, 6, 8, .66); display: grid; place-items: center; z-index: 50; }
  .box { max-width: 92vw; max-height: 90vh; overflow: auto; background: var(--panel); border: 1px solid var(--line-2);
    border-radius: 10px; padding: 18px 20px; box-shadow: 0 24px 60px rgba(0,0,0,.55); display: grid; gap: 14px; }
  h2 { margin: 0; font-size: 15px; font-weight: 650; letter-spacing: .01em; }
</style>
