<script lang="ts">
import { store, DEFAULT_SCAN_OPTIONS } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Badge from './Badge.svelte';
import ProgressBar from './ProgressBar.svelte';
import Icon from './Icon.svelte';
import type { ScanMode } from '../lib/types';

const form = $state({
  mode: DEFAULT_SCAN_OPTIONS.mode as ScanMode,
  batch_size: DEFAULT_SCAN_OPTIONS.batch_size,
  max_rows: DEFAULT_SCAN_OPTIONS.max_rows,
  sample_rate: DEFAULT_SCAN_OPTIONS.sample_rate,
  ai_review: DEFAULT_SCAN_OPTIONS.ai_review,
});

const p = $derived(store.progress);

// sync scan-option defaults with the persisted settings once (UX review:
// 5000-vs-1000 batch default mismatch between Scan and Settings views)
let synced = false;
$effect(() => {
  const s = store.settings;
  if (!s || synced) return;
  synced = true;
  form.batch_size = s.scan_batch_size;
  form.max_rows = s.scan_max_rows;
  form.sample_rate = s.scan_sample_rate;
});
const pct = $derived(p && p.tables_total > 0 ? (p.tables_done / p.tables_total) * 100 : 0);

function statusTone(status: string | undefined): 'dim' | 'accent' | 'ok' | 'warn' | 'error' {
  switch (status) {
    case 'done': return 'ok';
    case 'partial': return 'warn';
    case 'running': return 'accent';
    case 'failed': return 'error';
    case 'cancelled':
    case 'paused': return 'warn';
    default: return 'dim';
  }
}

function start(): void {
  void store.startScan({ ...form });
}
</script>

<div class="scan-layout">
  <section class="scan-setup">
    <div class="view-heading">
      <div>
        <div class="section-kicker">{t(store.lang, 'run_configuration')}</div>
        <h2 class="view-title">{t(store.lang, 'scan')}</h2>
        <p class="view-description">{t(store.lang, 'scan_description')}</p>
      </div>
      <Badge text={store.scanning ? t(store.lang, 'status_running') : t(store.lang, 'status_ready')} tone={store.scanning ? 'accent' : 'ok'} />
    </div>

    <div class="card scan-targets-card">
      <div class="card-heading">
        <h3>{t(store.lang, 'scan_targets')} <span class="count-label">{store.scanTargets.length}</span></h3>
        {#if store.scanTargets.length > 0}
          <button class="btn btn-sm btn-quiet" onclick={() => store.clearScanTargets()}>{t(store.lang, 'clear')}</button>
        {/if}
      </div>
      {#if store.scanTargets.length === 0}
        <div class="empty-target">
          <Icon name="search" size={18} />
          <div>
            <strong>{t(store.lang, 'no_targets_title')}</strong>
            <p>{t(store.lang, 'scan_targets_empty')}</p>
            {#if store.activeConnection?.kind === 'postgres' || store.activeConnection?.kind === 'mysql'}
              <p class="hint">{t(store.lang, 'pg_hint')}</p>
            {/if}
          </div>
        </div>
      {:else}
        <div class="target-list">
          {#each store.scanTargets as target (target)}
            <span class="chip">
              {target}
              <button title={t(store.lang, 'remove_target')} aria-label={t(store.lang, 'remove_target')} onclick={() => store.removeScanTarget(target)}><Icon name="close" size={11} /></button>
            </span>
          {/each}
        </div>
      {/if}
    </div>

    <div class="card scan-options-card">
      <div class="card-heading"><h3>{t(store.lang, 'scan_options')}</h3></div>
      <div class="option-grid">
        <label class="field">{t(store.lang, 'scan_mode')}
          <select class="input" onchange={(e) => (form.mode = e.currentTarget.value as ScanMode)}>
            <option value="full" selected={form.mode === 'full'}>{t(store.lang, 'mode_full')}</option>
            <option value="meta_only" selected={form.mode === 'meta_only'}>{t(store.lang, 'mode_meta')}</option>
          </select>
        </label>
        <label class="field">{t(store.lang, 'batch_size')}
          <input class="input" type="number" min="1" value={form.batch_size}
            oninput={(e) => (form.batch_size = Number(e.currentTarget.value))} />
        </label>
        <label class="field">{t(store.lang, 'max_rows')} <span class="field-note">0 = ∞</span>
          <input class="input" type="number" min="0" value={form.max_rows}
            oninput={(e) => (form.max_rows = Number(e.currentTarget.value))} />
        </label>
        <label class="field">{t(store.lang, 'sample_rate')} <span class="field-note">0..1</span>
          <input class="input" type="number" min="0" max="1" step="0.1" value={form.sample_rate}
            oninput={(e) => (form.sample_rate = Number(e.currentTarget.value))} />
        </label>
        <label class="inline review-option">
          <input type="checkbox" checked={form.ai_review}
            onchange={(e) => (form.ai_review = e.currentTarget.checked)} />
          <span>{t(store.lang, 'ai_review_label')}
            <span class="dim">{t(store.lang, 'ai_review_hint')}</span>
          </span>
        </label>
      </div>
    </div>
  </section>

  <aside class="card run-card">
    <div class="run-card-icon"><Icon name="shield" size={25} /></div>
    <div class="section-kicker">{t(store.lang, 'local_run')}</div>
    <h3>{t(store.lang, 'privacy_first')}</h3>
    <p>{t(store.lang, 'privacy_description')}</p>
    <div class="run-actions">
      <button class="btn btn-primary" disabled={store.scanning} onclick={start}>
        <Icon name="play" size={14} /> {t(store.lang, 'start_scan')}
      </button>
      <button class="btn btn-danger" disabled={!store.scanning} onclick={() => void store.cancelScan()}>
        <Icon name="stop" size={14} /> {t(store.lang, 'stop_scan')}
      </button>
    </div>
  </aside>
</div>

{#if p}
  <section class="card progress-card">
    <div class="card-heading">
      <div>
        <div class="section-kicker">{t(store.lang, 'current_run')}</div>
        <h3>{t(store.lang, 'progress')}</h3>
      </div>
      <Badge text={t(store.lang, `status_${p.status}`)} tone={statusTone(p.status)} />
    </div>
    <ProgressBar value={pct} label={`${p.tables_done}/${p.tables_total} ${t(store.lang, 'tables')}`} />
    <div class="progress-stats">
      {#if p.stats}
        <span><strong>{p.stats.rows_fetched}</strong>{t(store.lang, 'rows_fetched')}</span>
        <span><strong>{p.stats.rows_sampled}</strong>{t(store.lang, 'rows_sampled')}</span>
        <span><strong>{p.stats.rows_analyzed}</strong>{t(store.lang, 'rows_analyzed')}</span>
      {:else}
        <span><strong>{p.rows_scanned}</strong>{t(store.lang, 'rows_scanned')}</span>
      {/if}
      <span><strong>{p.findings_total}</strong>{t(store.lang, 'hits')}</span>
      {#if p.tables_failed && p.tables_failed > 0}<span><strong>{p.tables_failed}</strong>{t(store.lang, 'tables_failed')}</span>{/if}
      {#if p.rows_in_table > 0}<span><strong>{p.rows_in_table}</strong>{t(store.lang, 'table_rows')}</span>{/if}
    </div>
    <div class="run-id mono">{p.run_id}</div>
    {#if p.current_table}<div class="current-table"><Icon name="chevron-right" size={12} /> {p.current_table}</div>{/if}
    {#if p.message}<div class="dim">{p.message}</div>{/if}
  </section>
{/if}