<script lang="ts">
  import { app, dismiss } from "../lib/store.svelte";
</script>

<div class="wrap">
  {#each app.toasts as t (t.id)}
    <button class="t {t.level}" onclick={() => dismiss(t.id)}>{t.text}</button>
  {/each}
</div>

<style>
  .wrap { position: fixed; right: 16px; bottom: 16px; display: grid; gap: 8px; z-index: 100; max-width: 420px; }
  .t { text-align: left; padding: 10px 14px; border-radius: 8px; background: var(--panel-2);
    border: 1px solid var(--line-2); border-left: 3px solid var(--bad); box-shadow: 0 8px 24px rgba(0,0,0,.4); }
  .t.ok { border-left-color: var(--ok); }
</style>
