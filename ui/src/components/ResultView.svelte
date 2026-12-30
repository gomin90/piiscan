<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Badge from './Badge.svelte';
import Icon from './Icon.svelte';
import type { ScanResult, ScanStatus } from '../lib/types';

let { result }: { result: ScanResult | null | undefined } = $props();

const s = $derived(result?.summary);

function statusTone(status: ScanStatus | string): 'dim' | 'accent' | 'ok' | 'warn' | 'error' {
  switch (status) {
    case 'done': return 'ok';
    case 'running': return 'accent';
    case 'failed': return 'error';
    case 'cancelled':
    case 'paused': return 'warn';
    default: return 'dim';
  }
}

function fmtDur(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  const s = ms / 1000;
  if (s < 60) return `${s.toFixed(1)} s`;
  return `${Math.floor(s / 60)}m ${Math.round(s % 60)}s`;
}

// local-format timestamps (UX review: UTC ISO strings were shown raw)
function fmtDt(iso: string): string {
  const d = new Date(iso);
  if (isNaN(d.getTime())) return iso;
  return d.toLocaleString(store.lang === 'ko' ? 'ko-KR' : 'en-US', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

// first table with findings/meta/errors opens by default (UX review P0:
// the scan result must be visible without scrolling into accordions)
const firstOpen = $derived(
  result
    ? result.tables.findIndex((x) => x.findings.length > 0 || x.meta_risks.length > 0 || x.error)
    : -1,
);
</script>

<div>
  {#if !result || !s}
    <div class="empty-hint">{t(store.lang, 'no_results')}</div>
  {:else}
    <h2 class="view-title">
      {t(store.lang, 'results')} · {s.connection_label}
      <span class="mono dim" style="font-size:13px">{fmtDt(s.started_at)}</span>
    </h2>

    <div class="summary-grid">
      <div class="summary-card">
        <div class="k">{t(store.lang, 'status')}</div>
        <div class="v"><Badge text={s.status} tone={statusTone(s.status)} /></div>
      </div>
      <div class="summary-card">
        <div class="k">{t(store.lang, 'rows_scanned')}</div>
        <div class="v mono">{s.rows_scanned}</div>
      </div>
      <div class="summary-card">
        <div class="k">{t(store.lang, 'hits')}</div>
        <div class="v mono">{s.findings_total}</div>
      </div>
      <div class="summary-card">
        <div class="k">{t(store.lang, 'period')}</div>
        <div class="v mono">{fmtDur(s.duration_ms)}</div>
      </div>
      <div class="summary-card">
        <div class="k">{t(store.lang, 'tables')}</div>
        <div class="v mono">{s.tables_done}/{s.tables_total}</div>
      </div>
      <div class="summary-card">
        <div class="k">{t(store.lang, 'mode')}</div>
        <div class="v mono">{s.mode === 'full' ? t(store.lang, 'mode_full') : t(store.lang, 'mode_meta')}</div>
      </div>
    </div>
    <div class="dim mono">
      {s.connection_label} · {fmtDt(s.started_at)}{s.finished_at ? ` → ${fmtDt(s.finished_at)}` : ''}
      {#if s.ai_review_applied} · {t(store.lang, 'meta_review_applied')}{/if}
    </div>
    {#each s.ai_notes as note}
      <div class="dim">• {note}</div>
    {/each}

    <div class="section-title">{t(store.lang, 'per_table')} ({result.tables.length})</div>
    {#each result.tables as tbl, i (tbl.schema + '.' + tbl.table)}
      <details class="accordion" open={i === firstOpen}>
        <summary>
          <strong class="mono">{tbl.schema}.{tbl.table}</strong>
          <Badge text="{tbl.rows_scanned} {t(store.lang, 'rows')}" tone="dim" />
          <Badge text="{tbl.findings.length} {t(store.lang, 'findings')}" tone={tbl.findings.length > 0 ? 'warn' : 'dim'} />
          {#if tbl.findings_truncated}
            <Badge text={t(store.lang, 'truncated_cap')} tone="warn" />
          {/if}
          {#if tbl.meta_risks.length > 0}
            <Badge text="{tbl.meta_risks.length} {t(store.lang, 'meta_risks')}" tone="accent" />
          {/if}
          <span class="dim mono">{fmtDur(tbl.duration_ms)}</span>
        </summary>
        <div class="acc-body">
          {#if tbl.error}
            <div class="error-box"><Icon name="warning" size={12} /> {tbl.error}</div>
          {/if}
          {#if tbl.findings.length > 0}
            {#each tbl.findings as f}
              <div class="finding-line">
                {t(store.lang, 'rows')} {f.row_no} · {f.column} · <strong>{f.finding.pii_type}</strong>
                ({(f.finding.confidence * 100).toFixed(0)}%, {f.finding.detail})
                <span class="dim">[{f.finding.source}]</span>
                {#if f.ai_verdict === 'confirmed'}
                  <Badge text={t(store.lang, 'meta_verdict_confirmed')} tone="ok" />
                {:else if f.ai_verdict === 'rule'}
                  <Badge text={t(store.lang, 'meta_verdict_rule')} tone="dim" />
                {/if}
              </div>
            {/each}
          {/if}
          {#if tbl.meta_risks.length > 0}
            <div class="section-title">{t(store.lang, 'meta_risks')}</div>
            {#each tbl.meta_risks as m}
              <div class="finding-line">
                {m.column} · <strong>{m.pii_type}</strong>
                ({(m.confidence * 100).toFixed(0)}%, {m.reason})
                {#if m.comment}<span class="dim">— {m.comment}</span>{/if}
              </div>
            {/each}
          {/if}
          {#if tbl.findings.length === 0 && tbl.meta_risks.length === 0 && !tbl.error}
            <div class="dim"><Icon name="check" size={12} /> {t(store.lang, 'clean')}</div>
          {/if}
        </div>
      </details>
    {/each}
  {/if}
</div>