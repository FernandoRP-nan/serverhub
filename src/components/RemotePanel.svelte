<script lang="ts">
  import { onMount } from "svelte";
  import { remoteApi, type RemoteView } from "../lib/remote";
  import { run, toast } from "../lib/store.svelte";
  import Modal from "./Modal.svelte";

  let { onclose }: { onclose: () => void } = $props();

  let v = $state<RemoteView | null>(null);
  let port = $state(8787);
  let busy = $state(false);

  onMount(async () => {
    const r = await run(remoteApi.get);
    if (r) { v = r; port = r.port; }
  });

  async function apply(enabled: boolean, allowPc: boolean) {
    busy = true;
    const r = await run(() => remoteApi.set(enabled, port, allowPc));
    busy = false;
    if (r) { v = r; port = r.port; }
    else { const g = await run(remoteApi.get); if (g) v = g; }
  }
  async function regenerate() {
    if (!confirm("El código actual dejará de funcionar y tendrás que usar el nuevo en el celular. ¿Continuar?")) return;
    const r = await run(remoteApi.regenerate);
    if (r) v = r;
  }
  async function copy(text: string) {
    try { await navigator.clipboard.writeText(text); toast("Copiado", "ok"); } catch { toast("No se pudo copiar"); }
  }
  async function enablePc(want: boolean) {
    if (want && !confirm("Con esto, quien tenga el código podrá apagar, suspender o hibernar esta PC desde el celular. Después no podrás encenderla desde ahí. ¿Permitirlo?")) return;
    await apply(true, want);
  }
</script>

<Modal title="Control desde el celular" {onclose} width={520}>
  {#if !v}
    <p class="dim">Cargando…</p>
  {:else}
    <p class="dim">
      ServerHub sirve una página en tu red. Desde el navegador del celular ves los servidores y a quién ha entrado, y puedes
      encenderlos y apagarlos. Está desactivado hasta que lo actives, y sin el código de acceso no responde.
    </p>

    <label class="opt">
      <input type="checkbox" checked={v.enabled} disabled={busy} onchange={(e) => apply(e.currentTarget.checked, v!.allowPc)} />
      <span>Permitir el control desde el celular</span>
    </label>

    {#if v.enabled}
      {#if v.error}<p class="err">{v.error}</p>{/if}

      <div class="box">
        <span class="lbl">Abre esto en el celular (con el Wi‑Fi de casa)</span>
        {#each v.urls as u}
          <div class="url">
            <code class="mono">{u.split("#")[0]}#k=••••••••</code>
            <button onclick={() => copy(u)}>Copiar enlace</button>
          </div>
        {:else}
          <p class="dim">No se encontró una dirección de red local. ¿Estás conectado al Wi‑Fi?</p>
        {/each}
        <span class="lbl">Código de acceso (si te lo piden)</span>
        <div class="url">
          <code class="mono">{v.token}</code>
          <button onclick={() => copy(v!.token)}>Copiar código</button>
        </div>
        <button class="ghost" onclick={regenerate}>Generar un código nuevo</button>
      </div>

      <div class="field">
        <label for="rp-port">Puerto</label>
        <input id="rp-port" type="number" min="1024" max="65535" bind:value={port} />
        <button disabled={busy || port === v.port} onclick={() => apply(true, v!.allowPc)}>Aplicar</button>
      </div>

      <label class="opt">
        <input type="checkbox" checked={v.allowPc} disabled={busy} onchange={(e) => enablePc(e.currentTarget.checked)} />
        <span>También permitir apagar, suspender o hibernar la PC</span>
      </label>

      <div class="notes">
        <strong>Qué debes saber</strong>
        <ul>
          <li>Solo responde a equipos de redes privadas (tu Wi‑Fi o una VPN); desde internet abierto se ignora, aunque abras el puerto en el router. Tras 5 códigos erróneos se bloquea esa dirección 5 minutos.</li>
          <li>La conexión es HTTP sin cifrar: úsalo en tu Wi‑Fi de casa. Para usarlo fuera de casa, instala una VPN como Tailscale en la PC y el celular y abre el enlace con la dirección de la VPN; no abras este puerto en el router.</li>
          <li>El firewall de Windows puede preguntar la primera vez; permite solo «redes privadas».</li>
          <li>La PC y ServerHub tienen que estar encendidos. Si la apagas desde el celular, no podrás volver a encenderla desde ahí.</li>
          <li>Los nombres son los jugadores que han entrado en la sesión actual, no necesariamente los que siguen conectados.</li>
        </ul>
      </div>
    {/if}
  {/if}
  <div class="actions"><button onclick={onclose}>Cerrar</button></div>
</Modal>

<style>
  p { margin: 0; }
  .opt { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  .box { display: grid; gap: 8px; background: var(--panel-2); border: 1px solid var(--line-2); border-radius: 8px; padding: 12px; }
  .lbl { font-size: 11.5px; color: var(--dim); text-transform: uppercase; letter-spacing: .05em; }
  .url { display: flex; align-items: center; gap: 8px; }
  .url code { flex: 1; min-width: 0; overflow-wrap: anywhere; font-size: 12px; }
  .field { display: flex; align-items: center; gap: 8px; }
  .field input { width: 110px; }
  .notes { font-size: 12.5px; color: var(--dim); }
  .notes ul { margin: 4px 0 0; padding-left: 18px; display: grid; gap: 4px; }
  .err { color: var(--bad, #e5645c); }
  .actions { display: flex; justify-content: flex-end; }
</style>
