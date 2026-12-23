<script lang="ts">
  import { api } from "../lib/api";

  /** Elige la versión de Minecraft de un servidor de Java (vacío = la última). */
  let { provider, base, value = $bindable(""), disabled = false }: { provider: string; base: string; value: string; disabled?: boolean } = $props();
  const VERSIONED = ["public", "paper", "mixed", "fabric", "forge", "neoforge"];
  let versions = $state<string[]>([]);
  let loading = $state(false);
  let failed = $state(false);
  const on = $derived(provider === "minecraft" && VERSIONED.includes(base));
  const HINT: Record<string, string> = {
    fabric: "Fabric admite las versiones estables de Minecraft.",
    forge: "Forge se instala desde Minecraft 1.17.1.",
    neoforge: "NeoForge se instala desde Minecraft 1.20.2.",
  };

  $effect(() => {
    if (!on) { versions = []; return; }
    const b = base;
    let dead = false;
    loading = true; failed = false;
    api.listGameVersions(provider, b)
      .then((v) => { if (!dead) versions = v; })
      .catch(() => { if (!dead) { versions = []; failed = true; } })
      .finally(() => { if (!dead) loading = false; });
    return () => { dead = true; };
  });
  const options = $derived(value && !versions.includes(value) ? [value, ...versions] : versions);
</script>

{#if on}
  <label class="f">
    <span class="l">Versión de Minecraft</span>
    <select bind:value {disabled}>
      <option value="">Última disponible</option>
      {#each options as v}<option value={v}>{v}</option>{/each}
    </select>
    <span class="h">
      {#if loading}Buscando versiones…{:else if failed}No se pudo leer la lista de versiones (¿sin conexión?). Se usará la última.{:else}
        Los mods dependen de la versión del juego: elige la misma que usan tus jugadores. {HINT[base] ?? ""}
        Las versiones antiguas usan Java 8 o 17 (se descarga solo).{/if}
    </span>
  </label>
{/if}

<style>
  .f { display: grid; gap: 4px; }
  .l { font-size: 12px; color: var(--dim); font-weight: 600; }
  .h { font-size: 11.5px; color: var(--faint); }
</style>
