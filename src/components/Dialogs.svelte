<script lang="ts">
  import { untrack } from "svelte";
  import { api } from "../lib/api";
  import { app, answerFirewall, closeDialog, run, refresh, select, isActive, sharing, toast, cloudStatus } from "../lib/store.svelte";
  import { open as pickPath } from "@tauri-apps/plugin-dialog";
  import Modal from "./Modal.svelte";
  import CloudForm from "./CloudForm.svelte";
  import McVersion from "./McVersion.svelte";
  import type { CloudInput, TestReport } from "../lib/types";

  const d = $derived(app.dialog);
  const target = $derived(d && "id" in d ? app.instances.find((i) => i.id === d.id) ?? null : null);

  // --- nuevo ---
  let nProvider = $state("");
  let nName = $state("");
  let nBranch = $state("public");
  let nCustom = $state("");
  let nVer = $state("");
  let nCopy = $state("");
  let busy = $state(false);
  // --- importar ---
  let iSource = $state("");
  let iNotes = $state<string[]>([]);
  // --- clonar / renombrar ---
  let text = $state("");
  let delFiles = $state(false);
  // --- compartir / pasar a la nube ---
  const emptyCloud = (): CloudInput => ({ provider: "r2", accountId: "", endpoint: "", region: "", bucket: "serverhub", accessKeyId: "", secret: "" });
  let sMode = $state<"cloud" | "syncthing">("cloud");
  let sCloud = $state<CloudInput>(emptyCloud());
  let sReport = $state<TestReport | null>(null);
  let uploadId = $state<string | null>(null);
  const up = $derived(uploadId ? cloudStatus(uploadId) : null);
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
    } else if (cur.kind === "share" || cur.kind === "convert") {
      sMode = "cloud"; sCloud = emptyCloud(); sReport = null; uploadId = null;
    } else if (cur.kind === "import") {
      nProvider = app.providers[0]?.id ?? ""; nName = ""; nBranch = app.providers[0]?.defaultBranch ?? "public"; nCustom = "";
      nCopy = ""; iSource = ""; iNotes = [];
    } else if (cur.kind === "new") {
      nProvider = app.providers[0]?.id ?? ""; nName = ""; nBranch = app.providers[0]?.defaultBranch ?? "public"; nCustom = "";
      nCopy = cur.copyFrom ?? "";
    } else {
      const t = app.instances.find((i) => i.id === cur.id);
      text = cur.kind === "clone" ? `${t?.name ?? ""} (copia)` : t?.name ?? "";
    }
  });
  $effect(() => {
    // al cambiar de juego, se propone su rama por defecto
    const p = app.providers.find((x) => x.id === nProvider);
    if (p && !nCopy && !p.branches.some((b) => b.key === nBranch) && nBranch !== CUSTOM) nBranch = p.defaultBranch;
  });
  $effect(() => {
    // al copiar, la rama por defecto es la del original
    if (nCopy) { const s = app.instances.find((i) => i.id === nCopy); if (s) { const [b, v] = s.branch.split(":"); nBranch = b; nVer = v ?? ""; } }
  });

  $effect(() => {
    // otra rama = otra lista de versiones
    nBranch;
    untrack(() => {
      const src = nCopy ? app.instances.find((i) => i.id === nCopy)?.branch.split(":")[0] : undefined;
      if (src !== nBranch) nVer = "";
    });
  });
  const fullBranch = () => (nBranch === CUSTOM ? nCustom.trim() : nBranch + (nVer ? `:${nVer}` : ""));

  async function guard(fn: () => Promise<void>) {
    busy = true;
    try { await fn(); } finally { busy = false; }
  }
  const create = () => guard(async () => {
    const branch = fullBranch();
    const r = await run(() => api.createInstance(nProvider, nName, branch || prov?.defaultBranch || "public", nCopy || undefined));
    if (r) { await refresh(); select(r.id); closeDialog(); }
  });
  const browse = async (dir: boolean) => {
    const r = await pickPath(dir
      ? { directory: true, title: "Carpeta del mundo o del servidor" }
      : { directory: false, title: "Archivo .zip, .mcworld o .wld", filters: [{ name: "Mundo o copia", extensions: ["zip", "mcworld", "wld"] }] });
    if (typeof r === "string") {
      iSource = r;
      if (!nName.trim()) nName = (r.split(/[\\/]/).pop() ?? "").replace(/\.(zip|mcworld|wld)$/i, "");
    }
  };
  const doImport = () => guard(async () => {
    const branch = fullBranch();
    const r = await run(() => api.importInstance(nProvider, nName, branch || prov?.defaultBranch || "public", iSource.trim()));
    if (!r) return;
    await refresh(); select(r.instance.id);
    if (r.notes.length) { iNotes = r.notes; toast(r.notes.join(" "), "ok"); }
    else toast("Importado. Pulsa «Iniciar» para instalar el servidor y abrir el mundo.", "ok");
    closeDialog();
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
    if (sMode === "syncthing") {
      const r = await run(() => api.shareInstance(d.id), "Servidor compartido. Genera un código en la pestaña Amigos.");
      if (r) { await refresh(); select(r.id); closeDialog(); }
      return;
    }
    const r = await run(() => api.shareInstanceCloud(d.id, sCloud));
    if (!r) return;
    await refresh(); select(r.id);
    uploadId = r.id;
    const ok = await run(() => api.cloudUploadWorld(r.id), "Mundo subido a la nube. Genera un código en la pestaña Amigos.");
    uploadId = null;
    if (ok === undefined) toast("El servidor ya está compartido, pero la subida falló. Reintenta desde la pestaña Amigos.");
    closeDialog();
  });
  const convert = () => guard(async () => {
    if (!d || d.kind !== "convert") return;
    const r = await run(() => api.cloudConvert(d.id, sCloud));
    if (!r) return;
    await refresh();
    uploadId = r.id;
    const ok = await run(() => api.cloudUploadWorld(r.id), "Mundo subido a la nube. Genera un código nuevo para tus amigos.");
    uploadId = null;
    if (ok === undefined) toast("El grupo ya usa la nube, pero la subida falló. Reintenta desde la pestaña Amigos.");
    closeDialog();
  });
  const join = () => guard(async () => {
    if (jName.trim() && jName.trim() !== sharing.deviceName) {
      if ((await run(() => api.setDeviceName(jName))) === undefined) return;
    }
    const r = await run(() => api.joinGroup(jCode));
    if (r) {
      await refresh(); select(r.id); closeDialog();
      toast(jCode.trim().startsWith("SH2-")
        ? "Te has unido. Pulsa «Iniciar» para descargar el mundo de la nube."
        : "Te has unido. Cuando el dueño te acepte, el mundo empezará a descargarse.", "ok");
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
      <label class="field"><span class="lbl">{prov?.steamAppId ? "Rama" : "Tipo de servidor"}</span>
        <select bind:value={nBranch}>
          {#each prov?.branches ?? [] as b}<option value={b.key}>{b.label}</option>{/each}
          {#if prov?.steamAppId}<option value={CUSTOM}>Otra rama…</option>{/if}
        </select>
        {#if nBranch === CUSTOM}<input type="text" class="mono" bind:value={nCustom} placeholder="nombre de la rama" />{/if}
        {#if nCopy && prov && nBranch !== app.instances.find((i) => i.id === nCopy)?.branch}
          <span class="notice small">Los mundos copiados pueden no ser compatibles con otra rama.</span>
        {/if}
      </label>
      <McVersion provider={nProvider} base={nBranch} bind:value={nVer} />
      {#if prov?.needsEula}
        <span class="notice small">Al crear un servidor de Minecraft aceptas el
          EULA de Minecraft (aka.ms/MinecraftEULA). ServerHub lo marca por ti al iniciar.
          {#if prov.id === "minecraft"}Si hace falta Java, se descarga solo (Temurin).{/if}</span>
      {/if}
      <div class="foot">
        <button type="button" onclick={closeDialog}>Cancelar</button>
        <button class="primary" disabled={busy || !nName.trim() || !nProvider}>{busy ? "Creando…" : "Crear"}</button>
      </div>
    </form>
  </Modal>
{:else if d?.kind === "import"}
  <Modal title="Importar mundo o servidor" onclose={closeDialog}>
    <form class="f" onsubmit={(e) => { e.preventDefault(); doImport(); }}>
      <label class="field"><span class="lbl">Juego</span>
        <select bind:value={nProvider}>{#each app.providers as p}<option value={p.id}>{p.displayName}</option>{/each}</select>
      </label>
      <div class="field"><span class="lbl">Qué importar</span>
        <input type="text" class="mono" bind:value={iSource} placeholder="Carpeta o archivo .zip" />
        <div class="row">
          <button type="button" onclick={() => browse(true)}>Elegir carpeta…</button>
          <button type="button" onclick={() => browse(false)}>Elegir .zip / .wld…</button>
        </div>
        <span class="hint">Un mundo suelto o un servidor completo (con su configuración, plugins o mods). Se copia: lo original no se toca.
          {#if nProvider === "terraria"}Para Terraria basta el archivo .wld.{/if}
          {#if nProvider === "zomboid"}Para Zomboid, la carpeta que contiene «Server» y «Saves» (normalmente ~/Zomboid).{/if}</span>
      </div>
      <label class="field"><span class="lbl">Nombre</span>
        <input type="text" bind:value={nName} placeholder="Mi servidor" /></label>
      <label class="field"><span class="lbl">{prov?.steamAppId ? "Rama" : "Tipo de servidor"}</span>
        <select bind:value={nBranch}>
          {#each prov?.branches ?? [] as b}<option value={b.key}>{b.label}</option>{/each}
          {#if prov?.steamAppId}<option value={CUSTOM}>Otra rama…</option>{/if}
        </select>
        {#if nBranch === CUSTOM}<input type="text" class="mono" bind:value={nCustom} placeholder="nombre de la rama" />{/if}
        <span class="hint">Usa la misma versión del mundo o una más nueva: un servidor más viejo no abre mundos de uno más nuevo.</span>
      </label>
      <McVersion provider={nProvider} base={nBranch} bind:value={nVer} />
      {#if prov?.needsEula}
        <span class="notice small">Al importar un servidor de Minecraft aceptas el EULA de Minecraft (aka.ms/MinecraftEULA).</span>
      {/if}
      <div class="foot">
        <button type="button" onclick={closeDialog}>Cancelar</button>
        <button class="primary" disabled={busy || !nName.trim() || !iSource.trim()}>{busy ? "Importando…" : "Importar"}</button>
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
  <Modal title={`Compartir «${target?.name ?? ""}» con amigos`} onclose={() => !uploadId && closeDialog()} width={500}>
    <div class="f">
      <p class="p">Tus amigos podrán prender este servidor en su PC y tú en el tuyo, siempre de uno en uno, con el mismo mundo.</p>
      {#if uploadId}
        <div class="up"><div class="bar"><div style="width:{up?.percent ?? 0}%"></div></div>
          <span class="small">{up?.message || "Preparando la subida…"}</span>
          <span class="hint">No cierres ServerHub hasta que termine.</span></div>
      {:else}
        <div class="modes">
          <label class="mode" class:on={sMode === "cloud"}><input type="radio" bind:group={sMode} value="cloud" />
            <span><b>Nube (recomendado)</b><br /><span class="dim small">El mundo vive en un almacenamiento en la nube (gratis con Cloudflare R2): siempre disponible aunque nadie tenga el PC encendido, y solo uno hospeda a la vez.</span></span></label>
          <label class="mode" class:on={sMode === "syncthing"}><input type="radio" bind:group={sMode} value="syncthing" />
            <span><b>Solo Syncthing</b><br /><span class="dim small">Sincronización directa entre vuestros PCs, sin cuenta. Hace falta que haya alguien conectado para recibir el mundo.</span></span></label>
        </div>
        {#if sMode === "cloud"}
          <CloudForm bind:value={sCloud} bind:report={sReport} />
        {/if}
        <p class="p dim">Si el servidor usa una carpeta propia de ServerHub, se comparte tal cual. Si usa otra (por ejemplo ~/Zomboid),
          se crea una copia «{target?.name} (compartido)» y el original no se toca.</p>
      {/if}
      <div class="foot">
        <button onclick={closeDialog} disabled={!!uploadId}>Cancelar</button>
        <button class="primary" disabled={busy || !!uploadId || (!!target && isActive(target.status)) || (sMode === "cloud" && !sReport?.ok)} onclick={share}>
          {busy ? (sMode === "cloud" ? "Subiendo mundo…" : "Compartiendo…") : sMode === "cloud" ? "Compartir y subir mundo" : "Compartir"}</button>
      </div>
      {#if sMode === "cloud" && !sReport?.ok && !uploadId}<span class="hint">Pulsa «Probar conexión»: hasta que funcione no se puede compartir.</span>{/if}
    </div>
  </Modal>
{:else if d?.kind === "convert"}
  <Modal title={`Pasar «${target?.name ?? ""}» a la nube`} onclose={() => !uploadId && closeDialog()} width={500}>
    <div class="f">
      <p class="p">El grupo dejará de usar Syncthing y su mundo se subirá a la nube. Tus archivos locales se conservan.</p>
      <div class="notice small">Tus amigos tendrán que salir del grupo y volver a unirse con el código nuevo (SH2) que generes después.</div>
      {#if uploadId}
        <div class="up"><div class="bar"><div style="width:{up?.percent ?? 0}%"></div></div>
          <span class="small">{up?.message || "Preparando la subida…"}</span></div>
      {:else}
        <CloudForm bind:value={sCloud} bind:report={sReport} />
      {/if}
      <div class="foot">
        <button onclick={closeDialog} disabled={!!uploadId}>Cancelar</button>
        <button class="primary" disabled={busy || !!uploadId || (!!target && isActive(target.status)) || !sReport?.ok} onclick={convert}>
          {busy ? "Subiendo mundo…" : "Pasar a la nube y subir mundo"}</button>
      </div>
    </div>
  </Modal>
{:else if d?.kind === "join"}
  <Modal title="Unirse con un código" onclose={closeDialog}>
    <form class="f" onsubmit={(e) => { e.preventDefault(); join(); }}>
      <label class="field"><span class="lbl">Código de invitación</span>
        <textarea class="mono" rows="3" bind:value={jCode} placeholder="SH1-… o SH2-…"></textarea></label>
      <label class="field"><span class="lbl">Tu nombre</span>
        <input type="text" bind:value={jName} placeholder="Cómo te ven tus amigos" /></label>
      <span class="hint">{jCode.trim().startsWith("SH2-")
        ? "Se instalará el servidor si hace falta; el mundo se descargará de la nube la primera vez que pulses «Iniciar»."
        : "Se instalará el servidor si hace falta y se descargará el mundo cuando el dueño te acepte."}</span>
      <div class="foot">
        <button type="button" onclick={closeDialog}>Cancelar</button>
        <button class="primary" disabled={busy || !jCode.trim()}>{busy ? "Uniéndose…" : "Unirse"}</button>
      </div>
    </form>
  </Modal>
{:else if d?.kind === "firewall"}
  <Modal title="Firewall de Windows" onclose={closeDialog}>
    <div class="f">
      <p class="p">Para que tus amigos puedan entrar, Windows necesita permitir el servidor. Se pedirá permiso de administrador una sola vez.</p>
      <div class="foot">
        <button onclick={() => answerFirewall(false)}>Continuar sin permitir</button>
        <button class="primary" onclick={() => answerFirewall(true)}>Permitir y continuar</button>
      </div>
    </div>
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
  .modes { display: grid; gap: 8px; }
  .mode { display: flex; gap: 10px; align-items: flex-start; border: 1px solid var(--line-2); border-radius: 8px; padding: 8px 10px; cursor: pointer; }
  .mode.on { border-color: var(--accent); }
  .mode input { width: auto; margin-top: 3px; }
  .up { display: grid; gap: 6px; }
  .bar { height: 6px; background: var(--line); border-radius: 99px; overflow: hidden; }
  .bar div { height: 100%; background: var(--accent); transition: width .2s; }
</style>
