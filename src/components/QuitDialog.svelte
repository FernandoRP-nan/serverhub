<script lang="ts">
  import { api } from "../lib/api";
  import { app, run, isActive, cloud, cloudBusy } from "../lib/store.svelte";
  import Modal from "./Modal.svelte";
  let busy = $state(false);
  let failed = $state(false);
  const pending = $derived(cloud.statuses.filter((s) => s.hosting || s.phase === "pushing" || s.pushFailed));
  const pendingName = (id: string) => app.instances.find((i) => i.id === id)?.name ?? id;
  const running = $derived(app.instances.filter((i) => isActive(i.status)));
  const cancel = () => (app.quitAsk = false);
  async function quit(stop: boolean, force = false) {
    busy = true;
    const r = await run(() => api.quitApp(stop, force));
    busy = false;
    if (r === undefined && !force) failed = true;
  }
</script>

<Modal title={running.length ? "Hay servidores encendidos" : "Hay una subida a la nube en curso"} onclose={cancel}>
  <div class="b">
    <ul>{#each running as s}<li>{s.name}</li>{/each}</ul>
    {#if pending.length}
      <p class="dim">Mundo pendiente de subir a la nube:</p>
      <ul>{#each pending as s}<li>{pendingName(s.instanceId)}{s.message ? ` — ${s.message}` : ""}</li>{/each}</ul>
      <p class="dim">ServerHub esperará a que termine la subida antes de salir.</p>
    {/if}
    <p class="dim">«Detenerlos y salir» guarda y apaga los servidores antes de cerrar. Si solo cierras la ventana, los servidores siguen funcionando en la bandeja del sistema.</p>
    <div class="foot">
      <button onclick={cancel} disabled={busy}>Cancelar</button>
      {#if failed}
        <button class="danger" onclick={() => quit(true, true)} disabled={busy}>Salir de todos modos (se pierde la subida)</button>
      {/if}
      <button class="primary" onclick={() => quit(true)} disabled={busy}>{busy ? (cloudBusy() ? "Subiendo a la nube…" : "Deteniendo…") : running.length ? "Detenerlos y salir" : "Esperar y salir"}</button>
    </div>
  </div>
</Modal>

<style>
  .b { display: grid; gap: 10px; } ul { margin: 0; padding-left: 18px; } p { margin: 0; }
  .foot { display: flex; justify-content: flex-end; gap: 8px; flex-wrap: wrap; }
</style>
