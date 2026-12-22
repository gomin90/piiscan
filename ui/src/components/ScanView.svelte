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
  include_clean: DEFAULT_SCAN_OPTIONS.include_clean,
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

<div>
  <h2 class="view-title">{t(store.lang, 'scan')}</h2>

  <div class="section-title">{t(store.lang, 'scan_targets')} ({store.scanTargets.length})</div>
  {#if store.scanTargets.length === 0}
    <div class="dim">
      {t(store.lang, 'scan_targets_empty')}
      {#if store.activeConnection?.kind === 'postgres' || store.activeConnection?.kind === 'mysql'}
        <div class="dim mt" style="font-size:11px">{t(store.lang, 'pg_hint')}</div>
      {/if}
    </div>
  {:else}
    {#each store.scanTargets as target (target)}
      <span class="chip">
        {target}
        <button title={t(store.lang, 'remove_target')} onclick={() => store.removeScanTarget(target)}><Icon name="close" size={11} /></button>
      </span>
    {/each}
    <button class="btn btn-sm btn-danger" onclick={() => store.clearScanTargets()}>
      {t(store.lang, 'clear')}
    </button>
  {/if}

  <div class="section-title">{t(store.lang, 'scan_options')}</div>
  <div class="card" style="max-width:520px">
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
    <label class="field">{t(store.lang, 'max_rows')} (0 = ∞)
      <input class="input" type="number" min="0" value={form.max_rows}
        oninput={(e) => (form.max_rows = Number(e.currentTarget.value))} />
    </label>
    <label class="field">{t(store.lang, 'sample_rate')} (0..1)
      <input class="input" type="number" min="0" max="1" step="0.1" value={form.sample_rate}
        oninput={(e) => (form.sample_rate = Number(e.currentTarget.value))} />
    </label>
    <label class="inline">
      <input type="checkbox" bind:checked={form.ai_review} />
      {t(store.lang, 'ai_review_label')}
      <span style="color:var(--text-dim)">— {t(store.lang, 'ai_offline_hint')}</span>
    </label>
    <label class="inline">
      <input type="checkbox" bind:checked={form.include_clean} /> {t(store.lang, 'include_clean')}
    </label>
    <div class="row mt">
      <button class="btn btn-primary" disabled={store.scanning} onclick={start}>
        <Icon name="play" size={12} /> {t(store.lang, 'start_scan')}
      </button>
      <button class="btn btn-danger" disabled={!store.scanning} onclick={() => void store.cancelScan()}>
        <Icon name="stop" size={12} /> {t(store.lang, 'stop_scan')}
      </button>
    </div>
  </div>

  {#if p}
    <div class="section-title">{t(store.lang, 'progress')}</div>
    <div class="card" style="max-width:640px">
      <div class="row" style="justify-content:space-between">
        <Badge text={p.status} tone={statusTone(p.status)} />
        <span class="mono dim">{p.run_id}</span>
      </div>
      <div class="mt">
        <ProgressBar value={pct} label={`${p.tables_done}/${p.tables_total} tables`} />
      </div>
      <div class="row mt mono" style="gap:16px">
        <span>{t(store.lang, 'rows_scanned')}: {p.rows_scanned}</span>
        <span>{t(store.lang, 'hits')}: {p.findings_total}</span>
        {#if p.rows_in_table > 0}<span>table rows: {p.rows_in_table}</span>{/if}
      </div>
      {#if p.current_table}
        <div class="dim mono mt"><Icon name="chevron-right" size={12} /> {p.current_table}</div>
      {/if}
      {#if p.message}
        <div class="dim mt">{p.message}</div>
      {/if}
    </div>
  {/if}
</div>