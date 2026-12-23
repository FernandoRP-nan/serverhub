<script lang="ts">
  import { api } from "../lib/api";
  import { run, toast } from "../lib/store.svelte";
  import type { DiscordView, InstanceInfo } from "../lib/types";

  let { inst }: { inst: InstanceInfo } = $props();

  let view = $state<DiscordView | null>(null);
  let hook = $state("");
  let busy = $state(false);

  async function load() {
    view = (await run(() => api.getDiscord(inst.id))) ?? null;
  }
  $effect(() => { void inst.id; hook = ""; load(); });

  /** Guarda los interruptores; el webhook solo se envía si se escribió uno nuevo. */
  async function save(patch: Partial<Pick<DiscordView, "onOpen" | "onClose" | "onCrash">> = {}, webhook: string | null = null) {
    if (!view) return;
    const v = { ...view, ...patch };
    busy = true;
    const r = await run(() => api.setDiscord(inst.id, webhook, v.onOpen, v.onClose, v.onCrash));
    busy = false;
    if (r) view = r;
    return r;
  }
  async function saveHook() {
    if (!hook.trim()) return;
    if (await save({}, hook.trim())) { hook = ""; toast("Webhook guardado", "ok"); }
  }
  async function remove() {
    if (confirm("¿Quitar el webhook de este servidor? Dejará de avisar en Discord.")) await save({}, "");
  }
  const test = () => run(() => api.testDiscord(inst.id, hook.trim() || null), "Mensaje de prueba enviado a Discord");
</script>

{#snippet sw(checked: boolean, onchange: (v: boolean) => void)}
  <label class="sw"><input type="checkbox" {checked} disabled={busy} onchange={(e) => onchange(e.currentTarget.checked)} /><i></i></label>
{/snippet}

<div class="pane">
  <div class="head"><h2>Avisos en Discord</h2><span class="badge">solo en esta PC</span></div>
  <p class="sub note">
    ServerHub publica un mensaje en tu canal de Discord cuando el servidor abre (con la dirección para entrar), cierra o se cae.
    En Discord: Ajustes del canal → Integraciones → Webhooks → Nuevo webhook → «Copiar URL del webhook».
  </p>
  {#if view}
    <div class="rows">
      <div class="r">
        <div class="l">Webhook
          <div class="sub">
            {#if view.hasWebhook}Guardado (termina en «…{view.hint}»). Pega otro para cambiarlo.
            {:else}Aún no hay ninguno: los avisos están desactivados.{/if}
          </div>
        </div>
        <div class="c">
          <input type="password" autocomplete="off" spellcheck="false" placeholder="https://discord.com/api/webhooks/…" bind:value={hook} />
          <div class="row">
            <button class="primary" disabled={busy || !hook.trim()} onclick={saveHook}>Guardar</button>
            <button disabled={busy || (!hook.trim() && !view.hasWebhook)} onclick={test}>Enviar prueba</button>
            {#if view.hasWebhook}<button disabled={busy} onclick={remove}>Quitar</button>{/if}
          </div>
        </div>
      </div>
      <div class="r">
        <div class="l">Cuando el servidor abre<div class="sub">Incluye la dirección para entrar (túnel de playit o IP pública y puerto).</div></div>
        <div class="c">{@render sw(view.onOpen, (v) => save({ onOpen: v }))}</div>
      </div>
      <div class="r">
        <div class="l">Cuando el servidor cierra</div>
        <div class="c">{@render sw(view.onClose, (v) => save({ onClose: v }))}</div>
      </div>
      <div class="r">
        <div class="l">Cuando el servidor se cae<div class="sub">Con el motivo del fallo.</div></div>
        <div class="c">{@render sw(view.onCrash, (v) => save({ onCrash: v }))}</div>
      </div>
    </div>
    <p class="sub note">El webhook es como una contraseña: quien lo tenga puede escribir en tu canal. Se guarda solo en esta PC y no se comparte con tus amigos.</p>
  {/if}
</div>

<style>
  .pane { display: flex; flex-direction: column; gap: 6px; padding: 14px 22px; overflow: auto; }
  .head { display: flex; align-items: center; gap: 10px; padding: 8px 0 6px; }
  h2 { margin: 0; font-size: 14px; font-weight: 650; }
  .badge { font-size: 10.5px; color: var(--faint); border: 1px solid var(--line-2); border-radius: 99px; padding: 0 8px; }
  .rows { display: flex; flex-direction: column; }
  .r { display: flex; align-items: flex-start; gap: 16px; padding: 8px 4px; border-bottom: 1px solid var(--line); }
  .l { flex: 1; min-width: 0; padding-top: 5px; }
  .sub { color: var(--faint); font-size: 11.5px; }
  .note { margin: 0 0 4px; }
  .c { width: 320px; flex: none; display: grid; gap: 6px; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .sw { position: relative; display: inline-flex; width: 38px; height: 20px; margin-top: 5px; }
  .sw input { position: absolute; inset: 0; opacity: 0; margin: 0; cursor: pointer; }
  .sw i { width: 38px; height: 20px; border-radius: 99px; background: var(--line-2); position: relative; transition: background .15s; }
  .sw i::after { content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%; background: #cfd5dc; transition: transform .15s; }
  .sw input:checked + i { background: var(--accent); }
  .sw input:checked + i::after { transform: translateX(18px); background: var(--accent-ink); }
</style>
