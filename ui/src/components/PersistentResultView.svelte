<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import { api } from '../lib/tauri';
  import { clampPageSize } from '../lib/workbenchMetrics';
  import type {
    ColumnSummaryRecord,
    ExportFormat,
    FindingSampleRecord,
    Page,
    ResultSort,
    StoredScanRun,
    TableSummaryRecord,
  } from '../lib/types';
  import Badge from './Badge.svelte';
  import Icon from './Icon.svelte';

  let { runId }: { runId: string } = $props();
  type ResultSection = 'tables' | 'columns' | 'findings';

  let run = $state<StoredScanRun | null>(null);
  let runLoading = $state(false);
  let runError = $state<string | null>(null);
  let section = $state<ResultSection>('tables');
  let pageSize = $state(25);
  let tables = $state<Page<TableSummaryRecord> | null>(null);
  let columns = $state<Page<ColumnSummaryRecord> | null>(null);
  let findings = $state<Page<FindingSampleRecord> | null>(null);
  let tableOffset = $state(0);
  let columnOffset = $state(0);
  let findingOffset = $state(0);
  let selectedTableId = $state<string | null>(null);
  let tableLoading = $state(false);
  let columnLoading = $state(false);
  let findingLoading = $state(false);
  let tableError = $state<string | null>(null);
  let columnError = $state<string | null>(null);
  let findingError = $state<string | null>(null);
  let tableRequest = 0;
  let columnRequest = 0;
  let findingRequest = 0;
  let initializeRequest = 0;

  const loading = $derived(
    section === 'tables' ? tableLoading : section === 'columns' ? columnLoading : findingLoading,
  );
  const error = $derived(
    runError ?? (section === 'tables' ? tableError : section === 'columns' ? columnError : findingError),
  );

  let tableSearch = $state('');
  let tableStatus = $state('');
  let tableSort = $state<ResultSort>({ column: 'table_id', descending: false });
  let columnSearch = $state('');
  let columnPiiType = $state('');
  let columnSort = $state<ResultSort>({ column: 'column_id', descending: false });
  let findingTable = $state('');
  let findingColumn = $state('');
  let findingPiiType = $state('');
  let findingSearch = $state('');
  let findingMinConfidence = $state('');
  let findingSort = $state<ResultSort>({ column: 'id', descending: false });

  let exportMessage = $state<string | null>(null);
  let exporting = $state(false);
  let opening = $state(false);

  const summary = $derived(run?.summary ?? null);
  const sampledCoverage = $derived(
    run && (run.coverage.rows_sampled < run.coverage.rows_fetched || run.scan_options.sample_rate < 1),
  );

  function errText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }

  function statusTone(status: string): 'dim' | 'accent' | 'ok' | 'warn' | 'error' {
    if (status === 'done') return 'ok';
    if (status === 'failed') return 'error';
    if (status === 'partial' || status === 'cancelled' || status === 'paused') return 'warn';
    if (status === 'running' || status === 'pending') return 'accent';
    return 'dim';
  }

  function fmtDur(ms: number): string {
    if (ms < 1000) return `${ms} ms`;
    const seconds = ms / 1000;
    return seconds < 60 ? `${seconds.toFixed(1)} s` : `${Math.floor(seconds / 60)}m ${Math.round(seconds % 60)}s`;
  }

  function fmtDt(iso: string): string {
    const date = new Date(iso);
    if (Number.isNaN(date.getTime())) return iso;
    return date.toLocaleString(store.lang === 'ko' ? 'ko-KR' : 'en-US', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' });
  }

  function numberText(value: number): string {
    return value.toLocaleString(store.lang === 'ko' ? 'ko-KR' : 'en-US');
  }

  async function loadTables(offset = 0, id = runId): Promise<void> {
    const seq = ++tableRequest;
    tableLoading = true;
    tableError = null;
    try {
      const page = await api.scanTableSummariesFiltered(
        id,
        undefined,
        tableSearch.trim() || undefined,
        tableStatus || undefined,
        pageSize,
        offset,
        tableSort,
      );
      if (seq !== tableRequest || id !== runId) return;
      tables = page;
      tableOffset = offset;
    } catch (e) {
      if (seq === tableRequest && id === runId) tableError = errText(e);
    } finally {
      if (seq === tableRequest && id === runId) tableLoading = false;
    }
  }

  async function loadColumns(offset = 0): Promise<void> {
    const tableId = selectedTableId;
    if (!tableId) return;
    const id = runId;
    const seq = ++columnRequest;
    columnLoading = true;
    columnError = null;
    try {
      const page = await api.scanColumnSummaries(
        id,
        tableId,
        columnPiiType.trim() || undefined,
        columnSearch.trim() || undefined,
        pageSize,
        offset,
        columnSort,
      );
      if (seq !== columnRequest || id !== runId || tableId !== selectedTableId) return;
      columns = page;
      columnOffset = offset;
    } catch (e) {
      if (seq === columnRequest && id === runId && tableId === selectedTableId) columnError = errText(e);
    } finally {
      if (seq === columnRequest && id === runId && tableId === selectedTableId) columnLoading = false;
    }
  }

  async function loadFindings(offset = 0): Promise<void> {
    const id = runId;
    const seq = ++findingRequest;
    findingLoading = true;
    findingError = null;
    try {
      const page = await api.scanFindingSamplesFiltered(
        id,
        findingTable.trim() || undefined,
        findingColumn.trim() || undefined,
        findingPiiType.trim() || undefined,
        findingSearch.trim() || undefined,
        findingMinConfidence === '' ? undefined : Number(findingMinConfidence),
        pageSize,
        offset,
        findingSort,
      );
      if (seq !== findingRequest || id !== runId) return;
      findings = page;
      findingOffset = offset;
    } catch (e) {
      if (seq === findingRequest && id === runId) findingError = errText(e);
    } finally {
      if (seq === findingRequest && id === runId) findingLoading = false;
    }
  }

  async function initialize(id: string): Promise<void> {
    const seq = ++initializeRequest;
    run = null;
    runLoading = true;
    runError = null;
    // Invalidate every section request before clearing its data. The active
    // section is loaded after the summary so run switches cannot leave a blank
    // Findings/Columns view behind.
    tableRequest++;
    columnRequest++;
    findingRequest++;
    tableLoading = false;
    columnLoading = false;
    findingLoading = false;
    tableError = null;
    columnError = null;
    findingError = null;
    tables = null;
    columns = null;
    findings = null;
    selectedTableId = null;
    tableOffset = 0;
    columnOffset = 0;
    findingOffset = 0;
    exportMessage = null;
    try {
      const stored = await api.scanRunSummary(id);
      if (seq !== initializeRequest || id !== runId) return;
      run = stored;
      if (section === 'tables') await loadTables(0, id);
      else if (section === 'findings') await loadFindings(0);
      // Columns intentionally waits for a table selection.
    } catch (e) {
      if (seq === initializeRequest && id === runId) runError = errText(e);
    } finally {
      if (seq === initializeRequest && id === runId) runLoading = false;
    }
  }

  $effect(() => {
    const id = runId;
    void initialize(id);
    return () => { initializeRequest++; };
  });

  function changePageSize(event: Event): void {
    pageSize = clampPageSize(Number((event.currentTarget as HTMLSelectElement).value), 25);
    tableOffset = 0;
    columnOffset = 0;
    findingOffset = 0;
    if (section === 'tables') void loadTables(0);
    else if (section === 'columns') void loadColumns(0);
    else void loadFindings(0);
  }

  function changeSection(next: ResultSection): void {
    section = next;
    if (next === 'tables') void loadTables(tableOffset);
    else if (next === 'columns') void loadColumns(columnOffset);
    else void loadFindings(findingOffset);
  }

  function browseColumns(tableId: string): void {
    selectedTableId = tableId;
    columnOffset = 0;
    changeSection('columns');
  }

  function browseFindings(tableId?: string): void {
    if (tableId !== undefined) findingTable = tableId;
    findingOffset = 0;
    changeSection('findings');
  }

  function selectTable(table: TableSummaryRecord): void {
    store.selectDetail({ kind: 'table-summary', runId, table });
  }

  function selectColumn(column: ColumnSummaryRecord): void {
    store.selectDetail({ kind: 'column-summary', runId, column });
  }

  function selectFinding(finding: FindingSampleRecord): void {
    store.selectDetail({ kind: 'finding', runId, finding });
  }

  function toggleSort(current: ResultSort, column: string): ResultSort {
    return { column, descending: current.column === column ? !current.descending : false };
  }

  async function exportReport(format: ExportFormat): Promise<void> {
    const id = runId;
    if (exporting) return;
    exporting = true;
    exportMessage = null;
    try {
      const destination = await api.chooseExportPath(format);
      if (!destination) return;
      const path = await api.exportReport(id, format, destination);
      store.recordSavedReport({ runId: id, format, path, timestamp: new Date().toISOString() });
      exportMessage = `${t(store.lang, 'report_saved')}: ${path}`;
      store.info(exportMessage);
    } catch (e) {
      exportMessage = `${t(store.lang, 'export_failed')}: ${errText(e)}`;
      store.error(e, 'export_report');
    } finally {
      exporting = false;
    }
  }

  async function cancelExport(): Promise<void> {
    const id = runId;
    if (!exporting) return;
    try {
      await api.exportCancel(id);
      exportMessage = t(store.lang, 'export_cancel_requested');
      store.info(exportMessage);
    } catch (e) {
      store.error(e, 'export_cancel');
    }
  }

  async function openHtmlReport(): Promise<void> {
    const id = runId;
    if (opening) return;
    opening = true;
    exportMessage = null;
    try {
      const path = await api.openHtmlReport(id);
      exportMessage = `${t(store.lang, 'report_opened')}: ${path}`;
      store.info(exportMessage);
    } catch (e) {
      store.error(e, 'open_html_report');
    } finally {
      opening = false;
    }
  }
</script>

<div class="result-view persistent-result-view">
  {#if error}<div class="error-box" role="alert">{error}</div>{/if}
  {#if runLoading && !run}<div class="loading-state"><span class="loading-dot"></span>{t(store.lang, 'loading_results')}</div>{/if}
  {#if run && summary}
    <div class="workbench-heading result-heading">
      <div><div class="section-kicker">{t(store.lang, 'persistent_results')}</div><h2 class="view-title">{t(store.lang, 'scan_results')}</h2><p class="result-connection">{summary.connection_label} · <span class="mono">{runId}</span></p></div>
      <div class="export-actions">
        <button class="btn btn-sm" disabled={opening || exporting || store.devMock} onclick={() => void openHtmlReport()}><Icon name="external-link" size={12} />{t(store.lang, 'open_html')}</button>
        <button class="btn btn-sm" disabled={exporting || store.devMock} onclick={() => void exportReport('html')}>{t(store.lang, 'export_html')}</button>
        <button class="btn btn-sm" disabled={exporting || store.devMock} onclick={() => void exportReport('csv_masked')}>{t(store.lang, 'export_csv_masked')}</button>
        <button class="btn btn-sm" disabled={exporting || store.devMock} onclick={() => void exportReport('jsonl')}>JSONL</button>
        <button class="btn btn-sm btn-danger" disabled={!exporting || store.devMock} onclick={() => void cancelExport()}>{t(store.lang, 'cancel_export')}</button>
      </div>
    </div>
    <div class="privacy-callout"><Icon name="shield" size={13} />{t(store.lang, 'persistent_privacy_note')}</div>
    {#if store.devMock}<div class="dim">{t(store.lang, 'dev_export_unavailable')}</div>{/if}
    {#if exportMessage}<div class="export-message">{exportMessage}</div>{/if}

    <div class="summary-strip">
      <div><span>{t(store.lang, 'status')}</span><strong><Badge text={t(store.lang, `status_${summary.status}`)} tone={statusTone(summary.status)} /></strong></div>
      <div><span>{t(store.lang, 'tables')}</span><strong class="mono">{summary.tables_done}/{summary.tables_total}</strong></div>
      <div><span>{t(store.lang, 'rows_fetched')}</span><strong class="mono">{numberText(run.coverage.rows_fetched)}</strong></div>
      <div><span>{t(store.lang, 'rows_sampled')}</span><strong class="mono">{numberText(run.coverage.rows_sampled)}</strong></div>
      <div><span>{t(store.lang, 'rows_analyzed')}</span><strong class="mono">{numberText(run.coverage.rows_analyzed)}</strong></div>
      <div><span>{t(store.lang, 'finding_count')}</span><strong class="mono">{numberText(summary.findings_total)}</strong></div>
      <div><span>{t(store.lang, 'period')}</span><strong class="mono">{fmtDur(summary.duration_ms)}</strong></div>
    </div>
    <div class="result-meta mono">{fmtDt(summary.started_at)}{summary.finished_at ? ` → ${fmtDt(summary.finished_at)}` : ''}</div>
    <p class="dim coverage-note">{t(store.lang, 'coverage_observed_note')}</p>
    {#if sampledCoverage}<div class="warn-box coverage-warning"><Icon name="warning" size={13} />{t(store.lang, 'sampling_coverage_warning')}</div>{/if}
    {#if summary.persistence_notes?.length}<div class="dim persistence-notes">{summary.persistence_notes.join(' · ')}</div>{/if}

    <div class="result-toolbar">
      <div class="panel-tabs result-section-tabs" role="tablist">
        {#each ['tables', 'columns', 'findings'] as tab (tab)}
          <button class="panel-tab {section === tab ? 'active' : ''}" role="tab" aria-selected={section === tab} onclick={() => changeSection(tab as ResultSection)}>{t(store.lang, `result_${tab}`)}</button>
        {/each}
      </div>
      <label class="page-size">{t(store.lang, 'page_size')}<select class="input" value={pageSize} onchange={changePageSize}><option value="10">10</option><option value="25">25</option><option value="50">50</option><option value="100">100</option></select></label>
    </div>

    {#if section === 'tables'}
      <div class="filter-bar">
        <input class="input" value={tableSearch} placeholder={t(store.lang, 'search_table')} aria-label={t(store.lang, 'search_table')} oninput={(e) => { tableSearch = e.currentTarget.value; tableOffset = 0; void loadTables(0); }} />
        <select class="input" value={tableStatus} aria-label={t(store.lang, 'status')} onchange={(e) => { tableStatus = e.currentTarget.value; tableOffset = 0; void loadTables(0); }}><option value="">{t(store.lang, 'all')}</option><option value="done">{t(store.lang, 'status_done')}</option><option value="running">{t(store.lang, 'status_running')}</option><option value="failed">{t(store.lang, 'status_failed')}</option><option value="partial">{t(store.lang, 'status_partial')}</option><option value="cancelled">{t(store.lang, 'status_cancelled')}</option></select>
        <select class="input" aria-label={t(store.lang, 'sort')} value={tableSort.column} onchange={(e) => { tableSort = toggleSort(tableSort, e.currentTarget.value); tableOffset = 0; void loadTables(0); }}><option value="table_id">{t(store.lang, 'table')}</option><option value="status">{t(store.lang, 'status')}</option><option value="rows_fetched">{t(store.lang, 'rows_fetched')}</option><option value="rows_sampled">{t(store.lang, 'rows_sampled')}</option><option value="rows_analyzed">{t(store.lang, 'rows_analyzed')}</option><option value="total_findings">{t(store.lang, 'finding_count')}</option><option value="affected_rows">{t(store.lang, 'affected_rows')}</option></select>
        <button class="btn btn-sm" onclick={() => { tableSort = toggleSort(tableSort, tableSort.column); void loadTables(0); }}>{t(store.lang, 'sort')}: {tableSort.column} {tableSort.descending ? '↓' : '↑'}</button>
      </div>
      {#if loading}<div class="loading-state"><span class="loading-dot"></span>{t(store.lang, 'loading')}</div>{:else if !tables || tables.items.length === 0}<div class="empty-hint">{t(store.lang, 'no_results')}</div>{:else}
        <div class="table-card"><table class="grid-table result-grid"><thead><tr><th>{t(store.lang, 'table')}</th><th>{t(store.lang, 'status')}</th><th>{t(store.lang, 'rows_fetched')}</th><th>{t(store.lang, 'rows_sampled')}</th><th>{t(store.lang, 'rows_analyzed')}</th><th>{t(store.lang, 'finding_count')}</th><th>{t(store.lang, 'affected_rows')}</th><th></th></tr></thead><tbody>
          {#each tables.items as table (table.table_id)}<tr class="selectable-row {store.detailSelection?.kind === 'table-summary' && store.detailSelection.table.table_id === table.table_id ? 'selected' : ''}" onclick={() => selectTable(table)} onkeydown={(e) => { if (e.key === 'Enter') selectTable(table); }} tabindex="0"><td class="mono">{table.table_id}</td><td><Badge text={table.status} tone={statusTone(table.status)} /></td><td class="mono">{numberText(table.rows_fetched)}</td><td class="mono">{numberText(table.rows_sampled)}</td><td class="mono">{numberText(table.rows_analyzed)}</td><td class="mono">{numberText(table.total_findings)}</td><td class="mono">{numberText(table.affected_rows)}</td><td><div class="row"><button class="btn btn-sm" onclick={(e) => { e.stopPropagation(); browseColumns(table.table_id); }}>{t(store.lang, 'columns')}</button><button class="btn btn-sm" onclick={(e) => { e.stopPropagation(); browseFindings(table.table_id); }}>{t(store.lang, 'result_findings')}</button></div></td></tr>{#if table.error}<tr><td colspan="8" class="error-text">{table.error}</td></tr>{/if}{/each}
        </tbody></table></div>
        <div class="pagination-row"><button class="btn btn-sm" disabled={tableOffset === 0 || loading} onclick={() => void loadTables(Math.max(0, tableOffset - pageSize))}>{t(store.lang, 'previous')}</button><span class="dim">{tableOffset + 1}–{tableOffset + tables.items.length}</span><button class="btn btn-sm" disabled={!tables.has_more || loading} onclick={() => void loadTables(tableOffset + pageSize)}>{t(store.lang, 'next')}</button></div>
      {/if}
    {:else if section === 'columns'}
      <div class="filter-bar"><span class="filter-context mono">{selectedTableId ?? t(store.lang, 'select_table_first')}</span><input class="input" value={columnSearch} placeholder={t(store.lang, 'search_column')} oninput={(e) => { columnSearch = e.currentTarget.value; columnOffset = 0; void loadColumns(0); }} /><input class="input" value={columnPiiType} placeholder={t(store.lang, 'filter_type')} oninput={(e) => { columnPiiType = e.currentTarget.value; columnOffset = 0; void loadColumns(0); }} /><select class="input" aria-label={t(store.lang, 'sort')} value={columnSort.column} onchange={(e) => { columnSort = toggleSort(columnSort, e.currentTarget.value); columnOffset = 0; void loadColumns(0); }}><option value="column_id">{t(store.lang, 'column')}</option><option value="pii_type">{t(store.lang, 'filter_type')}</option><option value="findings_count">{t(store.lang, 'finding_count')}</option><option value="affected_rows">{t(store.lang, 'affected_rows')}</option><option value="confidence">{t(store.lang, 'confidence')}</option><option value="risk_level">{t(store.lang, 'risk')}</option></select><button class="btn btn-sm" disabled={!selectedTableId} onclick={() => { columnSort = toggleSort(columnSort, columnSort.column); void loadColumns(0); }}>{t(store.lang, 'sort')}: {columnSort.column} {columnSort.descending ? '↓' : '↑'}</button></div>
      {#if !selectedTableId}<div class="empty-hint">{t(store.lang, 'select_table_first')}</div>{:else if loading}<div class="loading-state"><span class="loading-dot"></span>{t(store.lang, 'loading')}</div>{:else if !columns || columns.items.length === 0}<div class="empty-hint">{t(store.lang, 'no_results')}</div>{:else}
        <div class="table-card"><table class="grid-table result-grid"><thead><tr><th>{t(store.lang, 'column')}</th><th>{t(store.lang, 'filter_type')}</th><th>{t(store.lang, 'risk')}</th><th>{t(store.lang, 'finding_count')}</th><th>{t(store.lang, 'affected_rows')}</th><th>{t(store.lang, 'confidence')}</th><th>{t(store.lang, 'col_type')}</th></tr></thead><tbody>
          {#each columns.items as column (`${column.column_id}:${column.pii_type}`)}<tr class="selectable-row" tabindex="0" onclick={() => selectColumn(column)} onkeydown={(e) => { if (e.key === 'Enter') selectColumn(column); }}><td class="mono">{column.column_id}</td><td><Badge text={column.pii_type} tone="warn" /></td><td><Badge text={column.risk_level} tone="accent" /></td><td class="mono">{numberText(column.findings_count)}</td><td class="mono">{numberText(column.affected_rows)}</td><td class="mono">{Math.round(column.confidence * 100)}%</td><td class="mono">{column.data_type}</td></tr>{/each}
        </tbody></table></div>
        <div class="pagination-row"><button class="btn btn-sm" disabled={columnOffset === 0 || loading} onclick={() => void loadColumns(Math.max(0, columnOffset - pageSize))}>{t(store.lang, 'previous')}</button><span class="dim">{columnOffset + 1}–{columnOffset + columns.items.length}</span><button class="btn btn-sm" disabled={!columns.has_more || loading} onclick={() => void loadColumns(columnOffset + pageSize)}>{t(store.lang, 'next')}</button></div>
      {/if}
    {:else}
      <div class="filter-bar findings-filter"><input class="input" value={findingTable} placeholder={t(store.lang, 'table_id')} oninput={(e) => { findingTable = e.currentTarget.value; findingOffset = 0; void loadFindings(0); }} /><input class="input" value={findingColumn} placeholder={t(store.lang, 'column')} oninput={(e) => { findingColumn = e.currentTarget.value; findingOffset = 0; void loadFindings(0); }} /><input class="input" value={findingPiiType} placeholder={t(store.lang, 'filter_type')} oninput={(e) => { findingPiiType = e.currentTarget.value; findingOffset = 0; void loadFindings(0); }} /><input class="input" value={findingSearch} placeholder={t(store.lang, 'search_findings')} oninput={(e) => { findingSearch = e.currentTarget.value; findingOffset = 0; void loadFindings(0); }} /><select class="input" value={findingMinConfidence} aria-label={t(store.lang, 'min_confidence')} onchange={(e) => { findingMinConfidence = e.currentTarget.value; findingOffset = 0; void loadFindings(0); }}><option value="">{t(store.lang, 'all_confidence')}</option><option value="0.5">≥ 50%</option><option value="0.8">≥ 80%</option><option value="0.95">≥ 95%</option></select><select class="input" aria-label={t(store.lang, 'sort')} value={findingSort.column} onchange={(e) => { findingSort = toggleSort(findingSort, e.currentTarget.value); findingOffset = 0; void loadFindings(0); }}><option value="id">ID</option><option value="table_id">{t(store.lang, 'table')}</option><option value="column_id">{t(store.lang, 'column')}</option><option value="pii_type">{t(store.lang, 'filter_type')}</option><option value="row_no">{t(store.lang, 'row_no')}</option><option value="confidence">{t(store.lang, 'confidence')}</option><option value="created_at">{t(store.lang, 'timestamp')}</option></select><button class="btn btn-sm" onclick={() => { findingSort = toggleSort(findingSort, findingSort.column); void loadFindings(0); }}>{t(store.lang, 'sort')}: {findingSort.column} {findingSort.descending ? '↓' : '↑'}</button></div>
      {#if loading}<div class="loading-state"><span class="loading-dot"></span>{t(store.lang, 'loading')}</div>{:else if !findings || findings.items.length === 0}<div class="empty-hint">{t(store.lang, 'no_results')}</div>{:else}
        <div class="finding-grid">{#each findings.items as finding (finding.id)}<button class="finding-row selectable-row" onclick={() => selectFinding(finding)}><div class="finding-row-title"><span class="mono">{finding.table_id} / {finding.column_id}</span><Badge text={finding.pii_type} tone="warn" /><span class="mono">{Math.round(finding.confidence * 100)}%</span></div><div class="finding-masked mono">{t(store.lang, 'masked_value')}: {finding.masked_value || '—'}</div><div class="finding-meta mono">row_no={finding.row_no} · fingerprint={finding.fingerprint} · row_key={finding.row_key || '—'}</div><div class="finding-evidence">{t(store.lang, 'reason')}: {finding.evidence || '—'}</div></button>{/each}</div>
        <div class="pagination-row"><button class="btn btn-sm" disabled={findingOffset === 0 || loading} onclick={() => void loadFindings(Math.max(0, findingOffset - pageSize))}>{t(store.lang, 'previous')}</button><span class="dim">{findingOffset + 1}–{findingOffset + findings.items.length}</span><button class="btn btn-sm" disabled={!findings.has_more || loading} onclick={() => void loadFindings(findingOffset + pageSize)}>{t(store.lang, 'next')}</button></div>
      {/if}
    {/if}
  {/if}
</div>
