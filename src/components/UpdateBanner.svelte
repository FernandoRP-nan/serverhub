<script lang="ts">
  import { updater, installUpdate, runningServers } from "../lib/updater.svelte";
  const n = $derived(runningServers().length);
</script>

{#if updater.available && !updater.dismissed}
  <div class="banner">
    <span>Nueva versión <b>{updater.available}</b> disponible{n ? " — se detendrán los servidores encendidos antes de actualizar" : ""}</span>
    <button class="primary" onclick={installUpdate} disabled={updater.installing}>
      {updater.installing ? "Actualizando…" : n ? "Detener y actualizar" : "Actualizar"}
    </button>
    <button class="ghost" title="Ocultar" onclick={() => (updater.dismissed = true)} disabled={updater.installing}>✕</button>
  </div>
{/if}

<style>
  .banner { position: fixed; right: 14px; bottom: 14px; z-index: 70; display: flex; align-items: center; gap: 10px;
    max-width: 440px; padding: 10px 12px; background: var(--panel-2); border: 1px solid var(--accent); border-radius: 8px;
    box-shadow: 0 12px 30px rgba(0,0,0,.5); font-size: 13px; }
  span { flex: 1; }
</style>
