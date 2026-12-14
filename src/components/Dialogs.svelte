<script lang="ts">
  import { api } from "../lib/api";
  import { app, closeDialog, run, refresh, select, isActive, sharing, toast } from "../lib/store.svelte";
  import Modal from "./Modal.svelte";

  const d = $derived(app.dialog);
  const target = $derived(d && "id" in d ? app.instances.find((i) => i.id === d.id) ?? null : null);

  // --- nuevo ---
  let nProvider = $state("");
  let nName = $state("");
  let nBranch = $state("public");
  let nCustom = $state("");
  let nCopy = $state("");
  let busy = $state(false);
  // --- clonar / renombrar ---
  let text = $state("");
  let delFiles = $state(false);
  // --- unirse ---
  let jCode = $state("");
  let jName = $state("");

  const prov = $derived(app.providers.find((p) => p.id === nProvider));
  const copyable = $derived(app.instances.filter((i) => i.provider === nProvider));
  const CUSTOM = "__custom";

  $effect(() => {
    // reinicia el formulario al abrir un diálogo distinto
    const cur = app.dialog;
    if (!cur) return;
    busy = false; delFiles = false;
    if (cur.kind === "join") {
      jCode = ""; jName = sharing.deviceName;
    } else if (cur.kind === "share") {
      // sin campos
    } else if (cur.kind === "new") {
      nProvider = app.providers[0]?.id ?? ""; nName = ""; nBranch = "public"; nCustom = "";
      nCopy = cur.copyFrom ?? "";
    } else {
      const t = app.instances.find((i) => i.id === cur.id);
      text = cur.kind === "clone" ? `${t?.name ?? ""} (copia)` : t?.name ?? "";
    }
  });
  $effect(() => {
    // al copiar, la rama por defecto es la del original
    if (nCopy) { const s = app.instances.find((i) => i.id === nCopy); if (s) nBranch = s.branch; }
  });

  async function guard(fn: () => Promise<void>) {
    busy = true;
    try { await fn(); } finally { busy = false; }
  }
  const create = () => guard(async () => {
    const branch = nBranch === CUSTOM ? nCustom.trim() : nBranch;
    const r = await run(() => api.createInstance(nProvider, nName, branch || "public", nCopy || undefined));
    if (r) { await refresh(); select(r.id); closeDialog(); }
  });
  const clone = () => guard(async () => {
    if (!d || d.kind !== "clone") return;
    const r = await run(() => api.cloneInstance(d.id, text));
    if (r) { await refresh(); select(r.id); closeDialog(); }
  });
  const rename = () => guard(async () => {
    if (!d || d.kind !== "rename") return;
    if ((await run(() => api.renameInstance(d.id, text))) !== undefined) { await refresh(); closeDialog(); }
  });
  const share = () => guard(async () => {
    if (!d || d.kind !== "share") return;
    const r = await run(() => api.shareInstance(d.id), "Servidor compartido. Genera un código en la pestaña Amigos.");
    if (r) { await refresh(); select(r.id); closeDialog(); }
  });
  const join = () => guard(async () => {
    if (jName.trim() && jName.trim() !== sharing.deviceName) {
      if ((await run(() => api.setDeviceName(jName))) === undefined) return;
    }
    const r = await run(() => api.joinGroup(jCode));
    if (r) {
      await refresh(); select(r.id); closeDialog();
      toast("Te has unido. Cuando el dueño te acepte, el mundo empezará a descargarse.", "ok");
    }
  });
  const del = () => guard(async () => {
    if (!d || d.kind !== "delete") return;
    if ((await run(() => api.deleteInstance(d.id, delFiles))) !== undefined) { await refresh(); closeDialog(); }
  });
</script>

