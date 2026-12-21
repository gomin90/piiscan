<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';

let logEl = $state<HTMLDivElement | null>(null);

// keep the log pinned to the bottom
$effect(() => {
  void store.logs.length;
  if (logEl) logEl.scrollTop = logEl.scrollHeight;
});

function ts(ms: number): string {
  return new Date(ms).toLocaleTimeString();
}
</script>

<div class="output-panel" class:collapsed={!store.outputOpen}>
  <div class="output-head" onclick={() => (store.outputOpen = !store.outputOpen)}>
    <span>{store.outputOpen ? '▾' : '▸'} {t(store.lang, 'output')}</span>
    <span class="spacer"></span>
    <button
      class="btn btn-sm"
      onclick={(e) => {
        e.stopPropagation();
        store.clearLogs();
      }}
    >{t(store.lang, 'clear')}</button>
  </div>
  <div class="output-body" bind:this={logEl}>
    {#each store.logs as entry (entry.ts + entry.message)}
      <div class="log-line {entry.level}">
        <span class="ts">{ts(entry.ts)}</span>[{entry.level}] {entry.message}
      </div>
    {/each}
  </div>
</div>