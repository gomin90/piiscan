// Single gateway to the Tauri backend. All invoke() calls live here.
// Command names and argument keys are snake_case, exactly as the Rust side expects.
import { invoke } from '@tauri-apps/api/core';
import type {
  AiStatus,
  CatalogModel,
  ConnectionConfig,
  HubFileInfo,
  HubModel,
  InstalledModel,
  ScanOptions,
  ScanProgress,
  ScanResult,
  ReleaseStatus,
  Settings,
  TableInfo,
  TestResult,
  ColumnInfo,
  Page,
  PruneReport,
  ResultSort,
  PlanReport,
  StoredScanRun,
  TableSummaryRecord,
  ColumnSummaryRecord,
  FindingSampleRecord,
  ScanErrorRecord,
  TableProgressRecord,
  ExportFormat,
  ExportJobStatus,
} from './types';

export function cmd<T>(name: string, args?: Record<string, unknown>): Promise<T> {
  return invoke<T>(name, args);
}

export const api = {
  // Connections
  connectionsList: () => cmd<ConnectionConfig[]>('connections_list'),
  connectionsSave: (cfg: ConnectionConfig) => cmd<void>('connections_save', { cfg }),
  connectionsRemove: (id: string) => cmd<boolean>('connections_remove', { id }),
  connectionsTest: (id: string) => cmd<TestResult>('connections_test', { id }),

  // Explorer — Tauri 2 converts command args to camelCase on the JS side
  // (Rust `conn_id` must be passed as `connId`).
  explorerSchemas: (connId: string) => cmd<string[]>('explorer_schemas', { connId }),
  explorerTables: (connId: string, schema: string) =>
    cmd<TableInfo[]>('explorer_tables', { connId, schema }),
  explorerColumns: (connId: string, schema: string, table: string) =>
    cmd<ColumnInfo[]>('explorer_columns', { connId, schema, table }),

  // Models
  modelsCatalog: () => cmd<CatalogModel[]>('models_catalog'),
  modelsInstalled: () => cmd<InstalledModel[]>('models_installed'),
  modelsDownload: (key: string) => cmd<InstalledModel>('models_download', { key }),
  modelsRemove: (key: string) => cmd<boolean>('models_remove', { key }),
  modelsSearch: (query: string) => cmd<HubModel[]>('models_search', { query }),
  modelsHfFiles: (repo: string) => cmd<HubFileInfo[]>('models_hf_files', { repo }),
  modelsDownloadRepo: (p: {
    repo: string;
    files: string[];
    kind: 'ner_onnx' | 'judge_gguf';
    displayName: string;
  }) => cmd<InstalledModel>('models_download_repo', p),

  // Settings / AI
  settingsGet: () => cmd<Settings>('settings_get'),
  settingsSave: (settings: Settings) => cmd<void>('settings_save', { settings }),
  aiStatus: () => cmd<AiStatus>('ai_status'),
  checkForUpdates: () => cmd<ReleaseStatus>('check_for_updates'),

  // Scan
  scanStart: (connId: string, options: ScanOptions) =>
    cmd<string>('scan_start_persistent', { connId, options }),
  scanProgress: (runId: string) => cmd<ScanProgress>('scan_progress', { runId }),
  scanCancel: (runId: string) => cmd<void>('scan_cancel', { runId }),
  scanResult: (runId: string) => cmd<ScanResult | null>('scan_result', { runId }),
  scanPlan: (connId: string, options: ScanOptions) =>
    cmd<PlanReport>('scan_plan', { connId, options }),
  scanRunSummary: (runId: string) =>
    cmd<StoredScanRun>('scan_run_summary', { runId }),
  scanRunsList: (limit = 50, offset = 0) =>
    cmd<Page<StoredScanRun>>('scan_runs_list', { limit, offset }),
  scanRunDelete: (runId: string) => cmd<boolean>('scan_run_delete', { runId }),
  scanRunsPrune: () => cmd<PruneReport>('scan_runs_prune'),
  scanTableSummaries: (
    runId: string,
    tableId?: string,
    limit = 50,
    offset = 0,
    sort?: ResultSort,
  ) =>
    cmd<Page<TableSummaryRecord>>('scan_table_summaries_sorted', {
      runId,
      tableId: tableId ?? null,
      limit,
      offset,
      sort: sort ?? null,
    }),
  scanTableSummariesFiltered: (
    runId: string,
    tableId?: string,
    search?: string,
    status?: string,
    limit = 50,
    offset = 0,
    sort?: ResultSort,
  ) =>
    cmd<Page<TableSummaryRecord>>('scan_table_summaries_filtered', {
      runId,
      tableId: tableId ?? null,
      search: search ?? null,
      status: status ?? null,
      limit,
      offset,
      sort: sort ?? null,
    }),
  scanColumnSummaries: (
    runId: string,
    tableId: string,
    piiType?: string,
    search?: string,
    limit = 50,
    offset = 0,
    sort?: ResultSort,
  ) =>
    cmd<Page<ColumnSummaryRecord>>('scan_column_summaries_sorted', {
      runId,
      tableId,
      piiType: piiType ?? null,
      search: search ?? null,
      limit,
      offset,
      sort: sort ?? null,
    }),
  scanFindingSamples: (
    runId: string,
    tableId?: string,
    columnId?: string,
    piiType?: string,
    search?: string,
    limit = 50,
    offset = 0,
    sort?: ResultSort,
  ) =>
    cmd<Page<FindingSampleRecord>>('scan_finding_samples_sorted', {
      runId,
      tableId: tableId ?? null,
      columnId: columnId ?? null,
      piiType: piiType ?? null,
      search: search ?? null,
      limit,
      offset,
      sort: sort ?? null,
    }),
  scanFindingSamplesFiltered: (
    runId: string,
    tableId?: string,
    columnId?: string,
    piiType?: string,
    search?: string,
    minConfidence?: number,
    limit = 50,
    offset = 0,
    sort?: ResultSort,
  ) =>
    cmd<Page<FindingSampleRecord>>('scan_finding_samples_filtered', {
      runId,
      tableId: tableId ?? null,
      columnId: columnId ?? null,
      piiType: piiType ?? null,
      search: search ?? null,
      minConfidence: minConfidence ?? null,
      limit,
      offset,
      sort: sort ?? null,
    }),
  scanErrorPage: (runId: string, tableId?: string, limit = 50, offset = 0) =>
    cmd<Page<ScanErrorRecord>>('scan_error_page', {
      runId,
      tableId: tableId ?? null,
      limit,
      offset,
    }),
  scanTableProgress: (runId: string, limit = 50, offset = 0) =>
    cmd<Page<TableProgressRecord>>('scan_table_progress', { runId, limit, offset }),
  chooseExportPath: (format: ExportFormat) =>
    cmd<string | null>('choose_export_path', { format }),
  exportReport: (
    runId: string,
    format: ExportFormat,
    destination: string,
  ) => cmd<string>('export_report', { runId, format, destination }),
  exportCancel: (runId: string) => cmd<void>('export_cancel', { runId }),
  exportProgress: (runId: string) =>
    cmd<ExportJobStatus>('export_progress', { runId }),
  openHtmlReport: (runId: string) => cmd<string>('open_html_report', { runId }),
} as const;

export type ApiName = keyof typeof api;