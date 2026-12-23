<script lang="ts">
  import "./app.css";
  import { app, init, selected, openDialog } from "./lib/store.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import ServerView from "./components/ServerView.svelte";
  import Dialogs from "./components/Dialogs.svelte";
  import QuitDialog from "./components/QuitDialog.svelte";
  import Toasts from "./components/Toasts.svelte";
  import UpdateBanner from "./components/UpdateBanner.svelte";
  import { initUpdater } from "./lib/updater.svelte";

  $effect(() => { init(); initUpdater(); });
  const inst = $derived(selected());
</script>

<div class="shell">
  <Sidebar />
  <main>
    {#if !app.loaded}
      <div class="empty dim">Cargando…</div>
    {:else if inst}
      <ServerView {inst} />
    {:else}
      <div class="empty">
        <div class="glyph">▣</div>
        <h2>Aún no hay servidores</h2>
        <p class="dim">Crea uno para instalarlo, configurarlo y gestionarlo desde aquí.</p>
        <button class="primary big" onclick={() => openDialog({ kind: "new" })}>Instala tu primer servidor</button>
        <button class="ghost" onclick={() => openDialog({ kind: "import" })}>¿Ya tienes un mundo o servidor? Importarlo</button>
        <button class="ghost" onclick={() => openDialog({ kind: "join" })}>¿Te invitó un amigo? Unirse con código</button>
      </div>
    {/if}
  </main>
</div>
<Dialogs />
{#if app.quitAsk}<QuitDialog />{/if}
<Toasts />
<UpdateBanner />

<style>
  .shell { display: flex; height: 100vh; }
  main { flex: 1; min-width: 0; display: flex; }
  .empty { margin: auto; text-align: center; display: grid; gap: 8px; justify-items: center; }
  .glyph { font-size: 44px; color: var(--accent); line-height: 1; }
  h2 { margin: 0; font-size: 18px; } p { margin: 0 0 8px; }
</style>
