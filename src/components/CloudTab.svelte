<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { api } from "../lib/api";
  import { run, sharing, cloudStatus, toast, refresh, refreshOne, ago } from "../lib/store.svelte";
  import CloudForm from "./CloudForm.svelte";
  import JoinCard from "./JoinCard.svelte";
  import { events } from "../lib/api";
  import type { CloudInput, ConnMode, InstanceInfo, MemberView, TestReport, VersionInfo } from "../lib/types";

  let { inst }: { inst: InstanceInfo } = $props();
  const sh = $derived(inst.shared ?? null);
  const cs = $derived(cloudStatus(inst.id));
  const owner = $derived(sh?.role === "owner");
  const running = $derived(inst.status !== "stopped" && inst.status !== "crashed" && inst.status !== "updateFailed");
  const working = $derived(!!cs && (cs.phase === "pulling" || cs.phase === "pushing" || cs.phase === "acquiring"));
  const locked = $derived(running || working || !!cs?.hosting);

  let name = $state(sharing.deviceName);
  let nameEdited = false;
  $effect(() => { if (!nameEdited) name = sharing.deviceName; });
  const saveName = async () => {
    if ((await run(() => api.setDeviceName(name), "Nombre guardado")) !== undefined) nameEdited = false;
  };

  let busy = $state(false);
  let code = $state("");
  const gen = async () => { busy = true; code = (await run(() => api.createInvite(inst.id))) ?? ""; busy = false; };
  const copy = async () => {
    try { await navigator.clipboard.writeText(code); toast("Código copiado", "ok"); }
    catch { toast("No se pudo copiar: selecciona el texto y cópialo a mano"); }
  };
  // miembros: se actualizan cada minuto mientras esta pestaña está abierta
  onMount(() => {
    const t = () => api.cloudRefreshMembers(inst.id).catch(() => {});
    t();
    const h = setInterval(t, 60_000);
    return () => clearInterval(h);
  });
  const statusText = (m: MemberView) =>
    m.status === "hosting" ? "Hospedando" : m.status === "online" ? "En línea" : `Desconectado · visto ${ago(m.lastSeen)}`;
  const removeMember = async (m: MemberView) => {
    if (!confirm(`Quitar a ${m.name} de la lista de miembros?\n\nNo le quita el acceso a la nube: para quitar acceso de verdad, crea un token nuevo en Cloudflare y comparte un código nuevo.`)) return;
    await run(() => api.cloudRemoveMember(inst.id, m.deviceId), `${m.name} quitado de la lista`);
    await api.cloudRefreshMembers(inst.id).catch(() => {});
  };
  const forceRelease = async (msg: string) => {
    if (!confirm(msg)) return;
    busy = true;
    await run(() => api.cloudForceRelease(inst.id), "Servidor liberado");
    busy = false;
  };
  // túnel (playit.gg)
  const tv = $derived(cs?.tunnel ?? null);
  let pairing = $state(false);
  let pairMsg = $state("");
  let pairUrl = $state<string | null>(null);
  let unlisten: (() => void) | null = null;
  onMount(() => {
    events.onTunnelPair((e) => { if (e.id === inst.id) { pairMsg = e.message; pairUrl = e.url ?? pairUrl; } }).then((u) => (unlisten = u));
  });
  onDestroy(() => unlisten?.());
  let pairError = $state("");
  const pair = async () => {
    pairing = true; pairMsg = "Iniciando…"; pairUrl = null; pairError = "";
    try {
      await api.tunnelPair(inst.id);
      toast("Túnel listo", "ok");
    } catch (e) {
      pairError = String(e);
    }
    pairing = false; pairMsg = ""; pairUrl = null;
    await api.cloudRefresh(inst.id).catch(() => {});
  };
  const cancelPair = () => api.tunnelCancelPair(inst.id);
  const unlink = async () => {
    if (!confirm("Se quitará el túnel de este grupo (la cuenta de playit no se borra). Tus amigos volverán a la conexión directa. ¿Continuar?")) return;
    await run(() => api.tunnelUnlink(inst.id), "Túnel desvinculado");
  };
  const setMode = async (e: Event) => {
    const mode = (e.currentTarget as HTMLSelectElement).value as ConnMode;
    if ((await run(() => api.tunnelSetMode(inst.id, mode))) !== undefined) await refreshOne(inst.id);
  };
  const copyText = async (t: string) => {
    try { await navigator.clipboard.writeText(t); toast("Copiado", "ok"); }
    catch { toast("No se pudo copiar: selecciona el texto y cópialo a mano"); }
  };
  const staleOther = $derived(!!cs?.host && !cs.host.isMe && cs.host.stale);
  const oldOwn = $derived(!!cs?.host?.isMe && !cs.hosting && !running);

  const upload = async () => {
    busy = true;
    await run(() => api.cloudUploadWorld(inst.id), "Mundo subido a la nube");
    busy = false;
  };
  const retry = async () => { busy = true; await run(() => api.cloudRetryPush(inst.id)); busy = false; };
  const check = async () => {
    busy = true;
    const g = await run(() => api.cloudCheckNow(inst.id));
    busy = false;
    if (g === undefined) return;
    toast(g == null ? "Ya tienes la última versión" : `Actualizado a la versión ${g}`, "ok");
  };
  const autoPull = $derived(sh?.autoPull !== false);
  const setAutoPull = async (e: Event) => {
    const on = (e.currentTarget as HTMLInputElement).checked;
    if ((await run(() => api.cloudSetAutoPull(inst.id, on))) !== undefined) await refreshOne(inst.id);
  };

  // credenciales
  let editing = $state(false);
  let input = $state<CloudInput>({ provider: "r2", accountId: "", endpoint: "", region: "", bucket: "serverhub", accessKeyId: "", secret: "" });
  let report = $state<TestReport | null>(null);
  const saveCfg = async () => {
    busy = true;
    if ((await run(() => api.cloudSaveConfig(inst.id, input), "Credenciales guardadas")) !== undefined) { editing = false; input.secret = ""; }
    busy = false;
  };

  // versiones
  let versions = $state<VersionInfo[] | null>(null);
  const loadVersions = async () => { versions = (await run(() => api.cloudListVersions(inst.id))) ?? null; };
  const restore = async (v: VersionInfo) => {
    if (!confirm(`Se descargará la versión ${v.generation} (${new Date(v.createdAt).toLocaleString()}) y pasará a ser la versión más nueva para todos. Tu mundo actual de este PC se reemplaza.\n\n¿Restaurar?`)) return;
    busy = true;
    if ((await run(() => api.cloudRestore(inst.id, v.generation), `Versión ${v.generation} restaurada`)) !== undefined) await loadVersions();
    busy = false;
  };

  const leave = async () => {
    const msg = owner
      ? "Dejarás de compartir este servidor. Tus archivos y la nube se conservan, pero este PC ya no se sincronizará. ¿Continuar?"
      : "Saldrás del grupo. Tus archivos se conservan en este PC, pero ya no se sincronizarán. ¿Continuar?";
    if (!confirm(msg)) return;
    busy = true;
    if ((await run(() => api.leaveGroup(inst.id), owner ? "Ya no se comparte" : "Has salido del grupo")) !== undefined) await refresh();
    busy = false;
  };
  const provName = (p: string) => ({ r2: "Cloudflare R2", b2: "Backblaze B2", s3: "S3 personalizado" } as Record<string, string>)[p] ?? p;
  const hhmm = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
