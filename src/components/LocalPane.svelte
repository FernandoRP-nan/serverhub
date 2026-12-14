<script lang="ts">
  import { api } from "../lib/api";
  import { run, refreshOne } from "../lib/store.svelte";
  import type { InstanceInfo } from "../lib/types";

  let { inst, locked, count = $bindable(0) }: { inst: InstanceInfo; locked: boolean; count?: number } = $props();

  // svelte-ignore state_referenced_locally
  let adminPw = $state(inst.adminPassword);
  // svelte-ignore state_referenced_locally
  let autoUpd = $state(inst.autoUpdateOnStart);
  // svelte-ignore state_referenced_locally
  let extra = $state(inst.extraArgsText);
  // svelte-ignore state_referenced_locally
  let mem = $state(inst.memoryGb ?? 0);
  // svelte-ignore state_referenced_locally
  let official = $state(inst.useOfficialScript ?? false);
  let showAdmin = $state(false);

  const memOptions = $derived(Array.from({ length: Math.max(1, Math.min(inst.totalRamGb, 64)) }, (_, i) => i + 1));
  const memEffective = $derived(mem > 0 ? mem : inst.autoMemoryGb);
  const memTooHigh = $derived(memEffective * 4 > inst.totalRamGb * 3);
  const weakPw = $derived(adminPw.length < 8 || /^\d+$/.test(adminPw));

  $effect(() => {
    count =
      +(mem !== (inst.memoryGb ?? 0)) + +(official !== (inst.useOfficialScript ?? false)) +
      +(adminPw !== inst.adminPassword) + +(autoUpd !== inst.autoUpdateOnStart) + +(extra.trim() !== inst.extraArgsText);
  });

  function genPw() {
    const abc = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    const r = crypto.getRandomValues(new Uint32Array(16));
    adminPw = Array.from(r, (n) => abc[n % abc.length]).join("");
    showAdmin = true;
  }

  export function revert() {
    adminPw = inst.adminPassword; autoUpd = inst.autoUpdateOnStart; extra = inst.extraArgsText;
    mem = inst.memoryGb ?? 0; official = inst.useOfficialScript ?? false;
  }

  export async function save(): Promise<boolean> {
    if (count === 0) return true;
    const args = await run(() => api.parseArgs(extra));
    if (!args) return false;
    const ok = await run(() => api.updateInstanceSettings(inst.id,
      { adminPassword: adminPw, autoUpdateOnStart: autoUpd, extraArgs: args, memoryGb: mem, useOfficialScript: official }));
    if (ok === undefined) return false;
    await refreshOne(inst.id);
    return true;
  }
</script>

<div class="pane">
  <div class="head"><h2>Esta PC</h2><span class="badge">solo en esta PC</span></div>

  <div class="rows">
    <div class="r">
      <div class="l">Contraseña de administrador</div>
      <div class="c">
        <div class="row">
          <input class="grow" type={showAdmin ? "text" : "password"} disabled={locked} bind:value={adminPw} autocomplete="off" />
          <button type="button" class="ghost" onclick={() => (showAdmin = !showAdmin)}>{showAdmin ? "Ocultar" : "Ver"}</button>
        </div>
        {#if weakPw}
          <div class="weak">Contraseña débil (menos de 8 caracteres o solo números).
            <button type="button" class="ghost" disabled={locked} onclick={genPw}>Generar segura</button></div>
        {/if}
      </div>
    </div>

    <div class="r">
      <div class="l">Actualizar al iniciar</div>
      <div class="c">
        <label class="sw"><input type="checkbox" disabled={locked} bind:checked={autoUpd} /><i></i></label>
      </div>
    </div>

    <div class="r">
      <div class="l">Memoria del servidor<div class="sub">de {inst.totalRamGb} GB</div></div>
      <div class="c">
        <select disabled={locked || official} bind:value={mem}>
          <option value={0}>Automático ({inst.autoMemoryGb} GB)</option>
          {#each memOptions as n}<option value={n}>{n} GB</option>{/each}
        </select>
        {#if official}<div class="hint">Con el script oficial la memoria la fija el propio script.</div>
        {:else if memTooHigh}<div class="weak">Es más del 75 % de la RAM: el servidor podría no arrancar.</div>{/if}
      </div>
    </div>

    <div class="r">
      <div class="l">Usar el script oficial<div class="sub">Avanzado: solo si el arranque directo da problemas</div></div>
      <div class="c">
        <label class="sw"><input type="checkbox" disabled={locked} bind:checked={official} /><i></i></label>
      </div>
    </div>

    <div class="r">
      <div class="l">Argumentos extra<div class="sub">La memoria (-Xmx/-Xms) se ignora aquí</div></div>
      <div class="c"><input type="text" class="mono" disabled={locked} bind:value={extra} placeholder="-debug" /></div>
    </div>
  </div>
</div>

<style>
  .pane { display: flex; flex-direction: column; gap: 6px; }
  .head { display: flex; align-items: center; gap: 10px; padding: 2px 0 6px; }
  h2 { margin: 0; font-size: 14px; font-weight: 650; }
  .badge { font-size: 10.5px; color: var(--faint); border: 1px solid var(--line-2); border-radius: 99px; padding: 0 8px; }
  .rows { display: flex; flex-direction: column; }
  .r { display: flex; align-items: flex-start; gap: 16px; padding: 8px 4px; border-bottom: 1px solid var(--line); }
  .l { flex: 1; min-width: 0; padding-top: 5px; }
  .sub { color: var(--faint); font-size: 11.5px; }
  .c { width: 320px; flex: none; display: grid; gap: 4px; }
  .weak { font-size: 11.5px; color: var(--warn); display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  .weak button { padding: 0 6px; font-size: 11.5px; color: var(--accent); }
  .sw { position: relative; display: inline-flex; width: 38px; height: 20px; margin-top: 5px; }
  .sw input { position: absolute; inset: 0; opacity: 0; margin: 0; cursor: pointer; }
  .sw i { width: 38px; height: 20px; border-radius: 99px; background: var(--line-2); position: relative; transition: background .15s; }
  .sw i::after { content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%; background: #cfd5dc; transition: transform .15s; }
  .sw input:checked + i { background: var(--accent); }
  .sw input:checked + i::after { transform: translateX(18px); background: var(--accent-ink); }
  .sw input:disabled + i { opacity: .5; }
</style>