{#if d?.kind === "new"}
  <Modal title="Nuevo servidor" onclose={closeDialog}>
    <form class="f" onsubmit={(e) => { e.preventDefault(); create(); }}>
      {#if app.providers.length > 1}
        <label class="field"><span class="lbl">Juego</span>
          <select bind:value={nProvider}>{#each app.providers as p}<option value={p.id}>{p.displayName}</option>{/each}</select>
        </label>
      {:else}
        <div class="row"><span class="dim">Juego</span><b>{prov?.displayName}</b></div>
      {/if}
      <label class="field"><span class="lbl">Nombre</span>
        <input type="text" bind:value={nName} placeholder="Mi servidor" /></label>
      <label class="field"><span class="lbl">Punto de partida</span>
        <select bind:value={nCopy}>
          <option value="">Servidor vacío (configuración nueva)</option>
          {#each copyable as i}<option value={i.id}>Copiar de «{i.name}»</option>{/each}
        </select>
        {#if nCopy}<span class="hint">Se copian ajustes y mundos del original. Los puertos se reasignan.</span>{/if}
      </label>
      <label class="field"><span class="lbl">Rama</span>
        <select bind:value={nBranch}>
          {#each prov?.branches ?? [] as b}<option value={b.key}>{b.label}</option>{/each}
          <option value={CUSTOM}>Otra rama…</option>
        </select>
        {#if nBranch === CUSTOM}<input type="text" class="mono" bind:value={nCustom} placeholder="nombre de la rama" />{/if}
        {#if nCopy && prov && nBranch !== app.instances.find((i) => i.id === nCopy)?.branch}
          <span class="notice small">Los mundos copiados pueden no ser compatibles con otra rama.</span>
        {/if}
      </label>
      <div class="foot">
        <button type="button" onclick={closeDialog}>Cancelar</button>
        <button class="primary" disabled={busy || !nName.trim() || !nProvider}>{busy ? "Creando…" : "Crear"}</button>
      </div>
    </form>
  </Modal>
{:else if d?.kind === "clone" || d?.kind === "rename"}
  <Modal title={d.kind === "clone" ? `Clonar «${target?.name ?? ""}»` : "Renombrar servidor"} onclose={closeDialog}>
    <form class="f" onsubmit={(e) => { e.preventDefault(); d.kind === "clone" ? clone() : rename(); }}>
      <label class="field"><span class="lbl">Nombre</span><input type="text" bind:value={text} /></label>
      {#if d.kind === "clone"}<span class="hint">Copia ajustes y mundos con puertos nuevos. El original no se modifica.</span>{/if}
      <div class="foot">
        <button type="button" onclick={closeDialog}>Cancelar</button>
        <button class="primary" disabled={busy || !text.trim()}>{d.kind === "clone" ? "Clonar" : "Guardar"}</button>
      </div>
    </form>
  </Modal>
{:else if d?.kind === "share"}
  <Modal title={`Compartir «${target?.name ?? ""}» con amigos`} onclose={closeDialog}>
    <div class="f">
      <p class="p">Tus amigos podrán prender este servidor en su PC y tú en el tuyo, siempre de uno en uno, con el mismo mundo.</p>
      <p class="p dim">Si el servidor usa una carpeta propia de ServerHub, se comparte tal cual. Si usa otra (por ejemplo ~/Zomboid),
        se crea una copia «{target?.name} (compartido)» y el original no se toca.</p>
      <div class="foot">
        <button onclick={closeDialog}>Cancelar</button>
        <button class="primary" disabled={busy || (!!target && isActive(target.status))} onclick={share}>{busy ? "Compartiendo…" : "Compartir"}</button>
      </div>
    </div>
  </Modal>
{:else if d?.kind === "join"}
  <Modal title="Unirse con un código" onclose={closeDialog}>
    <form class="f" onsubmit={(e) => { e.preventDefault(); join(); }}>
      <label class="field"><span class="lbl">Código de invitación</span>
        <textarea class="mono" rows="3" bind:value={jCode} placeholder="SH1-…"></textarea></label>
      <label class="field"><span class="lbl">Tu nombre</span>
        <input type="text" bind:value={jName} placeholder="Cómo te ven tus amigos" /></label>
      <span class="hint">Se instalará el servidor si hace falta y se descargará el mundo cuando el dueño te acepte.</span>
      <div class="foot">
        <button type="button" onclick={closeDialog}>Cancelar</button>
        <button class="primary" disabled={busy || !jCode.trim()}>{busy ? "Uniéndose…" : "Unirse"}</button>
      </div>
    </form>
  </Modal>
{:else if d?.kind === "delete"}
  <Modal title={`Eliminar «${target?.name ?? ""}»`} onclose={closeDialog}>
    <div class="f">
      {#if target && isActive(target.status)}
        <div class="notice">Detén el servidor antes de eliminarlo.</div>
      {/if}
      <p class="p">Se quitará de la lista de ServerHub.</p>
      <label class="row"><input type="checkbox" bind:checked={delFiles} style="width:auto" />
        <span>Borrar también sus archivos (mundos y configuración creados por ServerHub)</span></label>
      <span class="hint">La instalación original del juego y tu carpeta ~/Zomboid nunca se borran.</span>
      <div class="foot">
        <button onclick={closeDialog}>Cancelar</button>
        <button class="danger" disabled={busy} onclick={del}>Eliminar</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .f { display: grid; gap: 12px; }
  .p { margin: 0; }
  .foot { display: flex; justify-content: flex-end; gap: 8px; margin-top: 4px; }
</style>