</script>

<div class="wrap">
  {#if !cs}
    <div class="card"><p class="dim">Conectando con la nube…</p></div>
  {:else}
    {#if cs.error && cs.phase === "error"}<div class="notice bad">{cs.error}</div>{/if}

    <div class="card">
      <h3>Nube del grupo</h3>
      <div class="kv">
        <span class="dim">Proveedor</span><span>{provName(cs.provider)} · <span class="mono">{cs.bucket}</span></span>
        <span class="dim">Estado</span>
        <span>
          {#if cs.host && !cs.host.isMe}Hospedado por <b>{cs.host.name}</b> desde {hhmm(cs.host.startedAt)}{cs.host.stale ? " (sin señal reciente)" : ""}
          {:else if oldOwn}Quedó reservado a tu nombre de una sesión anterior
          {:else if cs.hosting || cs.host?.isMe}Lo tienes prendido tú
          {:else}Libre: cualquiera del grupo puede prenderlo{/if}
        </span>
        <span class="dim">Versión en la nube</span>
        <span>
          {#if cs.remote}
            versión {cs.remote.generation}, subida {ago(cs.remote.updatedAt)}{cs.remote.hostName ? ` por ${cs.remote.hostName}` : ""}
          {:else}todavía vacía{/if}
        </span>
        <span class="dim">Tu copia</span>
        <span>{cs.remote && cs.localGeneration >= cs.remote.generation ? "al día" : cs.remote ? `versión ${cs.localGeneration} (se descarga sola con el servidor parado)` : "—"}</span>
      </div>
      {#if working}
        <div class="bar"><div style="width:{cs.percent}%"></div></div>
        <span class="small">{cs.message}</span>
      {/if}
      {#if cs.pushFailed}
        <div class="row"><button class="primary" onclick={retry} disabled={busy || running}>Reintentar subida</button>
          <span class="hint">El servidor sigue reservado a tu nombre hasta que termine la subida.</span></div>
      {/if}
      {#if cs.lastResult}<span class="hint">{cs.lastResult}</span>{/if}
      {#if !cs.atomicLock}
        <div class="notice small">Este almacén no admite bloqueo atómico: si dos personas pulsan «Iniciar» en el mismo segundo podrían pisarse.</div>
      {/if}
      <label class="small"><input type="checkbox" checked={autoPull} onchange={setAutoPull} /> Descargar versiones nuevas automáticamente</label>
      <div class="row">
        <button class="ghost" onclick={check} disabled={busy || locked}>Comprobar ahora</button>
        {#if oldOwn}
          <button onclick={() => forceRelease("Se liberará el servidor que quedó reservado a tu nombre. ¿Continuar?")} disabled={busy}>Liberar candado</button>
        {/if}
        {#if owner && staleOther}
          <button onclick={() => forceRelease(`${cs.host?.name} lleva más de 3 minutos sin señal. Si lo liberas podrías perder los cambios que no llegó a subir. ¿Forzar la liberación?`)} disabled={busy}>Forzar liberación</button>
        {/if}
        {#if owner && !cs.remote && !working}
          <button class="primary" onclick={upload} disabled={busy || running}>Subir mundo a la nube</button>
        {/if}
      </div>
    </div>

    <div class="card">
      <h3>Miembros del grupo</h3>
      {#if cs.removed}
        <div class="notice small">El dueño te quitó de la lista de miembros. Puedes seguir usando la nube mientras tu código funcione.</div>
      {/if}
      {#if cs.members.length}
        <ul class="members">
          {#each cs.members as m (m.deviceId)}
            <li>
              <span class="dot {m.status}"></span>
              <b>{m.name}</b>
              {#if m.isMe}<span class="tag">Tú</span>{/if}
              {#if m.role === "owner"}<span class="tag owner">Dueño</span>{/if}
              <span class="dim small">{statusText(m)}</span>
              <span class="grow"></span>
              {#if m.upToDate !== null}<span class="small {m.upToDate ? 'ok' : 'warnt'}">{m.upToDate ? "Al día" : "Versión vieja"}</span>{/if}
              {#if owner && !m.isMe}<button class="ghost" onclick={() => removeMember(m)}>Quitar</button>{/if}
            </li>
          {/each}
        </ul>
        {#if owner}<span class="hint">«Quitar» solo la borra de esta lista. Para quitar acceso de verdad, crea un token nuevo en Cloudflare y comparte un código nuevo (en «Credenciales de la nube» de abajo).</span>{/if}
      {:else}
        <p class="dim">Cargando miembros…</p>
      {/if}
    </div>

    {#if owner}
      <div class="card">
        <h3>Invitar</h3>
        {#if code}
          <textarea class="mono" readonly rows="4" value={code} onfocus={(e) => e.currentTarget.select()}></textarea>
          <div class="row"><button onclick={copy}>Copiar código</button><button class="ghost" onclick={() => (code = "")}>Ocultar</button></div>
        {:else}
          <div><button onclick={gen} disabled={busy}>Generar código de invitación</button></div>
        {/if}
        <span class="notice small">Quien tenga este código recibe acceso a la nube del grupo (puede leer y escribir el mundo) y a la contraseña de administrador del servidor.
          Pásalo solo a amigos de confianza. Tus amigos no necesitan instalar nada más: al pegarlo en ServerHub, su primer «Iniciar» descarga el mundo.</span>
      </div>
    {/if}

    {#if tv}
      <div class="card">
        <h3>Túnel (playit.gg)</h3>
        {#if tv.configured}
          <div class="row"><span class="dim">Dirección del grupo</span><b class="mono">{tv.host}:{tv.port}</b>
            <button class="ghost" onclick={() => copyText(`${tv.host}:${tv.port}`)}>Copiar</button></div>
          <span class="hint">Siempre es la misma, aloje quien aloje, y funciona aunque haya CGNAT o doble router.</span>
        {:else if tv.canPair}
          <p class="dim">Con un túnel, cualquiera del grupo puede alojar y todos entran, incluso con CGNAT o doble router. Se vincula una sola vez con una cuenta gratuita de playit.gg; tus amigos no hacen nada.</p>
        {:else}
          <p class="dim">Quien creó el grupo aún no configuró el túnel. Cuando lo haga aparecerá aquí solo.</p>
        {/if}
        {#if tv.agentError}<div class="notice bad small">{tv.agentError}</div>{/if}
        {#if pairError}<div class="notice bad small">{pairError}</div>{/if}
        {#if pairing}
          <div class="notice small">{pairMsg}
            {#if pairUrl}<br /><span class="mono">{pairUrl}</span> <button class="ghost" onclick={() => copyText(pairUrl ?? "")}>Copiar enlace</button>{/if}
          </div>
          <div><button class="ghost" onclick={cancelPair}>Cancelar</button></div>
        {:else if tv.canPair}
          <div class="row">
            <button class={tv.configured ? "ghost" : "primary"} onclick={pair} disabled={busy || running || working}>
              {tv.configured ? "Reparar túnel" : tv.linked ? "Terminar de crear el túnel" : "Vincular con playit"}</button>
            {#if tv.configured || tv.linked}<button class="ghost" onclick={unlink} disabled={busy || running || working}>Desvincular</button>{/if}
            {#if running || working}<span class="hint">Detén el servidor primero.</span>{/if}
          </div>
        {/if}
        <label class="small row">Conexión
          <select value={tv.mode} onchange={setMode}>
            <option value="auto">Automática (túnel si existe)</option>
            <option value="direct">Directa (IP pública y UPnP)</option>
            <option value="tunnel" disabled={!tv.configured}>Túnel</option>
          </select>
        </label>
        {#if tv.canPair}<span class="hint">El túnel (con su clave de playit) se guarda en la nube del grupo y en las invitaciones: cualquiera con acceso al grupo puede usarlo.</span>{/if}
      </div>
    {/if}

    <div class="card">
      <h3>Tu nombre</h3>
      <div class="row">
        <input type="text" bind:value={name} oninput={() => (nameEdited = true)} placeholder="Cómo te ven tus amigos" />
        <button onclick={saveName} disabled={!name.trim() || name.trim() === sharing.deviceName}>Guardar</button>
      </div>
    </div>

    <div class="card">
      <h3>Versiones anteriores</h3>
      <p class="dim">La nube guarda las últimas 5 versiones del mundo. Restaurar una la convierte en la versión más nueva para todos.</p>
      {#if versions}
        <ul class="vers">
          {#each versions as v (v.generation)}
            <li>
              <b>Versión {v.generation}</b><span class="dim"> · {new Date(v.createdAt).toLocaleString()}{v.isCurrent ? " · actual" : ""}</span>
              <span class="grow"></span>
              {#if !v.isCurrent}<button onclick={() => restore(v)} disabled={busy || locked}>Restaurar</button>{/if}
            </li>
          {/each}
        </ul>
        {#if locked}<span class="hint">Detén el servidor y espera a que termine la subida para restaurar.</span>{/if}
      {:else}
        <div><button class="ghost" onclick={loadVersions} disabled={busy}>Ver versiones</button></div>
      {/if}
    </div>

    <div class="card">
      <h3>Credenciales de la nube</h3>
      {#if editing}
        <CloudForm bind:value={input} bind:report compact />
        <div class="row">
          <button class="primary" onclick={saveCfg} disabled={busy || !report?.ok}>Guardar</button>
          <button class="ghost" onclick={() => { editing = false; report = null; }}>Cancelar</button>
        </div>
      {:else}
        <p class="dim">Usa esto si cambiaste el token de acceso. Debe apuntar al mismo bucket.</p>
        <div><button class="ghost" onclick={() => { input.provider = (cs.provider as CloudInput["provider"]) || "r2"; input.bucket = cs.bucket; editing = true; }} disabled={locked}>Cambiar credenciales</button></div>
      {/if}
    </div>

    {#if cs.host && !cs.host.isMe && cs.host.info}
      <JoinCard {inst} mode="guest" info={cs.host.info} />
    {:else if cs.host && !cs.host.isMe}
      <div class="card"><h3>Cómo unirse</h3>
        <p class="dim">{cs.host.name} está prendiendo el servidor; los datos de conexión aparecerán aquí cuando esté listo.</p></div>
    {:else}
      <JoinCard {inst} mode="host" />
    {/if}

    <div><button class="danger" onclick={leave} disabled={busy || locked}>{owner ? "Dejar de compartir" : "Salir del grupo"}</button></div>
  {/if}
</div>

<style>
  .wrap { padding: 16px 22px; display: grid; gap: 12px; overflow: auto; align-content: start; max-width: 760px; }
  .card { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 12px 14px; display: grid; gap: 8px; }
  h3 { margin: 0; font-size: 13px; font-weight: 650; }
  p { margin: 0; }
  .kv { display: grid; grid-template-columns: max-content 1fr; gap: 4px 14px; }
  .bar { height: 6px; background: var(--line); border-radius: 99px; overflow: hidden; }
  .bar div { height: 100%; background: var(--accent); transition: width .2s; }
  textarea { width: 100%; resize: none; background: #0f1215; border: 1px solid var(--line-2); border-radius: 6px; padding: 6px 9px; word-break: break-all; }
  .vers { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .vers li { display: flex; align-items: center; gap: 8px; }
  .members { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .members li { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .dot { width: 8px; height: 8px; border-radius: 99px; background: var(--off); flex: none; }
  .dot.online { background: var(--ok); }
  .dot.hosting { background: var(--accent); }
  .tag { font-size: 10.5px; padding: 0 7px; border-radius: 99px; border: 1px solid var(--line-2); color: var(--dim); }
  .tag.owner { color: var(--accent); border-color: var(--accent); }
  .ok { color: var(--ok); } .warnt { color: var(--warn); }
</style>
