<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import { api } from '../lib/tauri';
  import { calculateThroughput, estimateRemainingSeconds } from '../lib/workbenchMetrics';
  import type { Page, ScanErrorRecord, TableProgressRecord } from '../lib/types';
  import Icon from './Icon.svelte';
  import Badge from './Badge.svelte';

  type OutputTab = 'logs' | 'tables' | 'errors' | 'progress';
  let outputTab = $state<OutputTab>('logs');
  let logEl = $state<HTMLDivElement | null>(null);
  let tables = $state<Page<TableProgressRecord> | null>(null);
  let errors = $state<Page<ScanErrorRecord> | null>(null);
  let tableOffset = $state(0);
  let errorOffset = $state(0);
  let loading = $state(false);
  let loadError = $state<string | null>(null);
  let requestSeq = 0;

  const runId = $derived.by(() => {
    const payload = store.activeTab?.payload;
    if (payload && typeof payload === 'object' && 'runId' in payload) {
      const id = (payload as { runId?: unknown }).runId;
      if (typeof id === 'string') return id;
    }
    if (payload && typeof payload === 'object' && 'summary' in payload) {
      const id = (payload as { summary?: { run_id?: unknown } }).summary?.run_id;
      if (typeof id === 'string') return id;
    }
    return store.runId;
  });
  const progress = $derived(store.progress?.run_id === runId ? store.progress : null);
  const progressStatus = $derived(progress?.status ?? null);
  const throughput = $derived(progress ? calculateThroughput(store.progressSamples) : null);
  const eta = $derived(
    progress && store.runEstimatedRows !== null
      ? estimateRemainingSeconds(store.progressSamples, store.runEstimatedRows)
      : null,
  );

  $effect(() => {
    void store.logs.length;
    if (logEl) logEl.scrollTop = logEl.scrollHeight;
  });

  $effect(() => {
    const id = runId;
    const open = store.outputOpen;
    // Terminal transitions must refresh pages that may have been partial while
    // the scan was running. Reading it also keeps the effect subscribed.
    void progressStatus;
    tableOffset = 0;
    errorOffset = 0;
    if (!id || !open) {
      requestSeq++;
      loading = false;
      loadError = null;
      tables = null;
      errors = null;
      return;
    }
    void loadData(id, 0, 0);
  });

  async function loadData(id: string, nextTableOffset: number, nextErrorOffset: number): Promise<void> {
    const seq = ++requestSeq;
    loading = true;
    loadError = null;
    try {
      const [tablePage, errorPage] = await Promise.all([
        api.scanTableProgress(id, 50, nextTableOffset),
        api.scanErrorPage(id, undefined, 50, nextErrorOffset),
      ]);
      if (seq !== requestSeq || id !== runId) return;
      tables = tablePage;
      errors = errorPage;
      tableOffset = nextTableOffset;
      errorOffset = nextErrorOffset;
    } catch (e) {
      if (seq === requestSeq && id === runId) loadError = e instanceof Error ? e.message : String(e);
    } finally {
      if (seq === requestSeq && id === runId) loading = false;
    }
  }

  function selectOutputTab(tab: OutputTab): void {
    const wasOpen = store.outputOpen;
    outputTab = tab;
    store.openOutput();
    if (wasOpen && runId && (tab === 'tables' || tab === 'errors')) {
      tableOffset = 0;
      errorOffset = 0;
      void loadData(runId, 0, 0);
    }
  }

  function ts(ms: number): string {
    return new Date(ms).toLocaleTimeString(store.lang === 'ko' ? 'ko-KR' : 'en-US');
  }

  function numberText(value: number | undefined): string {
    return value === undefined ? '—' : value.toLocaleString(store.lang === 'ko' ? 'ko-KR' : 'en-US');
  }

  function statusTone(status: string): 'dim' | 'accent' | 'ok' | 'warn' | 'error' {
    if (status === 'done') return 'ok';
    if (status === 'failed') return 'error';
    if (status === 'partial' || status === 'cancelled' || status === 'paused') return 'warn';
    if (status === 'running' || status === 'pending') return 'accent';
    return 'dim';
  }
</script>

