<script lang="ts">
  import { onMount } from "svelte";
  import { api, events } from "../lib/api";
  import { run, isActive } from "../lib/store.svelte";
  import type { InstanceInfo, MetricsView, MetricSample } from "../lib/types";

  let { inst }: { inst: InstanceInfo } = $props();
  let view = $state<MetricsView | null>(null);
  const active = $derived(isActive(inst.status));
  const W = 640, H = 120;

  async function load() {
    const v = await run(() => api.getMetrics(inst.id));
    if (v) view = v;
  }

  onMount(() => {
    load();
    const t = setInterval(load, 5000);
    const un = events.onMetricsAlert((id) => { if (id === inst.id) load(); });
    return () => { clearInterval(t); un.then((f) => f()); };
  });
  $effect(() => { void inst.id; load(); });

  const samples = $derived(view?.samples ?? []);
  const last = $derived(samples.length ? samples[samples.length - 1] : null);

  /** Línea y área de una serie sobre una escala 0..max, repartida a lo ancho del tiempo cubierto. */
  function path(vals: (number | null)[], max: number): { line: string; area: string } {
    const n = vals.length;
    if (n < 2) return { line: "", area: "" };
    const pts: string[] = [];
    vals.forEach((v, i) => {
      if (v == null) return;
      const x = (i / (n - 1)) * W;
      const y = H - Math.min(1, v / max) * (H - 4) - 2;
      pts.push(`${x.toFixed(1)},${y.toFixed(1)}`);
    });
    if (pts.length < 2) return { line: "", area: "" };
    const line = "M" + pts.join("L");
    return { line, area: `${line}L${W},${H}L0,${H}Z` };
  }

  const ramMax = $derived(Math.max(1, view?.totalRamMb ?? 1));
  const playersMax = $derived(Math.max(4, ...samples.map((s: MetricSample) => s.players ?? 0)));
  const cpuP = $derived(path(samples.map((s) => s.cpu), 100));
  const ramP = $derived(path(samples.map((s) => s.ramMb), ramMax));
  const plP = $derived(path(samples.map((s) => s.players), playersMax));

  const span = $derived.by(() => {
    if (samples.length < 2) return "";
    const m = Math.round((samples[samples.length - 1].t - samples[0].t) / 60000);
    return m < 1 ? "menos de 1 min" : `últimos ${m} min`;
  });
  const gb = (mb: number) => (mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${mb} MB`);
</script>

<div class="wrap">
  {#if view?.alert}
    <div class="alert" role="alert"><b>El servidor va justo.</b> {view.alert.message}</div>
  {/if}

  {#if !active && !samples.length}
    <p class="dim">Enciende el servidor para ver cómo rinde. Aquí aparecerán las gráficas de procesador, memoria y jugadores de la última hora.</p>
  {:else if samples.length < 2}
    <p class="dim">Midiendo… las gráficas aparecen en unos segundos.</p>
  {:else}
    <p class="dim small">{span}{active ? "" : " · el servidor está detenido; se muestra la última medición"}</p>

    {#each [
      { title: "Procesador", now: `${(last?.cpu ?? 0).toFixed(0)} %`, p: cpuP, top: "100 %", color: "var(--accent)" },
      { title: "Memoria del servidor", now: gb(last?.ramMb ?? 0), p: ramP, top: gb(ramMax) + " (equipo)", color: "var(--ok)" },
      { title: "Jugadores", now: last?.players == null ? "sin dato" : String(last.players), p: plP, top: String(playersMax), color: "#6aa7ff" },
    ] as g}
      <section class="card">
        <header><span>{g.title}</span><b>{g.now}</b></header>
        <svg viewBox="0 0 {W} {H}" preserveAspectRatio="none" role="img" aria-label={g.title}>
          <line x1="0" y1={H / 2} x2={W} y2={H / 2} class="grid" />
          {#if g.p.area}<path d={g.p.area} fill={g.color} fill-opacity="0.15" />{/if}
          {#if g.p.line}<path d={g.p.line} fill="none" stroke={g.color} stroke-width="2" vector-effect="non-scaling-stroke" />{/if}
        </svg>
        <div class="scale"><span>0</span><span>máx. {g.top}</span></div>
      </section>
    {/each}
    <p class="dim small">Se avisa si el procesador pasa del 90 % o la memoria del equipo del 92 % durante un minuto seguido.</p>
  {/if}
</div>

<style>
  .wrap { display: flex; flex-direction: column; gap: 12px; padding: 14px 22px; overflow: auto; }
  .dim { color: var(--dim); margin: 0; }
  .small { font-size: 12px; }
  .alert { border: 1px solid var(--bad); background: color-mix(in srgb, var(--bad) 12%, var(--panel)); border-radius: 8px; padding: 10px 12px; }
  .card { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 10px 12px; }
  header { display: flex; justify-content: space-between; margin-bottom: 6px; }
  svg { width: 100%; height: 120px; display: block; background: var(--panel-2); border-radius: 4px; }
  .grid { stroke: var(--line-2); stroke-dasharray: 3 4; stroke-width: 1; vector-effect: non-scaling-stroke; }
  .scale { display: flex; justify-content: space-between; font-size: 11px; color: var(--dim); margin-top: 2px; }
</style>
