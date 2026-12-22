<script lang="ts">
  import { api } from "../lib/api";
  import { run, isActive, isCloud, cloudStatus } from "../lib/store.svelte";
  import type { InstanceInfo, RemoteShutdownView, ShutdownAction, ShutdownPolicy, ShutdownView } from "../lib/types";

  let { inst }: { inst: InstanceInfo } = $props();

  const ACTIONS: [ShutdownAction, string][] = [
    ["server", "Detener el servidor"],
    ["restart", "Reiniciar el servidor"],
    ["pc", "Servidor y apagar la PC"],
    ["suspend", "Servidor y suspender la PC"],
    ["hibernate", "Servidor y hibernar la PC"],
  ];
  const label = (a: ShutdownAction) => ACTIONS.find((x) => x[0] === a)?.[1] ?? a;
  const touchesPc = (a: ShutdownAction) => a === "pc" || a === "suspend" || a === "hibernate";

  let view = $state<ShutdownView | null>(null);
  let remote = $state<RemoteShutdownView | null>(null);
  let policy = $state<ShutdownPolicy | null>(null);
  let dirty = false;

  const active = $derived(isActive(inst.status));
  const cs = $derived(isCloud(inst) ? cloudStatus(inst.id) : null);
  /** Otro miembro tiene el servidor encendido: se le puede pedir el apagado. */
  const hostOther = $derived(!!cs?.host && !cs.host.isMe && !cs.host.stale);

  async function load() {
    const v = await run(() => api.getShutdown(inst.id));
    if (v) {
      view = v;
      if (!dirty || !policy) policy = { ...v.policy };
    }
    remote = hostOther ? ((await run(() => api.remoteShutdownState(inst.id))) ?? null) : null;
  }

  $effect(() => {
    void inst.id; void hostOther;
    load();
    const t = setInterval(load, 15000);
    return () => clearInterval(t);
  });

  async function save(patch: Partial<ShutdownPolicy>) {
    if (!policy) return;
    dirty = true;
    policy = { ...policy, ...patch };
    await run(() => api.setShutdownPolicy(inst.id, policy!));
    dirty = false;
    await load();
  }

  const leftText = $derived.by(() => {
    const s = view?.idleLeftSecs;
    if (s == null) return null;
    return s >= 60 ? `${Math.ceil(s / 60)} min` : `${s} s`;
  });

  function now(action: ShutdownAction) {
    if (confirm(`${label(action)} en 10 segundos (podrás cancelar). ¿Continuar?`)) run(() => api.shutdownNow(inst.id, action));
  }

  async function askHost(action: ShutdownAction) {
    if (!confirm(`Se le pedirá a ${remote?.hostName ?? "quien lo aloja"}: «${label(action)}». Recibirá un aviso de 30 s y podrá cancelar. ¿Continuar?`)) return;
    await run(() => api.remoteShutdownRequest(inst.id, action), "Petición enviada");
  }

  const wake = () => policy && run(() => api.wakePc(policy!.wolMac), "Paquete de despertar enviado");
</script>

