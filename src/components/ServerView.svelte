<script lang="ts">
  import { api } from "../lib/api";
  import { run, shutdown, isActive, providerOf, repair, sharedStatus, startServer, sharing, cloudStatus, isCloud, canLeave } from "../lib/store.svelte";
  import { STATUS_LABEL, type InstanceInfo } from "../lib/types";
  import StatusDot from "./StatusDot.svelte";
  import ConsoleTab from "./ConsoleTab.svelte";
  import ConfigEditor from "./ConfigEditor.svelte";
  import VersionTab from "./VersionTab.svelte";
  import FriendsTab from "./FriendsTab.svelte";
  import JoinCard from "./JoinCard.svelte";
  import ShutdownTab from "./ShutdownTab.svelte";
  import DiscordTab from "./DiscordTab.svelte";
  import HistoryTab from "./HistoryTab.svelte";
  import MetricsTab from "./MetricsTab.svelte";
  import ModsTab from "./ModsTab.svelte";
  import BackupsTab from "./BackupsTab.svelte";
  import PlayersTab from "./PlayersTab.svelte";
  import ScheduleTab from "./ScheduleTab.svelte";

  let { inst }: { inst: InstanceInfo } = $props();
  type Tab = "console" | "server" | "world" | "version" | "friends" | "shutdown" | "history" | "mods" | "metrics" | "players" | "schedule" | "discord" | "backups";
  let tab = $state<Tab>("console");
  const tabs: [Tab, string][] = [["console", "Consola"], ["players", "Jugadores"], ["schedule", "Programado"], ["server", "Servidor"], ["world", "Mundo"], ["mods", "Mods"], ["version", "Versión"], ["friends", "Amigos"], ["backups", "Copias"], ["shutdown", "Apagado"], ["metrics", "Rendimiento"], ["discord", "Discord"], ["history", "Historial"]]
  const goTab = (k: Tab) => { if (k !== tab && canLeave()) tab = k; };;

  const active = $derived(isActive(inst.status));
  const cloudMode = $derived(isCloud(inst));
  const ss = $derived(inst.shared && !cloudMode ? sharedStatus(inst.id) : null);
  const cs = $derived(cloudMode ? cloudStatus(inst.id) : null);
  const hostOther = $derived((cloudMode ? cs?.host : ss?.host) && !(cloudMode ? cs?.host : ss?.host)?.isMe ? (cloudMode ? cs?.host : ss?.host) : null);
  const startEval = $derived(cloudMode ? cs?.start : ss?.start);
  const startMsg = $derived(!active && startEval && (startEval.kind === "wait" || startEval.kind === "blocked") ? startEval.message : null);
  const cloudWorking = $derived(!!cs && (cs.phase === "pushing" || cs.phase === "pulling"));
  const startLocked = $derived(!!startMsg);
  const pending = $derived(inst.shared?.role === "owner" ? sharing.pending : []);
  const hhmm = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

  const canStop = $derived(["starting", "running", "updating"].includes(inst.status));
  const branchLabel = $derived(
    providerOf(inst)?.branches.find((b) => b.key === inst.branch.split(":")[0])?.label ?? inst.branch);

  const toggle = () => (canStop ? run(() => api.stop(inst.id)) : startServer(inst.id));
  const kill = () => {
    if (confirm("Forzar el cierre mata el proceso sin guardar el mundo. ¿Continuar?")) run(() => api.kill(inst.id));
  };
  const SD_LABEL = {
    server: "Se detendrá el servidor", restart: "Se reiniciará el servidor", pc: "Se apagarán el servidor y la PC",
    suspend: "Se suspenderá la PC tras detener el servidor", hibernate: "Se hibernará la PC tras detener el servidor",
  } as const;
  const pendingSd = $derived(shutdown.pending && shutdown.pending.id === inst.id ? shutdown.pending : null);
  let now = $state(Date.now());
  $effect(() => {
    if (!pendingSd) return;
    const t = setInterval(() => (now = Date.now()), 500);
    return () => clearInterval(t);
  });
  const secsLeft = $derived(pendingSd ? Math.max(0, Math.ceil((pendingSd.atMs - now) / 1000)) : 0);
  const failed = $derived(inst.status === "crashed" || inst.status === "updateFailed");
  const openDir = () => run(() => api.openFolder(inst.dataDir));
</script>

