<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import Badge from './Badge.svelte';
  import Icon from './Icon.svelte';

  function statusTone(status: string): 'dim' | 'accent' | 'ok' | 'warn' | 'error' {
    if (status === 'done') return 'ok';
    if (status === 'failed') return 'error';
    if (status === 'partial' || status === 'cancelled' || status === 'paused') return 'warn';
    if (status === 'running' || status === 'pending') return 'accent';
    return 'dim';
  }

  function dateText(value: string): string {
    const date = new Date(value);
    return Number.isNaN(date.getTime()) ? value : date.toLocaleString(store.lang === 'ko' ? 'ko-KR' : 'en-US');
  }

  function confirmDelete(runId: string): void {
    if (window.confirm(t(store.lang, 'delete_run_confirm'))) void store.deleteRun(runId);
  }
</script>

<section class="workspace-overview" aria-labelledby="workspace-title">
  <div class="workbench-heading">
    <div>
      <div class="section-kicker">{t(store.lang, 'workbench')}</div>
      <h1 id="workspace-title" class="view-title">{t(store.lang, 'overview')}</h1>
      <p class="view-description">{t(store.lang, 'workbench_description')}</p>
    </div>
    <div class="heading-actions">
      <button class="btn btn-sm" onclick={() => store.selectActivity('connections')}>
        <Icon name="database" size={13} /> {t(store.lang, 'connections')}
      </button>
      <button class="btn btn-sm btn-primary" onclick={() => store.selectActivity('scan')}>
        <Icon name="play" size={13} /> {t(store.lang, 'new_scan')}
      </button>
    </div>
  </div>

  <div class="workspace-facts" aria-label={t(store.lang, 'workspace_summary')}>
    <div><span>{t(store.lang, 'connection')}</span><strong>{store.activeConnection?.name ?? t(store.lang, 'none_selected')}</strong></div>
    <div><span>{t(store.lang, 'scan_targets')}</span><strong>{store.scanTargets.length}</strong></div>
    <div><span>{t(store.lang, 'run_state')}</span><strong>{store.progress ? t(store.lang, `status_${store.progress.status}`) : t(store.lang, 'idle')}</strong></div>
  </div>

  <div class="section-title">{t(store.lang, 'scan_history')}</div>
  {#if store.persistentRuns.length === 0}
    <div class="empty-hint"><Icon name="database" size={18} /><p>{t(store.lang, 'no_history')}</p></div>
  {:else}
    <div class="table-card history-table-card">
      <table class="grid-table history-table">
        <thead><tr><th>{t(store.lang, 'run')}</th><th>{t(store.lang, 'connection')}</th><th>{t(store.lang, 'status')}</th><th>{t(store.lang, 'tables')}</th><th>{t(store.lang, 'rows_analyzed')}</th><th>{t(store.lang, 'findings')}</th><th>{t(store.lang, 'started_at')}</th><th></th></tr></thead>
        <tbody>
          {#each store.persistentRuns as run (run.summary.run_id)}
            <tr>
              <td class="mono">{run.summary.run_id}</td>
              <td>{run.summary.connection_label}</td>
              <td><Badge text={t(store.lang, `status_${run.summary.status}`)} tone={statusTone(run.summary.status)} /></td>
              <td class="mono">{run.summary.tables_done}/{run.summary.tables_total}</td>
              <td class="mono">{run.coverage.rows_analyzed}</td>
              <td class="mono">{run.summary.findings_total}</td>
              <td>{dateText(run.summary.started_at)}</td>
              <td><div class="row"><button class="btn btn-sm" onclick={() => store.openRun(run.summary.run_id)}>{t(store.lang, 'open')}</button><button class="btn btn-sm btn-danger" title={t(store.lang, 'delete_run')} onclick={() => confirmDelete(run.summary.run_id)}>{t(store.lang, 'delete_run')}</button></div></td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <div class="pagination-row">
      <button class="btn btn-sm" disabled={store.runHistoryOffset === 0} onclick={() => void store.refreshRunHistory(Math.max(0, store.runHistoryOffset - 50))}>{t(store.lang, 'previous')}</button>
      <span class="dim">{store.runHistoryOffset + 1}–{store.runHistoryOffset + store.persistentRuns.length}</span>
      <button class="btn btn-sm" disabled={!store.runHistoryHasMore} onclick={() => void store.refreshRunHistory(store.runHistoryOffset + 50)}>{t(store.lang, 'next')}</button>
    </div>
  {/if}
</section>