<section class="output-panel {store.outputOpen ? '' : 'collapsed'}" style={store.outputOpen ? `height:${store.outputHeight}px` : undefined}>
  <div class="output-head">
    <div class="panel-tabs" role="tablist" aria-label={t(store.lang, 'output')}>
      {#each ['logs', 'tables', 'errors', 'progress'] as tab (tab)}
        <button class="panel-tab {outputTab === tab ? 'active' : ''}" role="tab" aria-selected={outputTab === tab} onclick={() => selectOutputTab(tab as OutputTab)}>
          {t(store.lang, `output_${tab}`)}
          {#if tab === 'errors' && errors && errors.items.length > 0}<span class="count-label">{errors.items.length}</span>{/if}
        </button>
      {/each}
    </div>
    <div class="panel-actions">
      {#if outputTab === 'logs'}<button class="icon-btn" title={t(store.lang, 'clear')} onclick={() => store.clearLogs()}><Icon name="trash" size={14} /></button>{/if}
      <button class="icon-btn" title={store.outputOpen ? t(store.lang, 'collapse') : t(store.lang, 'output')} onclick={() => store.toggleOutput()}><Icon name={store.outputOpen ? 'chevron-down' : 'chevron-up'} size={14} /></button>
    </div>
  </div>
  {#if store.outputOpen}
    <div class="output-body">
      {#if outputTab === 'logs'}
        <div class="log-view" bind:this={logEl}>
          {#each store.logs as entry (`${entry.ts}:${entry.message}`)}
            <div class="log-line {entry.level}"><span class="ts">{ts(entry.ts)}</span><span class="log-level">[{entry.level}]</span> {entry.message}</div>
          {:else}
            <div class="dim">{t(store.lang, 'no_logs')}</div>
          {/each}
        </div>
      {:else if outputTab === 'tables'}
        <div class="output-data">
          {#if !runId}<div class="dim">{t(store.lang, 'no_current_run')}</div>
          {:else if loading}<div class="loading-state"><span class="loading-dot"></span>{t(store.lang, 'loading')}</div>
          {:else if loadError}<div class="error-box">{loadError}</div>
          {:else if !tables || tables.items.length === 0}<div class="dim">{t(store.lang, 'no_table_progress')}</div>
          {:else}
            <table class="grid-table output-grid"><thead><tr><th>{t(store.lang, 'table')}</th><th>{t(store.lang, 'status')}</th><th>{t(store.lang, 'rows_fetched')}</th><th>{t(store.lang, 'rows_sampled')}</th><th>{t(store.lang, 'rows_analyzed')}</th><th>{t(store.lang, 'updated_at')}</th></tr></thead><tbody>
              {#each tables.items as row (row.table_id)}<tr><td class="mono">{row.table_id}</td><td><Badge text={row.status} tone={statusTone(row.status)} /></td><td class="mono">{numberText(row.rows_fetched)}</td><td class="mono">{numberText(row.rows_sampled)}</td><td class="mono">{numberText(row.rows_analyzed)}</td><td>{row.updated_at}</td></tr>{/each}
            </tbody></table>
            <div class="pagination-row"><button class="btn btn-sm" disabled={tableOffset === 0 || loading} onclick={() => void loadData(runId, Math.max(0, tableOffset - 50), errorOffset)}>{t(store.lang, 'previous')}</button><span class="dim">{tableOffset + 1}–{tableOffset + tables.items.length}</span><button class="btn btn-sm" disabled={!tables.has_more || loading} onclick={() => void loadData(runId, tableOffset + 50, errorOffset)}>{t(store.lang, 'next')}</button></div>
          {/if}
        </div>
      {:else if outputTab === 'errors'}
        <div class="output-data">
          {#if !runId}<div class="dim">{t(store.lang, 'no_current_run')}</div>
          {:else if loading}<div class="loading-state"><span class="loading-dot"></span>{t(store.lang, 'loading')}</div>
          {:else if loadError}<div class="error-box">{loadError}</div>
          {:else if !errors || errors.items.length === 0}<div class="dim">{t(store.lang, 'no_errors')}</div>
          {:else}
            {#each errors.items as error (error.id)}<div class="output-error"><div><Badge text={error.error_type} tone="error" /><span class="mono">{error.table_id}</span></div><p>{error.error_message}</p><small>{error.occurred_at}</small></div>{/each}
            <div class="pagination-row"><button class="btn btn-sm" disabled={errorOffset === 0 || loading} onclick={() => void loadData(runId, tableOffset, Math.max(0, errorOffset - 50))}>{t(store.lang, 'previous')}</button><span class="dim">{errorOffset + 1}–{errorOffset + errors.items.length}</span><button class="btn btn-sm" disabled={!errors.has_more || loading} onclick={() => void loadData(runId, tableOffset, errorOffset + 50)}>{t(store.lang, 'next')}</button></div>
          {/if}
        </div>
      {:else}
        <div class="output-progress">
          {#if !runId}<div class="dim">{t(store.lang, 'no_current_run')}</div>
          {:else if !progress}<div class="dim">{t(store.lang, 'no_progress_for_run')}</div>
          {:else}
            <div class="output-progress-head"><Badge text={t(store.lang, `status_${progress.status}`)} tone={statusTone(progress.status)} /><span class="mono">{progress.run_id}</span></div>
            <div class="progress-stat-grid">
              <div><span>{t(store.lang, 'tables_done')}</span><strong>{progress.tables_done}/{progress.tables_total}</strong></div>
              <div><span>{t(store.lang, 'rows_fetched')}</span><strong>{numberText(progress.stats?.rows_fetched ?? progress.rows_scanned)}</strong></div>
              <div><span>{t(store.lang, 'rows_sampled')}</span><strong>{numberText(progress.stats?.rows_sampled)}</strong></div>
              <div><span>{t(store.lang, 'rows_analyzed')}</span><strong>{numberText(progress.stats?.rows_analyzed ?? progress.rows_scanned)}</strong></div>
              <div><span>{t(store.lang, 'throughput_rows_sec')}</span><strong>{throughput === null ? t(store.lang, 'unknown') : throughput.toFixed(1)}</strong></div>
              <div><span>{t(store.lang, 'eta_estimated')}</span><strong>{eta === null ? t(store.lang, 'unknown') : `${Math.ceil(eta / 60)} min`}</strong></div>
            </div>
            {#if progress.current_table}<div class="current-table"><Icon name="chevron-right" size={12} />{progress.current_table}</div>{/if}
            {#if progress.message}<div class="dim">{progress.message}</div>{/if}
            <p class="dim coverage-note">{t(store.lang, 'coverage_observed_note')}</p>
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</section>
