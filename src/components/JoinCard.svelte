<script lang="ts">
  import { api } from "../lib/api";
  import { run, toast, isActive, cloudStatus } from "../lib/store.svelte";
  import type { FirewallStatus, HostInfo, InstanceInfo, ProbeResult } from "../lib/types";

  /** `host`: lo calcula este PC; `guest`: lo publicó quien hospeda. */
  let { inst, mode, info: given = null, compact = false }:
    { inst: InstanceInfo; mode: "host" | "guest"; info?: HostInfo | null; compact?: boolean } = $props();

  let local = $state<HostInfo | null>(null);
  let password = $state("");
  let showPw = $state(false);
  // svelte-ignore state_referenced_locally
  let open = $state(!compact);
  const info = $derived(mode === "guest" ? given : local);
  const active = $derived(isActive(inst.status));
  const ip = $derived(info?.publicIp ?? null);
  // Conexión por túnel de playit: dirección fija del grupo (también cuando nadie aloja).
  const tv = $derived(cloudStatus(inst.id)?.tunnel ?? null);
  const tunnelAddr = $derived(info?.tunnelAddress ?? (mode === "host" && tv?.useTunnel ? `${tv.host}:${tv.port}` : null));
  const tunnelMode = $derived(!!tunnelAddr);
  const tHost = $derived(tunnelAddr ? tunnelAddr.slice(0, tunnelAddr.lastIndexOf(":")) : "");
  const tPort = $derived(tunnelAddr ? Number(tunnelAddr.slice(tunnelAddr.lastIndexOf(":") + 1)) : 0);

  let fw = $state<FirewallStatus | null>(null);
  let fwBusy = $state(false);
  async function load() {
    if (mode === "host") {
      local = (await run(() => api.getHostInfo(inst.id, active))) ?? null;
      fw = (await api.getFirewallStatus(inst.id).catch((e): FirewallStatus =>
        ({ kind: "error", allowed: false, blocked: false, ports: "", message: String(e) })));
    }
    const s = await run(() => api.getSettings(inst.id));
    password = s?.Password ?? s?.password ?? "";
  }
  // Se recalcula al cambiar el estado del servidor (p. ej. al quedar listo).
  $effect(() => { inst.status; inst.id; load(); });

  const copy = async (t: string) => {
    try { await navigator.clipboard.writeText(t); toast("Copiado", "ok"); }
    catch { toast("No se pudo copiar: selecciona el texto y cópialo a mano"); }
  };
  // El resultado de UPnP llega unos segundos después de que el servidor esté listo.
  $effect(() => {
    if (mode !== "host" || !active || (local?.upnpStatus && local.upnpStatus !== "checking")) return;
    const h = setInterval(load, 5000);
    return () => clearInterval(h);
  });
  const allowFw = async () => {
    fwBusy = true;
    const r = await run(() => api.allowFirewall(inst.id), "Firewall configurado");
    if (r) fw = r;
    fwBusy = false;
  };
  const recheck = async () => {
    await run(() => api.recheckNetwork(inst.id));
    await load();
  };
  const fwText = { allowed: "permitido", blocked: "bloqueado", unknown: "desconocido" };
  const ready = $derived(mode === "guest" ? info?.ready !== false : active && info?.ready === true);

  let probing = $state(false);
  let probe = $state<ProbeResult | null>(null);
  const runProbe = async () => {
    if (!info) return;
    probing = true;
    probe = null;
    probe = (await run(() => tunnelMode ? api.probeConnection(tHost, null, tPort) : api.probeConnection(info.publicIp, null, info.udpPort))) ?? null;
    probing = false;
  };
  const isPz = $derived((info?.game ?? inst.provider) === "zomboid");
  const proto = $derived((info?.protocol ?? "udp").toUpperCase());
  /** «UDP 16261-16262» (Zomboid) o «TCP 25565 y UDP 19132» (Minecraft con Geyser). */
  const portText = $derived(!info ? "" : isPz ? `UDP ${info.port}-${info.udpPort}`
    : info.udpPort ? `${proto} ${info.port} y UDP ${info.udpPort}` : `${proto} ${info.port}`);
  const routerFailed = $derived(info?.upnpStatus === "failed" || info?.upnpStatus === "disabled");
  const hostHint = $derived(
    info?.cgnatSuspected ? "El proveedor del anfitrión usa CGNAT: no podréis conectar directamente."
    : info?.doubleRouterSuspected ? `Puede que el anfitrión tenga doble router.${isPz ? " Prueba «Usar relé de Steam»." : ""}`
    : routerFailed ? `El router del anfitrión no abrió los puertos: debe redirigir ${portText}.`
    : isPz ? "Prueba «Usar relé de Steam»; si sigue sin conectar, el anfitrión debe revisar su Firewall."
    : "El anfitrión debe revisar su Firewall y que el router redirija los puertos.");
  const enableUpnp = async () => {
    const v: Record<string, string> = { UPnP: "true" };
    const r = await run(() => (isPz ? api.setSettings(inst.id, v) : api.updateInstanceSettings(inst.id, { autoUpnp: true })), "UPnP activado");
    if (r !== undefined) await load();
  };
