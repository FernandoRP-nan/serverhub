<script lang="ts">
  import { playersApi } from "../lib/playersApi";
  import { run } from "../lib/store.svelte";
  import type { InstanceInfo } from "../lib/types";
  import type { ScheduledTask, ScheduleView, TaskKind, TaskMode } from "../lib/playersTypes";

  let { inst }: { inst: InstanceInfo } = $props();
  let view = $state<ScheduleView | null>(null);
  let busy = $state(false);
  let say = $state("");

  type Draft = { id: string; name: string; kind: TaskKind; text: string; mode: TaskMode; everyMin: number; at: string };
  const blank = (): Draft => ({ id: "", name: "", kind: "announce", text: "", mode: "every", everyMin: 30, at: "20:00" });
  let draft = $state<Draft>(blank());
  const editing = $derived(draft.id !== "");

  const live = $derived(!!view?.running);
  const KINDS: [TaskKind, string][] = [["announce", "Anuncio a todos"], ["quick", "Botón rápido"], ["command", "Comando de consola"]];
  const kinds = $derived(KINDS.filter(([k]) => (k === "announce" ? view?.canAnnounce : k === "quick" ? (view?.quick.length ?? 0) > 0 : true)));

  async function load() {
    const v = await run(() => playersApi.getSchedule(inst.id));
    if (v) view = v;
  }
  $effect(() => {
    void inst.id; void inst.status;
    load();
  });

  async function quick(id: string, label: string) {
    busy = true;
    await run(() => playersApi.runQuick(inst.id, id), label);
    busy = false;
  }
  async function announce() {
    const t = say.trim();
    if (!t) return;
    busy = true;
    const r = await run(() => playersApi.sendAnnouncement(inst.id, t), "Anuncio enviado");
    busy = false;
    if (r !== undefined) say = "";
  }

  async function saveTasks(tasks: ScheduledTask[], ok?: string) {
    busy = true;
    const r = await run(() => playersApi.setSchedule(inst.id, tasks), ok);
    busy = false;
    if (r && view) view = { ...view, tasks: r };
    return r;
  }
  async function submit() {
    if (!view) return;
    const t: ScheduledTask = { ...draft, enabled: view.tasks.find((x) => x.id === draft.id)?.enabled ?? true };
    const tasks = editing ? view.tasks.map((x) => (x.id === t.id ? t : x)) : [...view.tasks, t];
    if (await saveTasks(tasks, editing ? "Tarea guardada" : "Tarea añadida")) draft = blank();
  }
  const toggle = (t: ScheduledTask) => view && saveTasks(view.tasks.map((x) => (x.id === t.id ? { ...x, enabled: !x.enabled } : x)));
  async function remove(t: ScheduledTask) {
    if (!view || !confirm(`¿Quitar la tarea «${t.name}»?`)) return;
    if (draft.id === t.id) draft = blank();
    await saveTasks(view.tasks.filter((x) => x.id !== t.id));
  }
  const edit = (t: ScheduledTask) => (draft = { id: t.id, name: t.name, kind: t.kind, text: t.text, mode: t.mode, everyMin: t.everyMin, at: t.at });
  const now = (t: ScheduledTask) => run(() => playersApi.runTaskNow(inst.id, t.id), "Ejecutada");
  const setKind = (k: TaskKind) => (draft = { ...draft, kind: k, text: k === "quick" ? (view?.quick[0]?.id ?? "") : "" });

  const when = (t: ScheduledTask) =>
    t.mode === "daily" ? `cada día a las ${t.at}` : t.everyMin % 60 === 0 ? `cada ${t.everyMin / 60} h` : `cada ${t.everyMin} min`;
  const what = (t: ScheduledTask) =>
    t.kind === "quick" ? (view?.quick.find((q) => q.id === t.text)?.label ?? t.text) : t.kind === "announce" ? `«${t.text}»` : t.text;
  const valid = $derived(draft.text.trim().length > 0 && (draft.mode === "daily" ? /^\d{1,2}:\d{2}$/.test(draft.at) : draft.everyMin >= 1));
</script>

