<script lang="ts">
  import { api } from "../lib/api";
  import { run, isActive, isCloud, cloudStatus } from "../lib/store.svelte";
  import type { InstanceInfo, RemoteShutdownView, ShutdownPolicy, ShutdownView } from "../lib/types";

  let { inst }: { inst: InstanceInfo } = $props();

  let view = $state<ShutdownView | null>(null);
  let remote = $state<RemoteShutdownView | null>(null);
  let policy = $state<ShutdownPolicy>({ idleEnabled: false, idleMinutes: 30, idleAction: "server", remoteAllowed: false });

  const active = $derived(isActive(inst.status));
  const cs = $derived(isCloud(inst) ? cloudStatus(inst.id) : null);
  /** Otro miembro tiene el servidor encendido: se le puede pedir el apagado. */
  const hostOther = $derived(!!cs?.host && !cs.host.isMe && !cs.host.stale);

  async function load() {
    const v = await run(() => api.getShutdown(inst.id));
    if (v) {
      view = v;
      if (!dirty) policy = { ...v.policy };
    }
    if (hostOther) remote = (await run(() => api.remoteShutdownState(inst.id))) ?? null;
    else remote = null;
  }

  let dirty = false;
  $effect(() => {
    void inst.id; void hostOther;
    load();
    const t = setInterval(load, 15000);
    return () => clearInterval(t);
  });

  async function save(patch: Partial<ShutdownPolicy>) {
    dirty = true;
    policy = { ...policy, ...patch };
    await run(() => api.setShutdownPolicy(inst.id, policy));
    dirty = false;
    await load();
  }

  const leftText = $derived.by(() => {
    const s = view?.idleLeftSecs;
    if (s == null) return null;
    return s >= 60 ? `${Math.ceil(s / 60)} min` : `${s} s`;
  });

  function confirmNow(action: "server" | "pc") {
    const what = action === "pc" ? "el servidor y la PC" : "el servidor";
    if (confirm(`Se apagará ${what} en 10 segundos (podrás cancelar). ¿Continuar?`)) run(() => api.shutdownNow(inst.id, action));
  }

  async function askHost(action: "server" | "pc") {
    const what = action === "pc" ? "el servidor y la PC" : "el servidor";
    if (!confirm(`Se le pedirá a ${remote?.hostName ?? "quien lo aloja"} que apague ${what}. Avisará 30 segundos antes y podrá cancelar. ¿Continuar?`)) return;
    await run(() => api.remoteShutdownRequest(inst.id, action), "Petición enviada");
  }
</script>

<div class="pane">
  {#if !hostOther}
    <div class="head"><h2>Apagado automático</h2><span class="badge">solo en esta PC</span></div>
    <div class="rows">
      <div class="r">
        <div class="l">Apagar si no hay nadie conectado
          <div class="sub">
            {#if view && !view.canCountPlayers}Este juego no permite contar jugadores todavía.
            {:else}Se avisa 60 s antes y se puede cancelar. Un jugador que entra lo cancela.{/if}
          </div>
        </div>
        <div class="c">
          <label class="sw"><input type="checkbox" disabled={!view?.canCountPlayers} checked={policy.idleEnabled}
            onchange={(e) => save({ idleEnabled: e.currentTarget.checked })} /><i></i></label>
        </div>
      </div>

      {#if policy.idleEnabled}
        <div class="r">
          <div class="l">Tiempo sin jugadores</div>
          <div class="c">
            <select value={policy.idleMinutes} onchange={(e) => save({ idleMinutes: +e.currentTarget.value })}>
              {#each [10, 15, 30, 45, 60, 90, 120, 240] as m}<option value={m}>{m >= 60 ? `${m / 60} h` : `${m} min`}</option>{/each}
              {#if ![10, 15, 30, 45, 60, 90, 120, 240].includes(policy.idleMinutes)}<option value={policy.idleMinutes}>{policy.idleMinutes} min</option>{/if}
            </select>
          </div>
        </div>
        <div class="r">
          <div class="l">Qué apagar
            <div class="sub">Al apagar la PC se espera a que el mundo esté guardado y subido; si falla, la PC no se apaga.</div>
          </div>
          <div class="c">
            <select value={policy.idleAction} onchange={(e) => save({ idleAction: e.currentTarget.value as "server" | "pc" })}>
              <option value="server">Solo el servidor</option>
              <option value="pc">El servidor y la PC</option>
            </select>
          </div>
        </div>
      {/if}

      {#if active && view}
        <div class="r">
          <div class="l">Ahora mismo</div>
          <div class="c live">
            <span>Jugadores: <b>{view.players ?? "…"}</b></span>
            {#if policy.idleEnabled && leftText}<span class="warn">Se apaga en {leftText} si nadie entra</span>{/if}
          </div>
        </div>
      {/if}
    </div>

    {#if view?.cloud}
      <div class="head"><h2>Permitir que otros lo apaguen</h2></div>
      <div class="rows">
        <div class="r">
          <div class="l">Consentimiento de apagado remoto
            <div class="sub">Si lo activas, los miembros del grupo podrán pedir que se apague el servidor o la PC mientras tú lo alojas. Siempre avisa 30 s antes y puedes cancelar. Se desactiva solo al detener el servidor.</div>
          </div>
          <div class="c">
            <label class="sw"><input type="checkbox" checked={policy.remoteAllowed}
              onchange={(e) => save({ remoteAllowed: e.currentTarget.checked })} /><i></i></label>
          </div>
        </div>
      </div>
    {/if}

    <div class="head"><h2>Apagar ahora</h2></div>
    <div class="row actions">
      <button disabled={!active} onclick={() => confirmNow("server")}>Apagar el servidor</button>
      <button class="danger" disabled={!active} onclick={() => confirmNow("pc")}>Apagar servidor y PC</button>
    </div>
  {:else}
    <div class="head"><h2>Apagar el servidor de {cs?.host?.name}</h2></div>
    {#if remote?.allowed}
      <p class="sub">{remote.hostName} permite que otros apaguen su servidor. Recibirá un aviso de 30 s y podrá cancelar.</p>
      <div class="row actions">
        <button onclick={() => askHost("server")}>Pedir apagar el servidor</button>
        <button class="danger" onclick={() => askHost("pc")}>Pedir apagar servidor y PC</button>
      </div>
    {:else}
      <p class="sub">{cs?.host?.name} no ha activado el permiso de apagado remoto.</p>
    {/if}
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
  .c { width: 320px; flex: none; display: grid; gap: 4px; }
  .live { padding-top: 5px; }
  .warn { color: var(--warn); font-size: 11.5px; }
  .actions { gap: 8px; padding: 4px 0; }
  .sw { position: relative; display: inline-flex; width: 38px; height: 20px; margin-top: 5px; }
  .sw input { position: absolute; inset: 0; opacity: 0; margin: 0; cursor: pointer; }
  .sw i { width: 38px; height: 20px; border-radius: 99px; background: var(--line-2); position: relative; transition: background .15s; }
  .sw i::after { content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%; background: #cfd5dc; transition: transform .15s; }
  .sw input:checked + i { background: var(--accent); }
  .sw input:checked + i::after { transform: translateX(18px); background: var(--accent-ink); }
  .sw input:disabled + i { opacity: .5; }
</style>
