<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Badge from './Badge.svelte';
import Icon from './Icon.svelte';
import { api } from '../lib/tauri';
import type { ExportFormat, LocatedFinding, ScanResult, ScanStatus } from '../lib/types';

let { result }: { result: ScanResult | null | undefined } = $props();

const s = $derived(result?.summary);
let exportMessage = $state<string | null>(null);
let exporting = $state(false);
let opening = $state(false);

const reasonLabels: Record<string, string> = {
  checksum_ok: '체크섬 검증 통과',
  date_ok: '날짜 형식 유효',
  date_implausible: '날짜 형식 의심',
  luhn_ok: '카드 체크섬(Luhn) 통과',
  shape: '값 형태 일치',
  shape_match: '값 형태 일치',
  column_hint: '컬럼명 힌트',
  full_match: '전체 셀 일치',
  embedded: '셀 내부 일치',
  kr_mobile: '한국 휴대폰 번호 형식',
  kr_seoul: '서울 번호 형식',
  kr_regional: '지역 번호 형식',
  kr_service: '서비스 번호 형식',
  intl_82: '+82 국제 번호 형식',
  nanp: '미국 번호 형식',
  ssn_rules_ok: 'SSN 규칙 통과',
  nhi_dash_shape: '건강보험번호 형태',
  nhi_dash: '건강보험번호 형식',
  insurance_column_hint: '보험 관련 컬럼 힌트',
  grouped_6_7: '6+7자리 보험번호 형식',
  bare_12_13: '12~13자리 숫자 + 보험 컬럼 힌트',
  masked_nhi_shape: '마스킹된 건강보험번호 형태',
  mac48_valid: '유효한 48-bit MAC 주소',
  mac64_valid: '유효한 64-bit MAC 주소',
  mac48_dotted_valid: '유효한 dotted MAC 주소',
  uuid_parse_ok: 'UUID 파싱 검증 통과',
  lat_lon_pair: '위도/경도 쌍',
  high_precision_coord: '고정밀 좌표',
  imei15_luhn_ok: 'IMEI 15자리 + Luhn 검증',
  imei14_plus_hint: 'IMEI 14자리 + 컬럼 힌트',
  imsi15_mcc_known: 'IMSI + 알려진 국가 코드',
  imsi15_mcc_known_luhn_ok: 'IMSI + 국가 코드 + Luhn 검증',
  passport_prefix: '여권번호 prefix 규칙',
  sensitive_column_hint: '민감정보 관련 컬럼 힌트',
  identifier_column_hint: '식별자 관련 컬럼 힌트',
  high_entropy_token: '고엔트로피 토큰',
  password_column: '비밀번호 유사 컬럼',
  ipv4_valid: '유효한 IPv4',
  ipv6_valid: '유효한 IPv6',
};

function reasonText(detail: string): string {
  return detail
    .split('+')
    .map((part) => {
      if (part.startsWith('prefix_')) return `카드 prefix ${part.slice(7)}`;
      if (part.startsWith('custom_rule:')) return `사용자 규칙 ${part.slice(12)}`;
      return reasonLabels[part] ?? part;
    })
    .join(' + ');
}

function pkLabel(finding: LocatedFinding): string {
  const columns = finding.pk_columns ?? [];
  const previews = finding.pk_previews ?? [];
  if (columns.length === 0) return 'PK 없음';
  return columns.map((name, i) => `${name}=${previews[i] ?? '—'}`).join('; ');
}

async function exportReport(format: ExportFormat): Promise<void> {
  const runId = s?.run_id;
  if (!runId || exporting) return;
  exporting = true;
  exportMessage = null;
  try {
    const destination = await api.chooseExportPath(format);
    if (!destination) return;
    const path = await api.exportReport(runId, format, destination);
    store.recordSavedReport({ runId, format, path, timestamp: new Date().toISOString() });
    exportMessage = `${t(store.lang, 'report_saved')}: ${path}`;
    store.info(exportMessage);
  } catch (e) {
    exportMessage = `${t(store.lang, 'export_failed')}: ${e instanceof Error ? e.message : String(e)}`;
    store.error(e, 'export_report');
  } finally {
    exporting = false;
  }
}

async function cancelExport(): Promise<void> {
  const runId = s?.run_id;
  if (!runId || !exporting) return;
  try {
    await api.exportCancel(runId);
    exportMessage = t(store.lang, 'export_cancel_requested');
    store.info(exportMessage);
  } catch (e) {
    exportMessage = `${t(store.lang, 'export_failed')}: ${e instanceof Error ? e.message : String(e)}`;
    store.error(e, 'export_cancel');
  }
}

