<script lang="ts">
  import { run, isActive, toast } from "../lib/store.svelte";
  import { safetyApi, KIND_LABEL, fmtSize, type BackupItem, type BackupPolicy, type BackupsView, type RestartPolicy, type RestartView } from "../lib/safety";
  import type { InstanceInfo } from "../lib/types";

  let { inst }: { inst: InstanceInfo } = $props();

  let view = $state<BackupsView | null>(null);
  let restart = $state<RestartView | null>(null);
  let working = $state(false);
  let note = $state("");

  const active = $derived(isActive(inst.status));

  async function load() {
    const v = await run(() => safetyApi.getBackups(inst.id));
    if (v) view = v;
    const r = await run(() => safetyApi.getRestart(inst.id));
    if (r) restart = r;
  }

  $effect(() => {
    void inst.id;
    load();
    const t = setInterval(load, 8000);
    return () => clearInterval(t);
  });

  async function savePolicy(patch: Partial<BackupPolicy>) {
    if (!view) return;
    view.policy = { ...view.policy, ...patch };
    await run(() => safetyApi.setBackupPolicy(inst.id, view!.policy));
    load();
  }
  async function saveRestart(patch: Partial<RestartPolicy>) {
    if (!restart) return;
    restart.policy = { ...restart.policy, ...patch };
    await run(() => safetyApi.setRestartPolicy(inst.id, restart!.policy));
    load();
  }

  async function backupNow() {
    working = true;
    const ok = await run(() => safetyApi.createBackup(inst.id, note), "Copia hecha");
    working = false;
    if (ok !== undefined) note = "";
    load();
  }
  async function restore(b: BackupItem) {
    if (!confirm(`¿Restaurar la copia del ${when(b.createdAt)}?\n\nEl mundo actual se reemplaza por esta copia. Antes se guarda una copia del estado de ahora, por si quieres volver.`)) return;
    working = true;
    const m = await run(() => safetyApi.restoreBackup(inst.id, b.name));
    if (m) toast(m, "ok");
    working = false;
    load();
  }
  async function del(b: BackupItem) {
    if (!confirm("¿Borrar esta copia?")) return;
    await run(() => safetyApi.deleteBackup(inst.id, b.name), "Copia borrada");
    load();
  }

  const when = (iso: string) => new Date(iso).toLocaleString("es", { dateStyle: "medium", timeStyle: "short" });
  const INTERVALS = [15, 30, 60, 120, 240, 720];
  const KEEPS = [3, 5, 10, 20, 50];
</script>

