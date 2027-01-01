<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';

  function confirmDelete(runId: string): void {
    if (window.confirm(t(store.lang, 'delete_run_confirm'))) void store.deleteRun(runId);
  }
</script>

<section class="side-section history-section">
  <div class="sec-head">
    <span class="sec-title">{t(store.lang, 'scan_history')}</span>
    <span class="sec-actions">
      <button class="icon-btn" title={t(store.lang, 'refresh')} onclick={() => void store.refreshRunHistory(0)}><Icon name="refresh" size={13} /></button>
    </span>
  </div>
  <div class="sec-body compact-list">
    {#if store.persistentRuns.length === 0}
      <div class="dim">{t(store.lang, 'no_history')}</div>
    {:else}
      {#each store.persistentRuns.slice(0, 8) as run (run.summary.run_id)}
        <div class="list-row history-row">
          <button class="report-open" onclick={() => store.openRun(run.summary.run_id)}>
            <Icon name="chart" size={13} />
            <span class="history-row-text"><strong>{run.summary.connection_label}</strong><small>{run.summary.status} · {run.summary.findings_total} {t(store.lang, 'findings')}</small></span>
          </button>
          <button class="icon-btn danger" title={t(store.lang, 'delete_run')} aria-label={t(store.lang, 'delete_run')} onclick={() => confirmDelete(run.summary.run_id)}><Icon name="trash" size={12} /></button>
        </div>
      {/each}
    {/if}
  </div>
</section>
