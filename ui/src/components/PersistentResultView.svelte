<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import Badge from './Badge.svelte';
  import { api } from '../lib/tauri';
  import type {
    FindingSampleRecord,
    Page,
    StoredScanRun,
    TableSummaryRecord,
    ExportFormat,
  } from '../lib/types';

  let { runId }: { runId: string } = $props();
  const PAGE_SIZE = 50;
  let run = $state<StoredScanRun | null>(null);
  let tables = $state<Page<TableSummaryRecord> | null>(null);
  let samples = $state<Page<FindingSampleRecord> | null>(null);
  let tableOffset = $state(0);
  let sampleOffset = $state(0);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let exportMessage = $state<string | null>(null);
  let exporting = $state(false);
  let opening = $state(false);
  let requestSeq = 0;

  const summary = $derived(run?.summary ?? null);

  function errText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }

  async function loadRun(id: string, nextTableOffset: number, nextSampleOffset: number): Promise<void> {
    const seq = ++requestSeq;
    loading = true;
    error = null;
    try {
      const [stored, tablePage, samplePage] = await Promise.all([
        api.scanRunSummary(id),
        api.scanTableSummaries(id, undefined, PAGE_SIZE, nextTableOffset),
        api.scanFindingSamples(id, undefined, undefined, undefined, undefined, PAGE_SIZE, nextSampleOffset),
      ]);
      if (seq !== requestSeq) return;
      run = stored;
      tables = tablePage;
      samples = samplePage;
      tableOffset = nextTableOffset;
      sampleOffset = nextSampleOffset;
    } catch (e) {
      if (seq === requestSeq) error = errText(e);
    } finally {
      if (seq === requestSeq) loading = false;
    }
  }

  $effect(() => {
    const id = runId;
    void loadRun(id, 0, 0);
  });

  async function exportReport(format: ExportFormat): Promise<void> {
    if (exporting) return;
    exporting = true;
    exportMessage = null;
    try {
      const destination = await api.chooseExportPath(format);
      if (!destination) return;
      const path = await api.exportReport(runId, format, destination);
      const label = format === 'html' ? 'HTML' : format === 'jsonl' ? 'JSONL' : '마스킹 CSV';
      exportMessage = `${label} 저장: ${path}`;
      store.info(exportMessage);
    } catch (e) {
      exportMessage = `저장 실패: ${errText(e)}`;
      store.error(e, 'export_report');
    } finally {
      exporting = false;
    }
  }

  async function cancelExport(): Promise<void> {
    if (!exporting) return;
    try {
      await api.exportCancel(runId);
      exportMessage = '내보내기 취소 요청';
      store.info(exportMessage);
    } catch (e) {
      exportMessage = `취소 실패: ${errText(e)}`;
      store.error(e, 'export_cancel');
    }
  }

  async function openHtmlReport(): Promise<void> {
    if (opening) return;
    opening = true;
    exportMessage = null;
    try {
      const path = await api.openHtmlReport(runId);
      exportMessage = `HTML 보고서 열기: ${path}`;
      store.info(exportMessage);
    } catch (e) {
      exportMessage = `HTML 열기 실패: ${errText(e)}`;
      store.error(e, 'open_html_report');
    } finally {
      opening = false;
    }
  }

  function statusTone(status: string): 'dim' | 'accent' | 'ok' | 'warn' | 'error' {
    if (status === 'done') return 'ok';
    if (status === 'partial' || status === 'cancelled' || status === 'paused') return 'warn';
    if (status === 'failed') return 'error';
    if (status === 'running') return 'accent';
    return 'dim';
  }

  function fmtDur(ms: number): string {
    if (ms < 1000) return `${ms} ms`;
    const seconds = ms / 1000;
    return seconds < 60 ? `${seconds.toFixed(1)} s` : `${Math.floor(seconds / 60)}m ${Math.round(seconds % 60)}s`;
  }

  function fmtDt(iso: string): string {
    const date = new Date(iso);
    if (isNaN(date.getTime())) return iso;
    return date.toLocaleString(store.lang === 'ko' ? 'ko-KR' : 'en-US', {
      month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit',
    });
  }
</script>