async function openHtmlReport(): Promise<void> {
  const runId = s?.run_id;
  if (!runId || opening) return;
  opening = true;
  exportMessage = null;
  try {
    const path = await api.openHtmlReport(runId);
    exportMessage = `${t(store.lang, 'report_opened')}: ${path}`;
    store.info(exportMessage);
  } catch (e) {
    exportMessage = `${t(store.lang, 'export_failed')}: ${e instanceof Error ? e.message : String(e)}`;
    store.error(e, 'open_html_report');
  } finally {
    opening = false;
  }
}

function statusTone(status: ScanStatus | string): 'dim' | 'accent' | 'ok' | 'warn' | 'error' {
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
    ? result.tables.findIndex(
        (x) =>
          x.findings.length > 0 ||
          x.meta_risks.length > 0 ||
          (x.row_analysis?.length ?? 0) > 0 ||
          x.sensitive_review_required ||
          x.error,
      )
    : -1,
);
</script>

<div class="result-view">
  {#if !result || !s}
    <div class="empty-hint">{t(store.lang, 'no_results')}</div>
  {:else}
    <div class="view-heading result-heading">
      <div>
        <h2 class="view-title">{t(store.lang, 'results')}</h2>
        <p class="result-connection">{s.connection_label}</p>
      </div>
      <div class="export-actions">
        <button class="btn btn-sm btn-primary" disabled={opening || exporting || store.devMock} onclick={() => void openHtmlReport()}>
          {t(store.lang, 'open_html')}
        </button>
        <button class="btn btn-sm" disabled={exporting || store.devMock} onclick={() => void exportReport('html')}>
          {t(store.lang, 'export_html')}
        </button>
        <button class="btn btn-sm" disabled={exporting || store.devMock} onclick={() => void exportReport('csv_masked')}>
          {t(store.lang, 'export_csv_masked')}
        </button>
        <button class="btn btn-sm" disabled={exporting || store.devMock} onclick={() => void exportReport('jsonl')}>
          JSONL
        </button>
        <button class="btn btn-sm btn-danger" disabled={exporting || store.devMock} onclick={() => void exportReport('csv')}>
          {t(store.lang, 'export_csv')}
        </button>
        <button class="btn btn-sm" disabled={!exporting || store.devMock} onclick={() => void cancelExport()}>
          {t(store.lang, 'cancel_export')}
        </button>
      </div>
    </div>
    <div class="dim export-privacy-note">{t(store.lang, 'export_privacy_note')}</div>
    {#if store.devMock}
      <div class="dim">{t(store.lang, 'dev_export_unavailable')}</div>
    {/if}
    {#if exportMessage}
      <div class="export-message">{exportMessage}</div>
    {/if}

    <div class="summary-grid">
      <div class="summary-card">
        <div class="k">{t(store.lang, 'status')}</div>
        <div class="v"><Badge text={t(store.lang, `status_${s.status}`)} tone={statusTone(s.status)} /></div>
      </div>
      <div class="summary-card">
        <div class="k">{t(store.lang, 'rows_scanned')}</div>
        <div class="v mono">{s.stats?.rows_analyzed ?? s.rows_scanned}</div>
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
    <div class="result-meta mono">
      {fmtDt(s.started_at)}{s.finished_at ? ` → ${fmtDt(s.finished_at)}` : ''}
    </div>
    {#if s.stats}
      <div class="dim">
        {t(store.lang, 'rows_fetched')}: {s.stats.rows_fetched} ·
        {t(store.lang, 'rows_sampled')}: {s.stats.rows_sampled} ·
        {t(store.lang, 'rows_analyzed')}: {s.stats.rows_analyzed}
      </div>
    {/if}
    {#if s.tables_failed && s.tables_failed > 0}
      <div class="dim">{t(store.lang, 'tables_failed')}: {s.tables_failed}</div>
    {/if}

    <div class="section-title">{t(store.lang, 'per_table')} ({result.tables.length})</div>
    {#each result.tables as tbl, i (tbl.schema + '.' + tbl.table)}
      <details class="accordion" open={i === firstOpen}>
        <summary>
          <strong class="mono">{tbl.schema}.{tbl.table}</strong>
          <Badge text="{tbl.stats?.rows_analyzed ?? tbl.rows_scanned} {t(store.lang, 'rows')}" tone="dim" />
          <Badge text="{tbl.stats?.findings_count ?? tbl.findings.length} {t(store.lang, 'findings')}" tone={(tbl.stats?.findings_count ?? tbl.findings.length) > 0 ? 'warn' : 'dim'} />
          {#if tbl.failed}<Badge text={t(store.lang, 'status_failed')} tone="error" />{/if}
          {#if tbl.cancelled}<Badge text={t(store.lang, 'status_cancelled')} tone="warn" />{/if}
          {#if tbl.findings_truncated}
            <Badge text={t(store.lang, 'truncated_cap')} tone="warn" />
          {/if}
          {#if tbl.meta_risks.length > 0}
            <Badge text="{tbl.meta_risks.length} {t(store.lang, 'meta_risks')}" tone="accent" />
          {/if}
          {#if tbl.sensitive_review_required}
            <Badge text={t(store.lang, 'sensitive_review')} tone="warn" />
          {/if}
          <span class="dim mono">{fmtDur(tbl.duration_ms)}</span>
        </summary>
        <div class="acc-body">
          {#if tbl.pagination_note}
            <div class="dim">{tbl.pagination_note}</div>
          {/if}
          {#if tbl.findings.length > 100 || (tbl.row_analysis?.length ?? 0) > 100 || tbl.meta_risks.length > 100}
            <div class="warn-box">{t(store.lang, 'legacy_detail_capped')}</div>
          {/if}
          {#if tbl.error}
            <div class="error-box"><Icon name="warning" size={12} /> {tbl.error}</div>
          {/if}
          {#if tbl.findings.length > 0}
            {#each tbl.findings.slice(0, 100) as f}
              <div class="finding-line finding-detail">
                <div>
                  <strong>{tbl.schema}.{tbl.table}</strong> · {t(store.lang, 'rows')} {f.row_no}
                  · {f.column} · <strong>{f.finding.pii_type}</strong>
                </div>
                <div class="dim">
                  {t(store.lang, 'pk')}: {pkLabel(f)} · {t(store.lang, 'row_fingerprint')}: {f.row_key}
                </div>
                <div>
                  {t(store.lang, 'masked_value')}: <span class="mono">{f.masked_preview || '—'}</span>
                  · {t(store.lang, 'reason')}: {reasonText(f.finding.detail)}
                  <span class="dim">({f.finding.detail})</span>
                </div>
                <div>
                  ({(f.finding.confidence * 100).toFixed(0)}%, <span class="dim">[{f.finding.source}]</span>)
                </div>
              </div>
            {/each}
          {/if}
          {#if tbl.row_analysis && tbl.row_analysis.length > 0}
            <div class="section-title">{t(store.lang, 'row_analysis')}</div>
            {#each tbl.row_analysis.slice(0, 100) as row}
              <div class="finding-line">
                {t(store.lang, 'rows')} {row.row_no}
                {#if row.has_direct_identifier}
                  <Badge text={t(store.lang, 'direct_identifier')} tone="warn" />
                {/if}
                {#if row.has_identifying_pair}
                  <Badge text={t(store.lang, 'identifying_pair')} tone="accent" />
                {/if}
                {#if row.has_sensitive_data}
                  <Badge text={t(store.lang, 'sensitive_data')} tone="warn" />
                {/if}
                {#if row.needs_review}
                  <Badge text={t(store.lang, 'needs_review')} tone="dim" />
                {/if}
                <span class="dim">{row.pii_types.join(', ')} · {row.identifying_pairs.join(', ')}</span>
              </div>
            {/each}
          {/if}
          {#if tbl.meta_risks.length > 0}
            <div class="section-title">{t(store.lang, 'meta_risks')}</div>
            {#each tbl.meta_risks.slice(0, 100) as m}
              <div class="finding-line">
                {m.column} · <strong>{m.pii_type}</strong>
                ({(m.confidence * 100).toFixed(0)}%, {m.reason})
                {#if m.comment}<span class="dim">— {m.comment}</span>{/if}
              </div>
            {/each}
          {/if}
          {#if tbl.findings.length === 0 && tbl.meta_risks.length === 0 && !tbl.sensitive_review_required && !tbl.error}
            <div class="dim"><Icon name="check" size={12} /> {t(store.lang, 'clean')}</div>
          {/if}
        </div>
      </details>
    {/each}
  {/if}
</div>