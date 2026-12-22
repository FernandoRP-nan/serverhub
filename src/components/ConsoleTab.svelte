<script lang="ts">
  import { onMount, tick } from "svelte";
  import { api, events } from "../lib/api";
  import { run } from "../lib/store.svelte";
  import { isActive } from "../lib/store.svelte";
  import type { InstanceInfo } from "../lib/types";

  let { inst }: { inst: InstanceInfo } = $props();
  const MAX = 3000;
  let lines = $state<string[]>([]);
  let filter = $state("");
  let cmd = $state("");
  let history: string[] = [];
  let hIdx = -1;
  let paused = $state(false);
  let box: HTMLDivElement;
  let msgOpen = $state(false);
  let msg = $state("");

  const shown = $derived.by(() => {
    const f = filter.trim().toLowerCase();
    return f ? lines.filter((l) => l.toLowerCase().includes(f)) : lines;
  });
  const live = $derived(isActive(inst.status) && !inst.reattached);

  async function stick() {
    await tick();
    if (!paused && box) box.scrollTop = box.scrollHeight;
  }
  function onScroll() {
    paused = box.scrollHeight - box.scrollTop - box.clientHeight > 24;
  }
  function jump() { paused = false; stick(); }

  onMount(() => {
    let off: (() => void) | undefined;
    let dead = false;
    (async () => {
      const buf = await run(() => api.getLogs(inst.id));
      if (buf) lines = buf.slice(-MAX);
      stick();
      const un = await events.onLog((e) => {
        if (e.id !== inst.id) return;
        lines.push(e.line);
        if (lines.length > MAX) lines.splice(0, lines.length - MAX + 500);
        stick();
      });
      const unClear = await events.onLogClear((e) => { if (e.id === inst.id) lines = []; });
      if (dead) { un(); unClear(); } else off = () => { un(); unClear(); };
    })();
    return () => { dead = true; off?.(); };
  });

  async function send(text: string) {
    text = text.trim();
    if (!text) return;
    await run(() => api.sendCommand(inst.id, text));
  }
  async function submit() {
    const t = cmd.trim();
    if (!t) return;
    history.push(t); hIdx = -1; cmd = "";
    await send(t);
  }
  function key(e: KeyboardEvent) {
    if (e.key === "Enter") submit();
    else if (e.key === "ArrowUp" && history.length) {
      e.preventDefault();
      hIdx = hIdx < 0 ? history.length - 1 : Math.max(0, hIdx - 1);
      cmd = history[hIdx];
    } else if (e.key === "ArrowDown" && hIdx >= 0) {
      e.preventDefault();
      hIdx++;
      if (hIdx >= history.length) { hIdx = -1; cmd = ""; } else cmd = history[hIdx];
    }
  }
  async function sendMsg() {
    const t = msg.trim().replace(/"/g, "'");
    if (!t) return;
    await send(`servermsg "${t}"`);
    msg = ""; msgOpen = false;
  }
  const cls = (l: string) => (/\b(ERROR|SEVERE|Exception)\b/.test(l) ? "err" : /\bWARN/.test(l) ? "warn" : "");
</script>

<div class="wrap">
  <div class="bar">
    <input type="text" class="grow" placeholder="Filtrar el registro…" bind:value={filter} />
    <button disabled={!live} onclick={() => send("save")}>Guardar</button>
    <button disabled={!live} onclick={() => send("players")}>Jugadores</button>
    <button disabled={!live} onclick={() => (msgOpen = !msgOpen)}>Mensaje a todos</button>
    <button class="ghost" onclick={() => run(() => api.openLog(inst.id))} title="Abrir el registro guardado en disco">Abrir log</button>
    <button class="ghost" onclick={() => (lines = [])} title="Limpiar la vista">Limpiar</button>
  </div>
  {#if inst.reattached}
    <div class="notice">Servidor recuperado: la consola no está disponible; detenlo para recuperar el control.</div>
  {/if}
  {#if msgOpen}
    <div class="bar">
      <input type="text" class="grow" placeholder="Mensaje para todos los jugadores" bind:value={msg}
        onkeydown={(e) => e.key === "Enter" && sendMsg()} />
      <button class="primary" onclick={sendMsg}>Enviar</button>
    </div>
  {/if}
  {#if !live && !inst.reattached && lines.length}
    <div class="notice old">Registro de la última vez que se encendió en esta PC. Al iniciar de nuevo empieza limpio.</div>
  {/if}
  <div class="log mono" class:old={!live && !inst.reattached} bind:this={box} onscroll={onScroll}>
    {#each shown as l, i (i)}<div class="ln {cls(l)}">{l}</div>{/each}
    {#if !shown.length}<div class="empty">{lines.length ? "Nada coincide con el filtro." : "Sin salida: el servidor aún no se ha encendido en esta PC."}</div>{/if}
  </div>
  {#if paused}<button class="jump" onclick={jump}>↓ Ir al final</button>{/if}
  <div class="bar cmd">
    <span class="mono prompt">›</span>
    <input type="text" class="mono grow" placeholder={live ? "Escribe un comando y pulsa Intro" : inst.reattached ? "Consola no disponible (servidor recuperado)" : "El servidor no está en marcha"}
      disabled={!live} bind:value={cmd} onkeydown={key} />
    <button class="primary" disabled={!live || !cmd.trim()} onclick={submit}>Enviar</button>
  </div>
</div>

<style>
  .wrap { flex: 1; min-height: 0; display: flex; flex-direction: column; padding: 12px 22px 16px; gap: 8px; position: relative; }
  .bar { display: flex; gap: 8px; align-items: center; }
  .log { flex: 1; min-height: 0; overflow: auto; background: #090b0d; border: 1px solid var(--line); border-radius: 8px;
    padding: 8px 12px; font-size: 12px; line-height: 1.5; user-select: text; }
  .log.old { opacity: .6; }
  .notice.old { font-size: 12px; color: var(--faint); }
  .ln { white-space: pre-wrap; word-break: break-all; color: #b9c1cb; }
  .ln.warn { color: var(--warn); } .ln.err { color: var(--bad); }
  .empty { color: var(--faint); font-family: var(--sans); padding: 8px 0; }
  .jump { position: absolute; right: 40px; bottom: 78px; background: var(--accent); color: var(--accent-ink); border-color: var(--accent); font-weight: 600; }
  .prompt { color: var(--accent); font-size: 16px; }
</style>
