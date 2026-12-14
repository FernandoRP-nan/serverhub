<script lang="ts">
  import { api } from "../lib/api";
  import { app, run, isActive } from "../lib/store.svelte";
  import Modal from "./Modal.svelte";
  let busy = $state(false);
  const running = $derived(app.instances.filter((i) => isActive(i.status)));
  const cancel = () => (app.quitAsk = false);
  async function quit(stop: boolean) {
    busy = true;
    await run(() => api.quitApp(stop));
    busy = false;
  }
</script>

<Modal title="Hay servidores encendidos" onclose={cancel}>
  <div class="b">
    <ul>{#each running as s}<li>{s.name}</li>{/each}</ul>
    <p class="dim">«Detenerlos y salir» guarda y apaga los servidores antes de cerrar. Si solo cierras la ventana, los servidores siguen funcionando en la bandeja del sistema.</p>
    <div class="foot">
      <button onclick={cancel} disabled={busy}>Cancelar</button>
      <button class="primary" onclick={() => quit(true)} disabled={busy}>{busy ? "Deteniendo…" : "Detenerlos y salir"}</button>
    </div>
  </div>
</Modal>

<style>
  .b { display: grid; gap: 10px; } ul { margin: 0; padding-left: 18px; } p { margin: 0; }
  .foot { display: flex; justify-content: flex-end; gap: 8px; flex-wrap: wrap; }
</style>
