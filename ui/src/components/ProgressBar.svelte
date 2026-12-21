<script lang="ts">
let { value, label }: { value: number; label?: string } = $props();

const pct = $derived(Math.max(0, Math.min(100, value)));
</script>

<div class="progress">
  <div class="progress-fill" style:width="{pct}%"></div>
</div>
{#if label}
  <div class="progress-label">{label}</div>
{/if}