<script lang="ts">
  import { api } from "../lib/api";
  import { run, sharing, cloudStatus, toast, refresh, ago } from "../lib/store.svelte";
  import CloudForm from "./CloudForm.svelte";
  import type { CloudInput, InstanceInfo, TestReport, VersionInfo } from "../lib/types";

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
  let ip = $state("");
  const showIp = async () => { ip = (await run(api.getPublicIp)) ?? ""; };

  const upload = async () => {
    busy = true;
    await run(() => api.cloudUploadWorld(inst.id), "Mundo subido a la nube");
    busy = false;
  };
  const retry = async () => { busy = true; await run(() => api.cloudRetryPush(inst.id)); busy = false; };
  const check = () => run(() => api.cloudRefresh(inst.id));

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
        <span>{cs.remote && cs.localGeneration >= cs.remote.generation ? "al día" : cs.remote ? `versión ${cs.localGeneration} (se actualizará al iniciar)` : "—"}</span>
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
      <div class="row">
        <button class="ghost" onclick={check}>Comprobar ahora</button>
        {#if owner && !cs.remote && !working}
          <button class="primary" onclick={upload} disabled={busy || running}>Subir mundo a la nube</button>
        {/if}
      </div>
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

    <div class="card">
      <h3>Cómo se conectan los jugadores</h3>
      <p class="dim">Quien prenda el servidor comparte su IP pública y el puerto <b class="mono">{inst.ports[0] ?? 16261}</b>
        (o invita desde Steam como siempre).</p>
      <div class="row">
        <button class="ghost" onclick={showIp}>Mostrar mi IP</button>
        {#if ip}<span class="mono">{ip}:{inst.ports[0] ?? 16261}</span>{/if}
      </div>
    </div>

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
</style>