{#snippet sw(checked: boolean, onchange: (v: boolean) => void)}
  <label class="sw"><input type="checkbox" {checked} onchange={(e) => onchange(e.currentTarget.checked)} /><i></i></label>
{/snippet}

<div class="pane">
  {#if view}
    <div class="head"><h2>Copias de seguridad</h2><span class="badge">solo en esta PC</span></div>
    <p class="sub note">Guardan el mundo, la configuración y los plugins. Si algo se estropea, restaura una copia y vuelves a ese momento.</p>
    <div class="rows">
      <div class="r">
        <div class="l">Copias automáticas<div class="sub">Con el servidor encendido y al detenerse o caerse. Si nada cambió, no se repite.</div></div>
        <div class="c">{@render sw(view.policy.enabled, (v) => savePolicy({ enabled: v }))}</div>
      </div>
      {#if view.policy.enabled}
        <div class="r">
          <div class="l">Cada cuánto, con el servidor encendido</div>
          <div class="c">
            <select value={view.policy.intervalMinutes} onchange={(e) => savePolicy({ intervalMinutes: +e.currentTarget.value })}>
              {#each INTERVALS as m}<option value={m}>{m >= 60 ? `${m / 60} h` : `${m} min`}</option>{/each}
              {#if !INTERVALS.includes(view.policy.intervalMinutes)}<option value={view.policy.intervalMinutes}>{view.policy.intervalMinutes} min</option>{/if}
            </select>
          </div>
        </div>
        <div class="r">
          <div class="l">Copia al detener o caerse el servidor</div>
          <div class="c">{@render sw(view.policy.onStop, (v) => savePolicy({ onStop: v }))}</div>
        </div>
        <div class="r">
          <div class="l">Copias automáticas que se conservan<div class="sub">Las más viejas se borran solas. Las manuales nunca.</div></div>
          <div class="c">
            <select value={view.policy.keep} onchange={(e) => savePolicy({ keep: +e.currentTarget.value })}>
              {#each KEEPS as k}<option value={k}>{k}</option>{/each}
              {#if !KEEPS.includes(view.policy.keep)}<option value={view.policy.keep}>{view.policy.keep}</option>{/if}
            </select>
          </div>
        </div>
      {/if}
      <div class="r">
        <div class="l">Copia antes de actualizar o cambiar de versión<div class="sub">Para poder volver atrás si la actualización rompe el mundo.</div></div>
        <div class="c">{@render sw(view.policy.beforeUpdate, (v) => savePolicy({ beforeUpdate: v }))}</div>
      </div>
      <div class="r">
        <div class="l">Copia antes de añadir, quitar o desactivar mods<div class="sub">Si varios cambios van seguidos, se usa la misma copia.</div></div>
        <div class="c">{@render sw(view.policy.beforeMods, (v) => savePolicy({ beforeMods: v }))}</div>
      </div>
    </div>

    <div class="head"><h2>Copias guardadas</h2>
      <span class="sub">{view.items.length} · {fmtSize(view.totalSize)}</span>
    </div>
    <div class="row actions">
      <input type="text" placeholder="Nota (opcional)" bind:value={note} maxlength="120" />
      <button class="primary" disabled={working || view.busy} onclick={backupNow}>{view.busy ? "Copiando…" : "Hacer copia ahora"}</button>
      <button onclick={() => run(() => safetyApi.openFolder(view!.folder))}>Abrir carpeta</button>
    </div>
    {#if view.lastError}<p class="warn">La última copia falló: {view.lastError}</p>{/if}
    {#if active}<p class="sub note">Con el servidor encendido solo se puede copiar; restaurar requiere detenerlo.</p>{/if}
    {#if view.items.length === 0}
      <p class="sub note">Todavía no hay copias.</p>
    {:else}
      <div class="rows">
        {#each view.items as b (b.name)}
          <div class="r">
            <div class="l">{when(b.createdAt)}
              <div class="sub">{KIND_LABEL[b.kind]}{b.note && b.note !== KIND_LABEL[b.kind] ? ` · ${b.note}` : ""} · {fmtSize(b.size)}</div>
            </div>
            <div class="c row">
              <button disabled={active || working || view.busy} onclick={() => restore(b)}>Restaurar</button>
              <button class="danger" disabled={working} onclick={() => del(b)}>Borrar</button>
            </div>
          </div>
        {/each}
      </div>
    {/if}
    {#if view.shared}<p class="sub note">Servidor compartido: tras restaurar, sube el mundo desde «Amigos» para que los demás reciban esa versión.</p>{/if}
  {/if}

  {#if restart}
    <div class="head"><h2>Si el servidor se cae</h2><span class="badge">solo en esta PC</span></div>
    <div class="rows">
      <div class="r">
        <div class="l">Reiniciarlo solo<div class="sub">Solo si ya estaba en marcha. Espera 15 s, luego 30 s, 60 s… y deja terminar la copia de la caída. Si no arranca, no lo repite.</div></div>
        <div class="c">{@render sw(restart.policy.enabled, (v) => saveRestart({ enabled: v }))}</div>
      </div>
      {#if restart.policy.enabled}
        <div class="r">
          <div class="l">Intentos seguidos antes de rendirse<div class="sub">Se reinician si el servidor aguanta 10 minutos encendido, o si lo inicias tú.</div></div>
          <div class="c">
            <select value={restart.policy.maxAttempts} onchange={(e) => saveRestart({ maxAttempts: +e.currentTarget.value })}>
              {#each [1, 2, 3, 5, 10] as n}<option value={n}>{n}</option>{/each}
              {#if ![1, 2, 3, 5, 10].includes(restart.policy.maxAttempts)}<option value={restart.policy.maxAttempts}>{restart.policy.maxAttempts}</option>{/if}
            </select>
          </div>
        </div>
      {/if}
      {#if restart.pendingSecs != null}
        <div class="r">
          <div class="l">Reinicio programado en {restart.pendingSecs} s</div>
          <div class="c"><button onclick={async () => { await run(() => safetyApi.cancelRestart(inst.id)); load(); }}>Cancelar</button></div>
        </div>
      {:else if restart.lastEvent}
        <div class="r"><div class="l"><span class:warn={restart.gaveUp}>{restart.lastEvent}</span></div></div>
      {/if}
    </div>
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
  .c.row { display: flex; gap: 8px; }
  .row { display: flex; align-items: center; gap: 8px; }
  .actions { padding: 4px 0; flex-wrap: wrap; }
  .actions input { flex: 1; min-width: 160px; }
  .warn { color: var(--warn); font-size: 11.5px; }
  .sw { position: relative; display: inline-flex; width: 38px; height: 20px; margin-top: 5px; }
  .sw input { position: absolute; inset: 0; opacity: 0; margin: 0; cursor: pointer; }
  .sw i { width: 38px; height: 20px; border-radius: 99px; background: var(--line-2); position: relative; transition: background .15s; }
  .sw i::after { content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%; background: #cfd5dc; transition: transform .15s; }
  .sw input:checked + i { background: var(--accent); }
  .sw input:checked + i::after { transform: translateX(18px); background: var(--accent-ink); }
</style>