<section>
  <header>
    <div class="id">
      <h1>{inst.name}</h1>
      <div class="row sub">
        {#if hostOther && !active}
          <span class="pill hosted" title="Desde las {hhmm(hostOther.startedAt)}"><StatusDot status="running" size={7} /> Hospedado por {hostOther.name} · desde {hhmm(hostOther.startedAt)}</span>
        {:else}
          <span class="pill {inst.status}"><StatusDot status={inst.status} size={7} /> {STATUS_LABEL[inst.status]}</span>
        {/if}
        {#if inst.shared}<span class="pill friends">Compartido</span>{/if}
        <span class="dim">{branchLabel}</span>
        <span class="mono dim small">{providerOf(inst)?.steamAppId ? "build" : "versión"} {inst.buildid ?? "—"}</span>
        {#if inst.ports.length}<span class="mono dim small">puertos {inst.ports.join(" · ")}</span>{/if}
      </div>
    </div>
    <div class="row actions">
      <button class="ghost" onclick={openDir}>Abrir carpeta</button>
      <button class="danger" onclick={kill} disabled={!active}>Forzar cierre</button>
      <button class="big" class:primary={!canStop} class:danger={canStop} onclick={toggle}
        disabled={inst.status === "stopping" || (startLocked && !canStop)}>
        {#if canStop}Detener{:else if inst.status === "stopping"}Deteniendo…{:else if !inst.installed}Instalar e iniciar{:else}Iniciar{/if}
      </button>
    </div>
  </header>

  {#each pending as p (p.deviceId)}
    <div class="banner info" role="status">
      <div class="msg"><b>{p.name}</b> quiere unirse a «{inst.name}».</div>
      <div class="row">
        <button class="primary" onclick={() => run(() => api.acceptPeer(inst.id, p.deviceId), `${p.name} añadido`)}>Aceptar</button>
        <button onclick={() => run(() => api.rejectPeer(p.deviceId))}>Rechazar</button>
      </div>
    </div>
  {/each}

  {#if pendingSd}
    <div class="banner info" role="alert">
      <div class="msg"><b>{SD_LABEL[pendingSd.action]} en {secsLeft} s.</b>
        {pendingSd.reason}.</div>
      <button class="primary" onclick={() => run(() => api.cancelShutdown())}>Cancelar</button>
    </div>
  {/if}

  {#if inst.status === "running"}
    <div class="joinwrap"><JoinCard {inst} mode="host" compact /></div>
  {:else if hostOther && cs?.host?.info && !active}
    <div class="joinwrap"><JoinCard {inst} mode="guest" info={cs.host.info} compact /></div>
  {/if}

  {#if startMsg}
    <div class="banner info" role="status"><div class="msg">{startMsg}</div></div>
  {/if}

  {#if cs && cloudWorking}
    <div class="banner info" role="status">
      <div class="msg">{cs.message || "Trabajando con la nube…"}{cs.phase === "pushing" ? " No apagues la PC todavía." : ""}
        <div class="bar"><div style="width:{cs.percent}%"></div></div></div>
    </div>
  {:else if cs?.pushFailed}
    <div class="banner" role="alert">
      <div class="msg">{cs.error ?? "No se pudo subir el mundo a la nube."} <b>No apagues la PC hasta que se suba.</b></div>
      <button class="primary" onclick={() => run(() => api.cloudRetryPush(inst.id))}>Reintentar</button>
    </div>
  {:else if cs?.phase === "error" && cs.error}
    <div class="banner" role="alert"><div class="msg">{cs.error}</div></div>
  {/if}

  {#if ss?.handoff}
    <div class="banner {ss.handoff.phase === 'done' ? 'okb' : 'info'}" role="status">
      <div class="msg">
        {#if ss.handoff.phase === "syncing"}Sincronizando con tus amigos… {Math.floor(ss.handoff.percent)}%. No apagues la PC todavía.
        {:else}{ss.handoff.message}{/if}
      </div>
    </div>
  {/if}

  {#if ss && ss.conflicts.length}
    <div class="banner info" role="status">
      <div class="msg">Hay {ss.conflicts.length} archivo(s) en conflicto de sincronización. Revísalos en la pestaña Amigos.</div>
      <button onclick={() => goTab("friends")}>Ver</button>
    </div>
  {/if}

  {#if inst.reattached}
    <div class="banner info" role="status">
      <div class="msg">Servidor recuperado: la consola no está disponible; detenlo para recuperar el control.</div>
    </div>
  {/if}

  {#if failed && inst.failure}
    <div class="banner" role="alert">
      <div class="msg">
        <b>{inst.status === "crashed" ? "El servidor se cayó." : ""}</b>
        {inst.failure.message}
        {#if inst.failure.lines.length}
          <pre class="mono">{inst.failure.lines.join("\n")}</pre>
        {/if}
      </div>
      <button onclick={() => repair(inst.id)}>Reparar instalación</button>
    </div>
  {/if}

  <nav>
    {#each tabs as [k, label]}
      <button class="tab" class:on={tab === k} onclick={() => goTab(k)}>{label}</button>
    {/each}
  </nav>

  <div class="body">
    {#key inst.id}
      {#if tab === "console"}<ConsoleTab {inst} />
      {:else if tab === "server"}<ConfigEditor {inst} docId="server" local />
      {:else if tab === "world"}<ConfigEditor {inst} docId="world" />
      {:else if tab === "friends"}<FriendsTab {inst} />
      {:else if tab === "shutdown"}<ShutdownTab {inst} />
      {:else if tab === "discord"}<DiscordTab {inst} />
      {:else if tab === "history"}<HistoryTab {inst} />
      {:else if tab === "metrics"}<MetricsTab {inst} />
      {:else if tab === "mods"}<ModsTab {inst} />
      {:else if tab === "backups"}<BackupsTab {inst} />
      {:else if tab === "players"}<PlayersTab {inst} />
      {:else if tab === "schedule"}<ScheduleTab {inst} />
      {:else}<VersionTab {inst} />{/if}
    {/key}
  </div>
</section>

<style>
  section { flex: 1; min-width: 0; display: flex; flex-direction: column; min-height: 0; }
  header { display: flex; justify-content: space-between; align-items: center; gap: 16px; padding: 14px 22px 10px; }
  h1 { margin: 0 0 4px; font-size: 20px; font-weight: 650; letter-spacing: -.01em; }
  .sub { gap: 14px; flex-wrap: wrap; }
  .pill { display: inline-flex; align-items: center; gap: 6px; padding: 1px 10px 1px 8px; border-radius: 99px;
    font-size: 11.5px; font-weight: 600; border: 1px solid var(--line-2); background: var(--panel); }
  .pill.running { color: var(--ok); } .pill.crashed, .pill.updateFailed { color: var(--bad); }
  .pill.starting, .pill.updating, .pill.stopping { color: var(--warn); }
  .pill.stopped { color: var(--dim); }
  .pill.hosted { color: var(--accent); }
  .pill.friends { color: var(--dim); font-weight: 500; }
  .banner.okb { border-color: var(--ok); background: color-mix(in srgb, var(--ok) 10%, var(--panel)); }
  .actions { flex: none; }
  .joinwrap { margin: 0 22px 8px; }
  .bar { height: 5px; background: var(--line); border-radius: 99px; overflow: hidden; margin-top: 6px; }
  .bar div { height: 100%; background: var(--accent); transition: width .2s; }
  .banner { display: flex; gap: 12px; align-items: flex-start; justify-content: space-between; margin: 0 22px 8px;
    padding: 10px 14px; border-radius: 8px; border: 1px solid var(--bad); background: color-mix(in srgb, var(--bad) 12%, var(--panel)); }
  .msg { min-width: 0; } .banner pre { margin: 6px 0 0; font-size: 11.5px; white-space: pre-wrap; word-break: break-all; color: var(--dim); max-height: 110px; overflow: auto; }
  .banner button { flex: none; }
  .banner.info { border-color: var(--warn); background: color-mix(in srgb, var(--warn) 10%, var(--panel)); }
  nav { display: flex; gap: 2px; padding: 0 22px; border-bottom: 1px solid var(--line); overflow-x: auto; scrollbar-width: thin; flex: none; }
  .tab { background: transparent; border: 0; border-bottom: 2px solid transparent; border-radius: 0; padding: 8px 14px; color: var(--dim); white-space: nowrap; flex: none; }
  .tab:hover:not(:disabled) { background: transparent; color: var(--text); }
  .tab.on { color: var(--text); border-bottom-color: var(--accent); }
  .body { flex: 1; min-height: 0; display: flex; flex-direction: column; }
</style>