</script>

{#if info}
  <div class="card">
    <div class="top">
      <h3>{mode === "host" ? (active ? "Comparte estos datos" : "Datos de conexión") : `Cómo unirse a ${info.hostName}`}
        {#if mode === "guest" || active}<span class="badge {ready ? 'ok' : 'wait'}">{ready ? "Listo para entrar" : "Iniciando…"}</span>{/if}</h3>
      {#if compact}<button class="ghost" onclick={() => (open = !open)}>{open ? "Ocultar" : "Cómo unirse"}</button>{/if}
    </div>

    {#if mode === "host" && active && !tunnelMode}
      <div class="diag">
        <div class="small dim">Diagnóstico</div>
        {#if fw && fw.kind !== "none"}
          {#if fw.kind === "error"}
            <div class="notice small">Firewall: no se pudo comprobar{fw.message ? ` (${fw.message})` : ""}.
              <button onclick={allowFw} disabled={fwBusy}>Permitir en el Firewall</button></div>
          {:else if fw.blocked}
            <div class="notice bad small">Firewall: bloqueado por una regla de Windows. Al permitirlo se quitará esa regla de bloqueo (pide permisos de administrador).
              <button onclick={allowFw} disabled={fwBusy}>Permitir en el Firewall</button></div>
          {:else if !fw.allowed}
            <div class="notice small">
              {#if fw.kind === "windows"}El Firewall de Windows puede estar bloqueando las conexiones de tus amigos a Java.
              {:else}El firewall (firewalld) no permite los puertos {fw.ports}: tus amigos no podrán entrar.{/if}
              <button onclick={allowFw} disabled={fwBusy}>{fw.kind === "windows" ? "Permitir en el Firewall" : "Abrir puertos"}</button>
            </div>
          {:else}
            <p class="small okt">Firewall: permitido ✓</p>
          {/if}
        {/if}
        {#if !info.upnpStatus || info.upnpStatus === "checking"}
          <p class="small dim"><span class="spin"></span> Comprobando router…</p>
        {:else if info.upnpStatus === "ok"}
          <p class="small okt">Router: {isPz ? "el juego" : "ServerHub"} abrió los puertos ✓</p>
        {:else if info.upnpStatus === "disabled"}
          <div class="notice small">UPnP está desactivado: abre a mano los puertos {portText} en el router{info.lanIps[0] ? ` hacia ${info.lanIps[0]}` : ""}.</div>
        {:else}
          <div class="notice small">El router no confirmó la apertura de puertos (UPnP): actívalo o redirige {portText} a {info.lanIps[0] ?? "tu IP local"}.</div>
        {/if}
        {#if info.cgnatSuspected}
          <div class="notice bad small">Tu proveedor usa CGNAT (el router declara {info.gatewayExternalIp}): tus amigos no podrán conectarse directamente.</div>
        {:else if info.doubleRouterSuspected}
          <div class="notice small">Doble router posible: tu router declara {info.gatewayExternalIp}, distinta de tu IP pública.</div>
        {/if}
        <div><button class="ghost" onclick={recheck}>Volver a comprobar</button></div>
      </div>
    {/if}
    {#if mode === "guest" && info.firewallStatus && !tunnelMode}
      <p class="small dim">Firewall del anfitrión: {fwText[info.firewallStatus]}</p>
    {/if}

    {#if mode === "host" && info.upnpEnabled === false && !tunnelMode}
      <div class="notice small">
        UPnP está desactivado: tus amigos de fuera de tu red quizá no puedan entrar si no abres los puertos en el router.
        <button onclick={enableUpnp} disabled={active && isPz} title={active && isPz ? "Detén el servidor para activarlo" : ""}>Activar UPnP</button>
        {#if active}<span class="hint">{isPz ? "Detén el servidor para activarlo." : "Se aplica al volver a iniciarlo."}</span>{/if}
      </div>
    {/if}

    {#if tunnelMode}
      <div class="row"><span class="dim">Dirección del grupo</span><b class="mono big">{tunnelAddr}</b>
        <button class="ghost" onclick={() => copy(tunnelAddr ?? "")}>Copiar</button></div>
      {#if info.tunnelError}<div class="notice bad small">Túnel: {info.tunnelError}</div>
      {:else if mode === "host" && active && !info.tunnelReady}<p class="dim small"><span class="spin"></span> Conectando el túnel…</p>{/if}
    {:else if ip}
      <div class="row"><span class="dim">IP pública</span><b class="mono">{ip}:{info.port}</b>
        <button class="ghost" onclick={() => copy(`${ip}:${info.port}`)}>Copiar</button></div>
    {:else if mode === "host" && !active}
      <p class="dim small">La IP pública se muestra cuando el servidor esté prendido.</p>
    {:else}
      <p class="dim small">No se pudo averiguar la IP pública; pídesela a quien hospeda.</p>
    {/if}
    {#if open || !compact}
      {#each tunnelMode ? [] : info.lanIps as l}
        <div class="row"><span class="dim">Misma red / casa</span><b class="mono">{l}:{info.port}</b>
          <button class="ghost" onclick={() => copy(`${l}:${info.port}`)}>Copiar</button></div>
      {/each}
      {#if info.serverPasswordRequired}
        <div class="row"><span class="dim">Contraseña del servidor</span>
          <b class="mono">{showPw ? password || "(no disponible)" : "••••••••"}</b>
          <button class="ghost" onclick={() => (showPw = !showPw)}>{showPw ? "Ocultar" : "Ver"}</button>
          {#if password}<button class="ghost" onclick={() => copy(password)}>Copiar</button>{/if}</div>
      {:else}
        <div class="row"><span class="dim">Contraseña del servidor</span><span>sin contraseña</span></div>
      {/if}
      {#if tunnelMode}
        <ol class="small steps">
          {#if isPz}
          <li>En Project Zomboid: <b>Unirse</b> → añadir servidor → IP <b class="mono">{tHost}</b>, puerto <b class="mono">{tPort}</b>{info.serverPasswordRequired ? ", la contraseña del servidor" : ""}, y tu usuario y contraseña de cuenta.</li>
          <li><b>DESMARCA «Usar relé de Steam»</b> (con el túnel se entra por la IP, no por Steam).</li>
          {:else}
          <li>{info.steamHint}</li>
          <li>Dirección: <b class="mono">{tHost}</b>, puerto <b class="mono">{tPort}</b>{info.serverPasswordRequired ? ", y la contraseña del servidor" : ""}.</li>
          {#if info.udpPort && info.game === "minecraft"}<li class="dim">Los jugadores de Bedrock (UDP {info.udpPort}) no pasan por el túnel: necesitan puertos abiertos en el router.</li>{/if}
          {/if}
        </ol>
      {:else}
      {#if !isPz}
      <ol class="small steps">
        <li>{info.steamHint}</li>
        <li>Dirección: <b class="mono">{ip ?? "la IP del anfitrión"}</b>, puerto <b class="mono">{info.port}</b>{info.serverPasswordRequired ? ", y la contraseña del servidor" : ""}.</li>
        {#if info.udpPort && info.game === "minecraft"}<li>Los jugadores de Bedrock usan el puerto UDP <b class="mono">{info.udpPort}</b> con la misma dirección.</li>{/if}
        {#if routerFailed}<li>El anfitrión debe abrir {portText} en su router.</li>{/if}
      </ol>
      {:else}
      <ol class="small steps">
        <li>En Project Zomboid: <b>Unirse</b> → añadir servidor (Favoritos / Internet).</li>
        <li>Pon la IP {ip ?? "del anfitrión"}, puerto <b class="mono">{info.port}</b>{info.serverPasswordRequired ? ", la contraseña del servidor" : ""}, y tu usuario y contraseña de cuenta del servidor.</li>
        <li>Si no conecta: marca «Usar relé de Steam».{#if routerFailed} El anfitrión debe abrir los puertos UDP <b class="mono">{info.port}</b> y <b class="mono">{info.udpPort}</b> en su router.{/if} {info.steamHint}</li>
      </ol>
      {/if}
      {/if}
      {#if mode === "guest" && isPz}
        <div class="row">
          <button onclick={runProbe} disabled={probing || !(ip || tunnelMode)}>{probing ? "Probando…" : "Probar conexión"}</button>
          {#if probe?.public?.ok}
            <span class="okt small">El servidor responde ✓ ({probe.public.rttMs} ms)</span>
          {:else if probe}
            <span class="small">No responde: {hostHint}</span>
          {:else}<span class="hint">Comprueba que el puerto UDP {info.udpPort} es alcanzable desde aquí.</span>{/if}
        </div>
      {/if}
    {/if}
  </div>
{/if}

<style>
  .card { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 12px 14px; display: grid; gap: 8px; }
  .top { display: flex; justify-content: space-between; align-items: center; gap: 8px; }
  h3 { margin: 0; font-size: 13px; font-weight: 650; }
  p { margin: 0; }
  .row { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .row .dim { min-width: 150px; }
  .big { font-size: 14px; }
  .steps { margin: 0; padding-left: 18px; display: grid; gap: 3px; color: var(--dim); }
  .diag { display: grid; gap: 6px; }
  .spin { display: inline-block; width: 10px; height: 10px; border: 2px solid var(--line-2); border-top-color: var(--dim); border-radius: 50%; animation: sp 0.8s linear infinite; vertical-align: -1px; }
  @keyframes sp { to { transform: rotate(360deg); } }
  .notice button { margin-left: 6px; }
  .badge { font-size: 10.5px; font-weight: 500; padding: 1px 8px; border-radius: 99px; margin-left: 8px; border: 1px solid var(--line-2); }
  .badge.ok, .okt { color: var(--ok); }
  .badge.wait { color: var(--warn); }
</style>
