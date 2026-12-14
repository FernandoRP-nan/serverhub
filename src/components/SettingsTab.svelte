<script lang="ts">
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import { run, isActive, providerOf, refreshOne } from "../lib/store.svelte";
  import type { InstanceInfo } from "../lib/types";

  let { inst }: { inst: InstanceInfo } = $props();
  const defs = $derived(providerOf(inst)?.settings ?? []);
  const locked = $derived(isActive(inst.status));

  let orig = $state<Record<string, string>>({});
  let form = $state<Record<string, string>>({});
  let show = $state<Record<string, boolean>>({});
  // svelte-ignore state_referenced_locally
  let adminPw = $state(inst.adminPassword);
  // svelte-ignore state_referenced_locally
  let autoUpd = $state(inst.autoUpdateOnStart);
  // svelte-ignore state_referenced_locally
  let extra = $state(inst.extraArgsText);
  let showAdmin = $state(false);
  let saving = $state(false);

  async function load() {
    const v = await run(() => api.getSettings(inst.id));
    if (v) { orig = { ...v }; form = { ...v }; }
  }
  onMount(load);

  const dirty = $derived(
    defs.some((d) => (form[d.key] ?? "") !== (orig[d.key] ?? "")) ||
    adminPw !== inst.adminPassword || autoUpd !== inst.autoUpdateOnStart ||
    extra.trim() !== inst.extraArgsText);

  const weakPw = $derived(adminPw.length < 8 || /^\d+$/.test(adminPw));
  function genPw() {
    const abc = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    const r = crypto.getRandomValues(new Uint32Array(16));
    adminPw = Array.from(r, (n) => abc[n % abc.length]).join("");
    showAdmin = true;
  }

  async function save() {
    saving = true;
    const args = await run(() => api.parseArgs(extra));
    if (!args) { saving = false; return; }
    const changed: Record<string, string> = {};
    for (const d of defs) if ((form[d.key] ?? "") !== (orig[d.key] ?? "")) changed[d.key] = form[d.key] ?? "";
    let ok = true;
    if (Object.keys(changed).length) ok = (await run(() => api.setSettings(inst.id, changed))) !== undefined;
    if (ok) {
      ok = (await run(() => api.updateInstanceSettings(inst.id,
        { adminPassword: adminPw, autoUpdateOnStart: autoUpd, extraArgs: args }))) !== undefined;
    }
    saving = false;
    if (ok) {
      await refreshOne(inst.id);
      await load();
    }
  }
  function revert() {
    form = { ...orig }; adminPw = inst.adminPassword; autoUpd = inst.autoUpdateOnStart; extra = inst.extraArgsText;
  }
</script>

<div class="wrap">
  {#if locked}
    <div class="notice">Detén el servidor para editar los ajustes. Los cambios se aplican al siguiente arranque.</div>
  {/if}

  <h3>Servidor</h3>
  <div class="grid">
    {#each defs as d (d.key)}
      <label class="field">
        <span class="lbl">{d.label}</span>
        {#if d.kind.type === "bool"}
          <span class="switch">
            <input type="checkbox" disabled={locked} checked={form[d.key] === "true"}
              onchange={(e) => (form[d.key] = e.currentTarget.checked ? "true" : "false")} />
            <i></i><span>{form[d.key] === "true" ? "Activado" : "Desactivado"}</span>
          </span>
        {:else if d.kind.type === "select"}
          <select disabled={locked} bind:value={form[d.key]}>
            {#each d.kind.options as o}<option value={o.value}>{o.label}</option>{/each}
          </select>
        {:else if d.kind.type === "password"}
          <span class="row">
            <input class="grow" type={show[d.key] ? "text" : "password"} disabled={locked} bind:value={form[d.key]} autocomplete="off" />
            <button type="button" class="ghost" onclick={() => (show[d.key] = !show[d.key])}>{show[d.key] ? "Ocultar" : "Ver"}</button>
          </span>
        {:else if d.kind.type === "number"}
          <input type="number" class="mono" disabled={locked} bind:value={form[d.key]} />
        {:else}
          <input type="text" disabled={locked} bind:value={form[d.key]} />
        {/if}
        {#if d.help}<span class="hint">{d.help}</span>{/if}
      </label>
    {/each}
  </div>

  <h3>Instancia</h3>
  <div class="grid">
    <label class="field">
      <span class="lbl">Contraseña de administrador</span>
      <span class="row">
        <input class="grow" type={showAdmin ? "text" : "password"} disabled={locked} bind:value={adminPw} autocomplete="off" />
        <button type="button" class="ghost" onclick={() => (showAdmin = !showAdmin)}>{showAdmin ? "Ocultar" : "Ver"}</button>
      </span>
      {#if weakPw}
        <span class="weak">Contraseña débil (menos de 8 caracteres o solo números).
          <button type="button" class="ghost" disabled={locked} onclick={genPw}>Generar segura</button></span>
      {/if}
    </label>
    <label class="field">
      <span class="lbl">Actualizar al iniciar</span>
      <span class="switch">
        <input type="checkbox" disabled={locked} bind:checked={autoUpd} /><i></i>
        <span>{autoUpd ? "Buscar y aplicar actualizaciones antes de arrancar" : "No actualizar automáticamente"}</span>
      </span>
    </label>
    <label class="field wide">
      <span class="lbl">Argumentos extra</span>
      <input type="text" class="mono" disabled={locked} bind:value={extra} placeholder="-Xmx8g -debug" />
      <span class="hint">Separados por espacios; usa comillas para valores con espacios (\"a b\" o 'a b').</span>
    </label>
  </div>

  <div class="foot">
    <button onclick={revert} disabled={!dirty || saving}>Descartar</button>
    <button class="primary" onclick={save} disabled={!dirty || locked || saving}>{saving ? "Guardando…" : "Guardar cambios"}</button>
  </div>
</div>

<style>
  .wrap { flex: 1; overflow-y: auto; padding: 14px 22px 0; display: flex; flex-direction: column; gap: 12px; }
  h3 { margin: 6px 0 0; font-size: 11.5px; text-transform: uppercase; letter-spacing: .08em; color: var(--faint); font-weight: 650; }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(300px, 1fr)); gap: 14px 22px; }
  .weak { font-size: 11.5px; color: var(--warn); display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  .weak button { padding: 0 6px; font-size: 11.5px; color: var(--accent); }
  .wide { grid-column: 1 / -1; }
  .switch { display: inline-flex; align-items: center; gap: 10px; position: relative; min-height: 31px; }
  .switch input { position: absolute; opacity: 0; width: 38px; height: 20px; margin: 0; cursor: pointer; }
  .switch i { width: 38px; height: 20px; border-radius: 99px; background: var(--line-2); position: relative; flex: none; transition: background .15s; }
  .switch i::after { content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%; background: #cfd5dc; transition: transform .15s; }
  .switch input:checked + i { background: var(--accent); }
  .switch input:checked + i::after { transform: translateX(18px); background: var(--accent-ink); }
  .switch input:disabled + i { opacity: .5; }
  .switch span { color: var(--dim); font-size: 12px; }
  .foot { position: sticky; bottom: 0; margin: auto -22px 0; padding: 12px 22px; background: linear-gradient(transparent, var(--bg) 30%);
    display: flex; justify-content: flex-end; gap: 8px; }
</style>