<div class="pane">
  {#if !view}
    <div class="empty">Cargando…</div>
  {:else}
    {#if !live}<div class="notice">El servidor está apagado: los botones se activan al encenderlo. Las tareas corren solas mientras esté encendido en esta PC.</div>{/if}

    <section>
      <div class="bar"><b>Botones rápidos</b></div>
      {#if view.quick.length}
        <div class="btns">
          {#each view.quick as q (q.id)}
            <button onclick={() => quick(q.id, q.label)} disabled={busy || !live} title={q.command}>{q.label}</button>
          {/each}
        </div>
      {:else}
        <div class="empty">Este juego no tiene botones rápidos.</div>
      {/if}
      {#if view.canAnnounce}
        <div class="add">
          <input type="text" placeholder="Mensaje para todos los jugadores" bind:value={say} maxlength="200" disabled={busy || !live}
            onkeydown={(e) => e.key === "Enter" && announce()} />
          <button class="primary" onclick={announce} disabled={busy || !live || !say.trim()}>Enviar anuncio</button>
        </div>
      {/if}
    </section>

    <section>
      <div class="bar"><b>Tareas programadas</b><span class="dim small">{view.tasks.length}</span><span class="badge">solo en esta PC</span></div>
      <div class="list">
        {#each view.tasks as t (t.id)}
          <div class="item" class:off={!t.enabled}>
            <label class="sw" title={t.enabled ? "Desactivar" : "Activar"}>
              <input type="checkbox" checked={t.enabled} disabled={busy} onchange={() => toggle(t)} />
            </label>
            <div class="nm"><span class="n">{t.name}</span>
              <span class="dim small">{when(t)} · {what(t)}</span></div>
            <button class="ghost" onclick={() => now(t)} disabled={busy || !live}>Ejecutar ahora</button>
            <button class="ghost" onclick={() => edit(t)} disabled={busy}>Editar</button>
            <button class="ghost bad" onclick={() => remove(t)} disabled={busy}>Quitar</button>
          </div>
        {:else}
          <div class="empty">Todavía no hay tareas. Crea una abajo, por ejemplo un anuncio cada 30 minutos o guardar el mundo cada hora.</div>
        {/each}
      </div>
    </section>

    <section class="form">
      <div class="bar"><b>{editing ? "Editar tarea" : "Nueva tarea"}</b></div>
      <div class="grid">
        <label>Tipo
          <select value={draft.kind} onchange={(e) => setKind(e.currentTarget.value as TaskKind)}>
            {#each kinds as [k, l]}<option value={k}>{l}</option>{/each}
          </select>
        </label>
        <label class="wide">
          {draft.kind === "announce" ? "Mensaje" : draft.kind === "quick" ? "Acción" : "Comando (sin la barra inicial)"}
          {#if draft.kind === "quick"}
            <select bind:value={draft.text}>{#each view.quick as q}<option value={q.id}>{q.label}</option>{/each}</select>
          {:else}
            <input type="text" bind:value={draft.text} maxlength="200"
              placeholder={draft.kind === "announce" ? "Recuerden guardar su progreso" : "weather clear"} />
          {/if}
        </label>
        <label>Cuándo
          <select bind:value={draft.mode}>
            <option value="every">Cada cierto tiempo</option>
            <option value="daily">Cada día a una hora</option>
          </select>
        </label>
        {#if draft.mode === "every"}
          <label>Cada
            <span class="inline"><input type="number" min="1" max="1440" bind:value={draft.everyMin} style="width:80px" /> min</span>
          </label>
        {:else}
          <label>Hora (de esta PC)<input type="time" bind:value={draft.at} /></label>
        {/if}
        <label>Nombre (opcional)<input type="text" bind:value={draft.name} maxlength="60" placeholder="Mi tarea" /></label>
      </div>
      <div class="add">
        <button class="primary" onclick={submit} disabled={busy || !valid}>{editing ? "Guardar cambios" : "Añadir tarea"}</button>
        {#if editing}<button class="ghost" onclick={() => (draft = blank())}>Cancelar</button>{/if}
      </div>
      <p class="hint">Las tareas por tiempo empiezan a contar cuando el servidor está listo. Si lo enciendes después de la hora de una tarea diaria, esa tarea espera al día siguiente.</p>
    </section>
  {/if}
</div>

<style>
  .pane { flex: 1; min-height: 0; overflow: auto; padding: 14px 22px 20px; display: flex; flex-direction: column; gap: 10px; }
  section { display: flex; flex-direction: column; gap: 8px; margin-bottom: 6px; }
  .bar { display: flex; align-items: center; gap: 10px; }
  .badge { font-size: 10.5px; color: var(--faint); border: 1px solid var(--line-2); border-radius: 99px; padding: 0 8px; }
  .btns { display: flex; flex-wrap: wrap; gap: 8px; }
  .add { display: flex; gap: 8px; } .add input { flex: 1; }
  .list { display: flex; flex-direction: column; gap: 6px; }
  .item { display: flex; align-items: center; gap: 8px; background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 8px 14px; }
  .item.off .n { color: var(--faint); text-decoration: line-through; }
  .nm { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
  .n { font-weight: 550; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .small { font-size: 11.5px; } .dim { color: var(--faint); }
  .hint { margin: 0; color: var(--faint); font-size: 11.5px; }
  .empty { color: var(--faint); padding: 8px 0; }
  .bad { color: var(--bad); }
  .notice { border: 1px solid var(--warn); background: color-mix(in srgb, var(--warn) 10%, var(--panel)); border-radius: 8px; padding: 8px 12px; }
  .form { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 12px 14px; }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(200px, 1fr)); gap: 10px; }
  .grid label { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--dim); }
  .grid .wide { grid-column: span 2; }
  .inline { display: flex; align-items: center; gap: 6px; }
  .sw input { margin: 0; cursor: pointer; }
</style>
