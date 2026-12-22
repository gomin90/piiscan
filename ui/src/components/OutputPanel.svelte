<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Icon from './Icon.svelte';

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

<div class="output-panel {store.outputOpen ? '' : 'collapsed'}">
  <div class="output-head">
    <div class="panel-tabs">
      <button class="panel-tab {store.outputOpen ? 'active' : ''}" onclick={() => (store.outputOpen = true)}>
        <Icon name="info" size={14} /> {t(store.lang, 'output')}
      </button>
    </div>
    <div class="panel-actions">
      <button class="icon-btn" title={t(store.lang, 'clear')} onclick={() => store.clearLogs()}>
        <Icon name="trash" size={14} />
      </button>
      <button
        class="icon-btn"
        title={store.outputOpen ? t(store.lang, 'close') : t(store.lang, 'output')}
        onclick={() => (store.outputOpen = !store.outputOpen)}
      >
        <Icon name={store.outputOpen ? 'chevron-down' : 'chevron-up'} size={14} />
      </button>
    </div>
  </div>
  <div class="output-body" bind:this={logEl}>
    {#each store.logs as entry (entry.ts + entry.message)}
      <div class="log-line {entry.level}">
        <span class="ts">{ts(entry.ts)}</span>[{entry.level}] {entry.message}
      </div>
    {/each}
  </div>
</div>