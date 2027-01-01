<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import { calculateThroughput, estimateRemainingSeconds } from '../lib/workbenchMetrics';
  import Badge from './Badge.svelte';
  import ProgressBar from './ProgressBar.svelte';
  import Icon from './Icon.svelte';

  const p = $derived(store.progress);
  const throughput = $derived(calculateThroughput(store.progressSamples));
  const eta = $derived(
    p && store.runEstimatedRows !== null
      ? estimateRemainingSeconds(store.progressSamples, store.runEstimatedRows)
      : null,
  );
  const analyzed = $derived(p?.stats?.rows_analyzed ?? p?.rows_scanned ?? 0);
  const fetched = $derived(p?.stats?.rows_fetched ?? p?.rows_scanned ?? 0);
  const sampled = $derived(p?.stats?.rows_sampled ?? 0);
  const failed = $derived(p?.tables_failed ?? 0);
  const running = $derived(p ? Math.max(0, p.tables_total - p.tables_done - failed) : 0);
  const pct = $derived(p && p.tables_total > 0 ? (p.tables_done / p.tables_total) * 100 : 0);
  const sampledCoverage = $derived(
    p && (sampled < fetched || (store.currentRunOptions?.sample_rate ?? 1) < 1),
  );

  function statusTone(status: string): 'dim' | 'accent' | 'ok' | 'warn' | 'error' {
    if (status === 'done') return 'ok';
    if (status === 'failed') return 'error';
    if (status === 'partial' || status === 'cancelled' || status === 'paused') return 'warn';
    if (status === 'running' || status === 'pending') return 'accent';
    return 'dim';
  }

  function numberText(value: number | undefined): string {
    return value === undefined ? '—' : value.toLocaleString(store.lang === 'ko' ? 'ko-KR' : 'en-US');
  }
</script>

<section class="scan-progress-view">
  <div class="workbench-heading">
    <div><div class="section-kicker">{t(store.lang, 'current_run')}</div><h2 class="view-title">{t(store.lang, 'scan_progress')}</h2></div>
    {#if p}<Badge text={t(store.lang, `status_${p.status}`)} tone={statusTone(p.status)} />{/if}
  </div>
  {#if !p}
    <div class="empty-hint"><Icon name="chart" size={18} /><p>{t(store.lang, 'no_current_run')}</p><button class="btn btn-sm" onclick={() => store.selectActivity('scan')}>{t(store.lang, 'scan_configuration')}</button></div>
  {:else}
    <div class="progress-run-header"><span class="mono">{p.run_id}</span><button class="btn btn-sm" disabled={store.scanning} onclick={() => store.openRun(p.run_id)}>{t(store.lang, 'open_results')}</button></div>
    <ProgressBar value={pct} label={`${p.tables_done}/${p.tables_total} ${t(store.lang, 'tables')}`} />
    <div class="progress-stat-grid workbench-metrics">
      <div><span>{t(store.lang, 'tables_total')}</span><strong>{p.tables_total}</strong></div>
      <div><span>{t(store.lang, 'tables_done')}</span><strong>{p.tables_done}</strong></div>
      <div><span>{t(store.lang, 'tables_running')}</span><strong>{running}</strong></div>
      <div><span>{t(store.lang, 'tables_failed')}</span><strong class={failed > 0 ? 'error-text' : ''}>{failed}</strong></div>
      <div><span>{t(store.lang, 'rows_fetched')}</span><strong>{numberText(fetched)}</strong></div>
      <div><span>{t(store.lang, 'rows_sampled')}</span><strong>{numberText(sampled)}</strong></div>
      <div><span>{t(store.lang, 'rows_analyzed')}</span><strong>{numberText(analyzed)}</strong></div>
      <div><span>{t(store.lang, 'finding_count')}</span><strong>{numberText(p.findings_total)}</strong></div>
      <div><span>{t(store.lang, 'throughput_rows_sec')}</span><strong>{throughput === null ? t(store.lang, 'unknown') : throughput.toFixed(1)}</strong></div>
      <div><span>{t(store.lang, 'eta_estimated')}</span><strong>{eta === null ? t(store.lang, 'unknown') : `${Math.ceil(eta / 60)} min`}</strong></div>
    </div>
    <p class="metric-note">{t(store.lang, 'throughput_note')}{store.runEstimatedRows === null ? ` ${t(store.lang, 'eta_unknown_note')}` : ` ${t(store.lang, 'eta_estimate_note')}`}</p>
    {#if sampledCoverage}
      <div class="warn-box coverage-warning"><Icon name="warning" size={13} />{t(store.lang, 'sampling_coverage_warning')}</div>
    {/if}
    <div class="coverage-note"><strong>{t(store.lang, 'coverage')}</strong><p>{t(store.lang, 'coverage_observed_note')}</p>{#if store.currentRunOptions}<p class="mono">{t(store.lang, 'sample_rate')}: {store.currentRunOptions.sample_rate} · {t(store.lang, 'max_rows')}: {store.currentRunOptions.max_rows}</p>{/if}</div>
    <dl class="detail-list progress-detail-list">
      <div><dt>{t(store.lang, 'current_table')}</dt><dd class="mono">{p.current_table ?? '—'}</dd></div>
      <div><dt>{t(store.lang, 'table_rows')}</dt><dd class="mono">{numberText(p.rows_in_table)}</dd></div>
      <div><dt>{t(store.lang, 'run_state')}</dt><dd>{t(store.lang, `status_${p.status}`)}</dd></div>
      {#if p.message}<div><dt>{t(store.lang, 'message')}</dt><dd>{p.message}</dd></div>{/if}
    </dl>
    <div class="section-title">{t(store.lang, 'persistence')}</div>
    <div class="persistence-note">
      {#if store.currentRunStored}
        <p>{t(store.lang, 'persisted_summary_available')}</p>
        {#each store.currentRunStored.summary.persistence_notes ?? [] as note}<p class="dim">{note}</p>{/each}
      {:else}
        <p>{t(store.lang, 'persistence_pending_note')}</p>
      {/if}
      <button class="btn btn-sm" onclick={() => void store.refreshCurrentRunSummary()} disabled={!store.runId}>{t(store.lang, 'refresh')}</button>
    </div>
  {/if}
</section>
