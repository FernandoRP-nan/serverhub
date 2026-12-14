<script lang="ts">
  import { api } from "../lib/api";
  import { run } from "../lib/store.svelte";
  import type { CloudInput, TestReport } from "../lib/types";

  let { value = $bindable(), report = $bindable(null), compact = false }:
    { value: CloudInput; report: TestReport | null; compact?: boolean } = $props();
  let testing = $state(false);

  const test = async () => {
    testing = true; report = null;
    report = (await run(() => api.cloudTest(value))) ?? null;
    testing = false;
  };
  // cualquier cambio invalida la prueba anterior
  const touched = () => { report = null; };
</script>

<div class="f">
  <label class="field"><span class="lbl">Proveedor</span>
    <select bind:value={value.provider} onchange={touched}>
      <option value="r2">Cloudflare R2 (recomendado, 10 GB gratis)</option>
      <option value="b2">Backblaze B2</option>
      <option value="s3">S3 personalizado</option>
    </select>
  </label>

  {#if value.provider === "r2"}
    {#if !compact}
      <details class="guide">
        <summary>Cómo crear tu nube en Cloudflare R2 (gratis, 5 minutos)</summary>
        <ol>
          <li>Crea una cuenta en <b>cloudflare.com</b> (hace falta una tarjeta de verificación, pero el plan gratuito no cobra).</li>
          <li>En el panel, entra en <b>R2 Object Storage</b> y actívalo.</li>
          <li><b>Create bucket</b> y ponle el nombre <span class="mono">serverhub</span>.</li>
          <li>En R2, abre <b>Manage API tokens</b> → <b>Create API token</b>.</li>
          <li>Permisos: <b>Object Read &amp; Write</b>, limitado solo al bucket <span class="mono">serverhub</span>.</li>
          <li>Copia el <b>Access Key ID</b> y el <b>Secret Access Key</b> (el secreto solo se muestra una vez).</li>
          <li>Copia también tu <b>Account ID</b> (aparece en la página principal de R2 o en la dirección del panel).</li>
        </ol>
      </details>
    {/if}
    <label class="field"><span class="lbl">Account ID</span>
      <input type="text" class="mono" bind:value={value.accountId} oninput={touched} placeholder="32 letras y números" autocomplete="off" /></label>
  {:else}
    <label class="field"><span class="lbl">Endpoint</span>
      <input type="text" class="mono" bind:value={value.endpoint} oninput={touched}
        placeholder={value.provider === "b2" ? "https://s3.us-west-004.backblazeb2.com" : "https://mi-servidor-s3.ejemplo.com"} autocomplete="off" /></label>
    <label class="field"><span class="lbl">Región (opcional)</span>
      <input type="text" class="mono" bind:value={value.region} oninput={touched} placeholder={value.provider === "b2" ? "us-west-004" : "us-east-1"} autocomplete="off" /></label>
  {/if}

  <label class="field"><span class="lbl">Bucket</span>
    <input type="text" class="mono" bind:value={value.bucket} oninput={touched} placeholder="serverhub" autocomplete="off" /></label>
  <label class="field"><span class="lbl">Access Key ID</span>
    <input type="text" class="mono" bind:value={value.accessKeyId} oninput={touched} autocomplete="off" /></label>
  <label class="field"><span class="lbl">Secret Access Key</span>
    <input type="password" class="mono" bind:value={value.secret} oninput={touched} autocomplete="off" /></label>

  <div class="row">
    <button type="button" onclick={test} disabled={testing || !value.bucket.trim() || !value.accessKeyId.trim() || !value.secret.trim()}>
      {testing ? "Probando…" : "Probar conexión"}</button>
    {#if report}<span class={report.ok ? "okt" : "badt"}>{report.ok ? "✓" : "✕"} {report.message}</span>{/if}
  </div>
  {#if report}
    <ul class="steps">
      {#each report.steps as s}
        <li class={s.ok ? "ok" : "bad"}><span>{s.ok ? "✓" : "!"}</span> {s.name}{#if s.detail}<span class="dim"> — {s.detail}</span>{/if}</li>
      {/each}
    </ul>
    {#if report.ok && !report.atomicLock}
      <div class="notice small">Este almacén no admite bloqueo atómico: funciona, pero si dos amigos pulsan «Iniciar» en el mismo segundo podrían pisarse. Cloudflare R2 sí lo admite.</div>
    {/if}
  {/if}
</div>

<style>
  .f { display: grid; gap: 10px; }
  .guide { border: 1px solid var(--line-2); border-radius: 6px; padding: 6px 10px; background: var(--panel); }
  .guide summary { cursor: pointer; color: var(--accent); font-size: 12.5px; }
  .guide ol { margin: 8px 0 2px; padding-left: 18px; display: grid; gap: 4px; font-size: 12.5px; }
  .steps { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; font-size: 12px; }
  .steps li.ok span:first-child { color: var(--ok); } .steps li.bad span:first-child { color: var(--warn); }
  .okt { color: var(--ok); } .badt { color: var(--bad); }
</style>
