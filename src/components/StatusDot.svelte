<script lang="ts">
  import type { ServerStatus } from "../lib/types";
  let { status, size = 9 }: { status: ServerStatus; size?: number } = $props();
</script>

<span class="dot {status}" style="width:{size}px;height:{size}px"></span>

<style>
  .dot { display: inline-block; border-radius: 50%; flex: none; background: var(--off); }
  .running { background: var(--ok); box-shadow: 0 0 7px color-mix(in srgb, var(--ok) 70%, transparent); }
  .starting, .updating, .stopping { background: var(--warn); animation: pulse 1.2s ease-in-out infinite; }
  .crashed, .updateFailed { background: var(--bad); }
  @keyframes pulse { 50% { opacity: .35; } }
</style>