{#snippet sw(checked: boolean, onchange: (v: boolean) => void, disabled = false)}
  <label class="sw"><input type="checkbox" {disabled} {checked} onchange={(e) => onchange(e.currentTarget.checked)} /><i></i></label>
{/snippet}
{#snippet actionSelect(value: ShutdownAction, onchange: (v: ShutdownAction) => void)}
  <select {value} onchange={(e) => onchange(e.currentTarget.value as ShutdownAction)}>
    {#each ACTIONS as [k, l]}<option value={k}>{l}</option>{/each}
  </select>
{/snippet}

<div class="pane">
  {#if !hostOther && policy}
    <div class="head"><h2>Apagado automático</h2><span class="badge">solo en esta PC</span></div>
    <p class="sub note">Antes de cada apagado se avisa 60 s: notificación en esta PC y mensaje dentro del juego. Al tocar la PC se espera a que el mundo esté guardado y subido; si la subida falla, la PC no se toca.</p>
    <div class="rows">
      <div class="r">
        <div class="l">Si no hay nadie conectado
          <div class="sub">
            {#if view && !view.canCountPlayers}Este juego no permite contar jugadores todavía.
            {:else}Cuenta tras 1 min de confirmación vacío. Un jugador que entra cancela la cuenta atrás.{/if}
          </div>
        </div>
        <div class="c">{@render sw(policy.idleEnabled, (v) => save({ idleEnabled: v }), !view?.canCountPlayers)}</div>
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
          <div class="l">Qué hacer</div>
          <div class="c">{@render actionSelect(policy.idleAction, (v) => save({ idleAction: v }))}</div>
        </div>
        <div class="r">
          <div class="l">Franja protegida<div class="sub">En estas horas no se apaga por inactividad (p. ej. de noche, cuando juegan).</div></div>
          <div class="c">
            {@render sw(policy.protectEnabled, (v) => save({ protectEnabled: v }))}
            {#if policy.protectEnabled}
              <div class="row">
                <input type="time" value={policy.protectFrom} onchange={(e) => e.currentTarget.value && save({ protectFrom: e.currentTarget.value })} />
                <span class="sub">a</span>
                <input type="time" value={policy.protectTo} onchange={(e) => e.currentTarget.value && save({ protectTo: e.currentTarget.value })} />
              </div>
            {/if}
          </div>
        </div>
      {/if}

      <div class="r">
        <div class="l">Apagado diario programado<div class="sub">A la hora indicada (hora de esta PC), si el servidor está encendido.</div></div>
        <div class="c">
          {@render sw(policy.scheduleEnabled, (v) => save({ scheduleEnabled: v }))}
          {#if policy.scheduleEnabled}
            <input type="time" value={policy.scheduleTime} onchange={(e) => e.currentTarget.value && save({ scheduleTime: e.currentTarget.value })} />
            {@render actionSelect(policy.scheduleAction, (v) => save({ scheduleAction: v }))}
          {/if}
        </div>
      </div>

      <div class="r">
        <div class="l">Tiempo máximo encendido<div class="sub">Tras este tiempo seguido se actúa aunque haya jugadores (con aviso). Útil para reiniciar de vez en cuando.</div></div>
        <div class="c">
          <select value={policy.maxHours} onchange={(e) => save({ maxHours: +e.currentTarget.value })}>
            <option value={0}>Sin límite</option>
            {#each [4, 6, 8, 12, 24, 48] as h}<option value={h}>{h} h</option>{/each}
            {#if policy.maxHours > 0 && ![4, 6, 8, 12, 24, 48].includes(policy.maxHours)}<option value={policy.maxHours}>{policy.maxHours} h</option>{/if}
          </select>
          {#if policy.maxHours > 0}{@render actionSelect(policy.maxHoursAction, (v) => save({ maxHoursAction: v }))}{/if}
        </div>
      </div>

      {#if active && view}
        <div class="r">
          <div class="l">Ahora mismo</div>
          <div class="c live">
            <span>Jugadores: <b>{view.players ?? "…"}</b></span>
            {#if policy.idleEnabled && leftText}<span class="warn">Se actúa en {leftText} si nadie entra</span>{/if}
          </div>
        </div>
      {/if}
    </div>

    {#if view?.cloud}
      <div class="head"><h2>Permitir que otros miembros lo apaguen</h2></div>
      <div class="rows">
        <div class="r">
          <div class="l">Detener o reiniciar el servidor<div class="sub">Mientras tú lo alojas. Siempre hay un aviso de 30 s y puedes cancelar.</div></div>
          <div class="c">{@render sw(policy.remoteServer, (v) => save({ remoteServer: v }))}</div>
        </div>
        <div class="r">
          <div class="l">Apagar, suspender o hibernar tu PC<div class="sub">Permiso aparte, más delicado. Solo ocurre si el mundo ya está subido. Se retiran solos al detener el servidor.</div></div>
          <div class="c">{@render sw(policy.remotePc, (v) => save({ remotePc: v }))}</div>
        </div>
      </div>
    {/if}

    <div class="head"><h2>Ahora</h2></div>
    <div class="row actions">
      {#each ACTIONS as [k, l]}
        <button class:danger={touchesPc(k)} disabled={!active && !touchesPc(k)} onclick={() => now(k)}>{l}</button>
      {/each}
    </div>

    <div class="head"><h2>Despertar una PC (Wake-on-LAN)</h2></div>
    <p class="sub note">Para encender una PC apagada que esté en tu misma red (la tuya, la de un amigo en tu casa…). Necesita su dirección MAC y Wake-on-LAN activado en la BIOS. No funciona por internet.</p>
    <div class="row actions">
      <input class="mono" type="text" placeholder="AA:BB:CC:DD:EE:FF" value={policy.wolMac}
        onchange={(e) => save({ wolMac: e.currentTarget.value })} />
      <button disabled={!policy.wolMac.trim()} onclick={wake}>Despertar</button>
    </div>
  {:else if hostOther}
    <div class="head"><h2>Pedirle a {cs?.host?.name} que apague</h2></div>
    {#if remote && (remote.allowServer || remote.allowPc)}
      <p class="sub note">{remote.hostName} recibirá un aviso de 30 s y podrá cancelar.</p>
      <div class="row actions">
        {#each ACTIONS as [k, l]}
          {#if touchesPc(k) ? remote.allowPc : remote.allowServer}
            <button class:danger={touchesPc(k)} onclick={() => askHost(k)}>Pedir: {l}</button>
          {/if}
        {/each}
      </div>
    {:else}
      <p class="sub note">{cs?.host?.name} no ha activado el permiso de apagado remoto.</p>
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
  .note { margin: 0 0 4px; }
  .c { width: 320px; flex: none; display: grid; gap: 6px; }
  .live { padding-top: 5px; }
  .warn { color: var(--warn); font-size: 11.5px; }
  .actions { gap: 8px; padding: 4px 0; flex-wrap: wrap; }
  .sw { position: relative; display: inline-flex; width: 38px; height: 20px; margin-top: 5px; }
  .sw input { position: absolute; inset: 0; opacity: 0; margin: 0; cursor: pointer; }
  .sw i { width: 38px; height: 20px; border-radius: 99px; background: var(--line-2); position: relative; transition: background .15s; }
  .sw i::after { content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%; background: #cfd5dc; transition: transform .15s; }
  .sw input:checked + i { background: var(--accent); }
  .sw input:checked + i::after { transform: translateX(18px); background: var(--accent-ink); }
  .sw input:disabled + i { opacity: .5; }
</style>