<div class="result-view">
  {#if error}
    <div class="error-box">{error}</div>
  {/if}
  {#if loading && !run}
    <div class="loading-state"><span class="loading-dot"></span><span class="dim">결과를 불러오는 중…</span></div>
  {/if}
  {#if run && summary}
    <div class="view-heading result-heading">
      <div>
        <h2 class="view-title">{t(store.lang, 'results')}</h2>
        <p class="result-connection">{summary.connection_label}</p>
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
        <button class="btn btn-sm" disabled={!exporting || store.devMock} onclick={() => void cancelExport()}>
          내보내기 취소
        </button>
      </div>
    </div>
    <div class="dim export-privacy-note">영속 저장소에서 페이지 단위로 조회합니다. 원본 PII는 표시하지 않습니다.</div>
    {#if exportMessage}<div class="export-message">{exportMessage}</div>{/if}
    <div class="summary-grid">
      <div class="summary-card"><div class="k">{t(store.lang, 'status')}</div><div class="v"><Badge text={t(store.lang, `status_${summary.status}`)} tone={statusTone(summary.status)} /></div></div>
      <div class="summary-card"><div class="k">{t(store.lang, 'rows_scanned')}</div><div class="v mono">{summary.stats?.rows_analyzed ?? summary.rows_scanned}</div></div>
      <div class="summary-card"><div class="k">{t(store.lang, 'hits')}</div><div class="v mono">{summary.findings_total}</div></div>
      <div class="summary-card"><div class="k">{t(store.lang, 'period')}</div><div class="v mono">{fmtDur(summary.duration_ms)}</div></div>
      <div class="summary-card"><div class="k">{t(store.lang, 'tables')}</div><div class="v mono">{summary.tables_done}/{summary.tables_total}</div></div>
      <div class="summary-card"><div class="k">{t(store.lang, 'mode')}</div><div class="v mono">{summary.mode === 'full' ? t(store.lang, 'mode_full') : t(store.lang, 'mode_meta')}</div></div>
    </div>
    <div class="result-meta mono">{fmtDt(summary.started_at)}{summary.finished_at ? ` → ${fmtDt(summary.finished_at)}` : ''}</div>
    {#if summary.stats}
      <div class="dim">{t(store.lang, 'rows_fetched')}: {summary.stats.rows_fetched} · {t(store.lang, 'rows_sampled')}: {summary.stats.rows_sampled} · {t(store.lang, 'rows_analyzed')}: {summary.stats.rows_analyzed}</div>
    {/if}
    {#if summary.persistence_notes?.length}
      <div class="dim">{summary.persistence_notes.join(' · ')}</div>
    {/if}

    <div class="section-title">{t(store.lang, 'per_table')} ({tables?.items.length ?? 0})</div>
    {#if tables && tables.items.length > 0}
      <div class="table-card">
        <table class="grid-table">
          <thead><tr><th>테이블</th><th>상태</th><th>읽은 행</th><th>샘플 행</th><th>분석 행</th><th>Finding</th><th>영향 행</th></tr></thead>
          <tbody>
            {#each tables.items as tbl (tbl.table_id)}
              <tr>
                <td class="mono">{tbl.schema}.{tbl.table}</td>
                <td><Badge text={tbl.status} tone={statusTone(tbl.status)} /></td>
                <td class="mono">{tbl.rows_fetched}</td>
                <td class="mono">{tbl.rows_sampled}</td>
                <td class="mono">{tbl.rows_analyzed}</td>
                <td class="mono">{tbl.total_findings}</td>
                <td class="mono">{tbl.affected_rows}</td>
              </tr>
              {#if tbl.error}<tr><td colspan="7" class="error-box">{tbl.error}</td></tr>{/if}
            {/each}
          </tbody>
        </table>
      </div>
      <div class="export-actions">
        <button class="btn btn-sm" disabled={loading || tableOffset === 0} onclick={() => void loadRun(runId, Math.max(0, tableOffset - PAGE_SIZE), sampleOffset)}>이전</button>
        <span class="dim">{tableOffset + 1}–{tableOffset + tables.items.length}</span>
        <button class="btn btn-sm" disabled={loading || !tables.has_more} onclick={() => void loadRun(runId, tableOffset + PAGE_SIZE, sampleOffset)}>다음</button>
      </div>
    {:else if !loading}
      <div class="empty-hint">{t(store.lang, 'no_results')}</div>
    {/if}
    <div class="section-title">Finding samples ({samples?.items.length ?? 0})</div>
    {#if samples && samples.items.length > 0}
      {#each samples.items as sample (sample.id)}
        <div class="finding-line finding-detail">
          <div><strong class="mono">{sample.table_id}</strong> · {sample.column_id} · <strong>{sample.pii_type}</strong></div>
          <div class="dim">{t(store.lang, 'rows')} {sample.row_no} · {t(store.lang, 'row_fingerprint')}: {sample.fingerprint}</div>
          <div>{t(store.lang, 'masked_value')}: <span class="mono">{sample.masked_value || '—'}</span> · {t(store.lang, 'reason')}: {sample.evidence}</div>
          <div class="dim">{(sample.confidence * 100).toFixed(0)}% · {sample.created_at}</div>
        </div>
      {/each}
      <div class="export-actions">
        <button class="btn btn-sm" disabled={loading || sampleOffset === 0} onclick={() => void loadRun(runId, tableOffset, Math.max(0, sampleOffset - PAGE_SIZE))}>이전</button>
        <span class="dim">{sampleOffset + 1}–{sampleOffset + samples.items.length}</span>
        <button class="btn btn-sm" disabled={loading || !samples.has_more} onclick={() => void loadRun(runId, tableOffset, sampleOffset + PAGE_SIZE)}>다음</button>
      </div>
    {:else if !loading}
      <div class="empty-hint">{t(store.lang, 'no_results')}</div>
    {/if}
  {/if}
</div>
