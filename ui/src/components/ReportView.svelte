<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import { api } from '../lib/tauri';
  import type { ExportFormat, StoredScanRun } from '../lib/types';
  import Badge from './Badge.svelte';
  import Icon from './Icon.svelte';

  let { runId }: { runId: string } = $props();
  let run = $state<StoredScanRun | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let exporting = $state(false);
  let opening = $state(false);
  let message = $state<string | null>(null);
  let request = 0;

  $effect(() => {
    const id = runId;
    const seq = ++request;
    run = null;
    loading = true;
    error = null;
    void api.scanRunSummary(id)
      .then((value) => { if (seq === request && id === runId) run = value; })
      .catch((e: unknown) => {
        if (seq === request && id === runId) error = e instanceof Error ? e.message : String(e);
      })
      .finally(() => { if (seq === request && id === runId) loading = false; });
    return () => { request++; };
  });

  async function exportReport(format: ExportFormat): Promise<void> {
    const id = runId;
    if (exporting) return;
    exporting = true;
    message = null;
    try {
      const destination = await api.chooseExportPath(format);
      if (!destination) return;
      const path = await api.exportReport(id, format, destination);
      store.recordSavedReport({ runId: id, format, path, timestamp: new Date().toISOString() });
      message = `${t(store.lang, 'report_saved')}: ${path}`;
      store.info(message);
    } catch (e) {
      message = `${t(store.lang, 'export_failed')}: ${e instanceof Error ? e.message : String(e)}`;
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
      message = t(store.lang, 'export_cancel_requested');
      store.info(message);
    } catch (e) {
      store.error(e, 'export_cancel');
    }
  }

  async function openHtmlReport(): Promise<void> {
    const id = runId;
    if (opening) return;
    opening = true;
    message = null;
    try {
      const path = await api.openHtmlReport(id);
      message = `${t(store.lang, 'report_opened')}: ${path}`;
      store.info(message);
    } catch (e) {
      store.error(e, 'open_html_report');
    } finally {
      opening = false;
    }
  }
</script>

<section class="report-view">
  <div class="workbench-heading"><div><div class="section-kicker">{t(store.lang, 'report')}</div><h2 class="view-title">{t(store.lang, 'report')}</h2><p class="view-description mono">{runId}</p></div><button class="btn btn-sm" onclick={() => store.openRun(runId)}>{t(store.lang, 'open_results')}</button></div>
  {#if loading}<div class="loading-state"><span class="loading-dot"></span>{t(store.lang, 'loading')}</div>{/if}
  {#if error}<div class="error-box">{error}</div>{/if}
  {#if run}
    <div class="report-summary"><Badge text={t(store.lang, `status_${run.summary.status}`)} tone={run.summary.status === 'done' ? 'ok' : 'warn'} /><span>{run.summary.connection_label}</span><span class="mono">{run.summary.findings_total} {t(store.lang, 'findings')}</span></div>
    <div class="privacy-callout"><Icon name="shield" size={14} />{t(store.lang, 'export_privacy_note')}</div>
    <div class="export-actions report-export-actions">
      <button class="btn btn-sm btn-primary" disabled={opening || exporting || store.devMock} onclick={() => void openHtmlReport()}><Icon name="external-link" size={13} />{t(store.lang, 'open_html')}</button>
      <button class="btn btn-sm" disabled={exporting || store.devMock} onclick={() => void exportReport('html')}>{t(store.lang, 'export_html')}</button>
      <button class="btn btn-sm" disabled={exporting || store.devMock} onclick={() => void exportReport('csv_masked')}>{t(store.lang, 'export_csv_masked')}</button>
      <button class="btn btn-sm" disabled={exporting || store.devMock} onclick={() => void exportReport('jsonl')}>JSONL</button>
      <button class="btn btn-sm btn-danger" disabled={!exporting || store.devMock} onclick={() => void cancelExport()}>{t(store.lang, 'cancel_export')}</button>
    </div>
    {#if store.devMock}<div class="dim">{t(store.lang, 'dev_export_unavailable')}</div>{/if}
    {#if message}<div class="export-message">{message}</div>{/if}
  {/if}
  <div class="section-title">{t(store.lang, 'saved_reports')}</div>
  {#if store.savedReports.filter((report) => report.runId === runId).length === 0}
    <div class="dim">{t(store.lang, 'no_saved_reports')}</div>
  {:else}
    <div class="table-card"><table class="grid-table"><thead><tr><th>{t(store.lang, 'format')}</th><th>{t(store.lang, 'path')}</th><th>{t(store.lang, 'timestamp')}</th></tr></thead><tbody>
      {#each store.savedReports.filter((report) => report.runId === runId) as report (`${report.format}:${report.path}`)}<tr><td>{report.format}</td><td class="mono break-anywhere">{report.path}</td><td>{report.timestamp}</td></tr>{/each}
    </tbody></table></div>
  {/if}
</section>
