// Browser dev fallback IPC.
// Outside the Tauri shell (plain `npm run dev` in a browser) every invoke()
// would throw because window.__TAURI_INTERNALS__ is missing. This module
// installs an in-memory shim backed by the demo fixtures in ui/mock so all
// views are fully clickable.
// DEV-only: main.ts imports it dynamically behind `import.meta.env.DEV`, so
// production/Tauri builds never include this module.
import connsFixture from '../../mock/conns.json';
import catalogFixture from '../../mock/catalog.json';
import scanFixture from '../../mock/scan-full.json';
import type {
  AiStatus,
  CatalogModel,
  ColumnInfo,
  ConnectionConfig,
  HubFileInfo,
  HubModel,
  InstalledModel,
  PlanReport,
  ReleaseStatus,
  ScanOptions,
  ScanPlan,
  ScanResult,
  ScanStrategy,
  Settings,
  TableInfo,
  TablePreflight,
  TestResult,
  StoredScanRun,
  TableSummaryRecord,
  ColumnSummaryRecord,
  FindingSampleRecord,
  ScanErrorRecord,
  TableProgressRecord,
  Page,
  ResultSort,
} from './types';

type Args = Record<string, unknown> | undefined;

// Release guard: `npm run check:no-mock` (scripts/check-no-mock.mjs) fails the
// production build if this sentinel string — or a dev-mock chunk file — ever
// shows up in dist/. A string literal survives minification, so an accidental
// inclusion of this module can never slip into a release silently.
export const DEV_MOCK_SENTINEL = '__PIISCAN_DEV_MOCK__';

const DEFAULT_SETTINGS: Settings = {
  language: 'ko',
  theme: 'dark',
  scan_batch_size: 1000,
  scan_max_rows: 0,
  scan_sample_rate: 1.0,
  keep_detail_hits: 20000,
  keep_detail_samples: 50,
  sidecar_retention_days: 30,
  sidecar_max_runs: 200,
  sidecar_max_bytes: 1 << 30,
  ai_enabled: true,
  ai_review_mode: 'selective',
  ai_max_reviews_per_run: 5000,
  ai_cell_batch_size: 200,
  active_judge_model: null,
  active_ner_model: null,
  llm_backend: 'none',
  llm_base_url: '',
  llm_model: '',
};

const state = {
  connections: structuredClone(connsFixture) as unknown as ConnectionConfig[],
  settings: { ...DEFAULT_SETTINGS },
  installed: [] as InstalledModel[],
  scanStep: 0,
  mockRunId: scanFixture.summary.run_id as string,
  deletedRuns: new Set<string>(),
};

const TABLES: TableInfo[] = [
  { schema: 'main', name: 'audit_logs', kind: 'TABLE', row_estimate: 2 },
  { schema: 'main', name: 'customers', kind: 'TABLE', row_estimate: 5 },
];

const COLUMNS: Record<string, [string, string, boolean, boolean][]> = {
  audit_logs: [
    ['log_id', 'INTEGER', false, true],
    ['operator_email', 'VARCHAR(100)', true, false],
    ['client_ip', 'VARCHAR(45)', true, false],
    ['api_key', 'VARCHAR(64)', true, false],
    ['note', 'TEXT', true, false],
  ],
  customers: [
    ['cust_id', 'INTEGER', false, true],
    ['name', 'VARCHAR(50)', true, false],
    ['rrn', 'VARCHAR(14)', true, false],
    ['email', 'VARCHAR(100)', true, false],
    ['phone', 'VARCHAR(20)', true, false],
    ['card_no', 'VARCHAR(20)', true, false],
    ['address', 'VARCHAR(200)', true, false],
    ['signup_at', 'DATETIME', true, false],
  ],
};

function colInfo(table: string): ColumnInfo[] {
  return (COLUMNS[table] ?? []).map((c, i) => ({
    schema: 'main',
    table,
    name: c[0],
    position: i + 1,
    data_type: c[1],
    is_nullable: c[2],
    is_primary_key: c[3],
  }));
}

const SCAN_STEPS = [
  {
    status: 'running' as const,
    current_table: 'audit_logs',
    tables_total: 2,
    tables_done: 0,
    rows_scanned: 1,
    rows_in_table: 2,
    findings_total: 2,
    message: 'audit_logs scanning (1/2 rows)',
  },
  {
    status: 'running' as const,
    current_table: 'audit_logs',
    tables_total: 2,
    tables_done: 1,
    rows_scanned: 2,
    rows_in_table: 0,
    findings_total: 4,
    message: 'audit_logs done — 4 cell findings',
  },
  {
    status: 'running' as const,
    current_table: 'customers',
    tables_total: 2,
    tables_done: 1,
    rows_scanned: 4,
    rows_in_table: 5,
    findings_total: 27,
    message: 'customers scanning (4/7 rows)',
  },
  {
    status: 'done' as const,
    current_table: null,
    tables_total: 2,
    tables_done: 2,
    rows_scanned: 7,
    rows_in_table: 0,
    findings_total: 49,
    message: 'scan complete — 7 rows / 49 findings',
  },
];

function mockPlan(options: ScanOptions): PlanReport {
  const requested = options.tables;
  const matches = (table: TableInfo, target: string): boolean =>
    target === `${table.schema}.${table.name}` || target === `schema:${table.schema}`;
  const selected = requested.length === 0
    ? TABLES
    : TABLES.filter((table) => requested.some((target) => matches(table, target)));
  const errors = requested
    .filter((target) => !TABLES.some((table) => matches(table, target)))
    .map((target) => `unknown mock scan target: ${target}`);
  const plans: ScanPlan[] = selected.map((table) => {
    const tableId = `${table.schema}.${table.name}`;
    const strategy: ScanStrategy = options.mode === 'meta_only'
      ? 'metadata'
      : options.sample_rate < 1
        ? 'sample'
        : 'chunked';
    const estimatedRows = table.row_estimate ?? null;
    const estimatedBytes = estimatedRows === null ? null : estimatedRows * 1024;
    const estimateSource = 'mock catalog row estimate';
    const preflight: TablePreflight = {
      table_id: tableId,
      schema: table.schema,
      table: table.name,
      kind: table.kind,
      columns: colInfo(table.name).map((column) => ({
        name: column.name,
        data_type: column.data_type,
        is_primary_key: column.is_primary_key,
        is_nullable: column.is_nullable,
        is_binary: /BLOB|BINARY/i.test(column.data_type),
        excluded: false,
      })),
      indexes: 0,
      partitioned: false,
      estimated_rows: estimatedRows,
      estimated_bytes: estimatedBytes,
      estimate_source: estimateSource,
      change_column: table.name === 'customers' ? 'signup_at' : null,
    };
    return {
      scan_id: 'run-plan-mock',
      table_id: tableId,
      schema: table.schema,
      table: table.name,
      strategy,
      reason: strategy === 'metadata'
        ? 'metadata-only scan; no cell reads'
        : strategy === 'sample'
          ? 'requested deterministic row sampling'
          : 'non-nullable PK supports keyset chunks',
      risks: [
        'Persistent resume is not wired; the checkpoint is a fingerprint, not a restorable cursor.',
        'A change column exists, but incremental scan requires a trusted previous watermark and schema validation.',
      ],
      estimated_rows: estimatedRows,
      estimated_bytes: estimatedBytes,
      estimate_source: estimateSource,
      cursor_strategy: strategy === 'metadata' ? 'metadata' : 'keyset',
      sampling_rate: options.sample_rate,
      resume_supported: false,
      partitioned: false,
      incremental_supported: false,
      preflight,
    };
  });
  return { plans, errors };
}

const legacyScan = scanFixture as unknown as ScanResult;

function mockStoredRun(runId: string): StoredScanRun {
  const stats = legacyScan.summary.stats ?? {
    rows_fetched: legacyScan.summary.rows_scanned,
    rows_sampled: legacyScan.summary.rows_scanned,
    rows_analyzed: legacyScan.summary.rows_scanned,
    rows_with_findings: 0,
    findings_count: legacyScan.summary.findings_total,
  };
  return {
    summary: { ...legacyScan.summary, run_id: runId, stats },
    database_info: 'SQLite · browser development fixture',
    scan_options: { mode: 'full', tables: [], batch_size: 1000, max_rows: 0, sample_rate: 1, ai_review: false, include_clean: false },
    rule_version: 'mock-rules-v1',
    coverage: stats,
  };
}

function mockPage<T>(items: T[], limit: number, offset: number): Page<T> {
  const safeLimit = Math.max(1, Math.min(200, Math.floor(limit)));
  const safeOffset = Math.max(0, Math.floor(offset));
  const hasMore = items.length > safeOffset + safeLimit;
  return {
    items: items.slice(safeOffset, safeOffset + safeLimit),
    has_more: hasMore,
    next_offset: hasMore ? safeOffset + safeLimit : null,
  };
}

function mockSort<T>(items: T[], sort: ResultSort | undefined, value: (item: T) => string | number): T[] {
  if (!sort) return items;
  return [...items].sort((a, b) => {
    const left = value(a);
    const right = value(b);
    const result = typeof left === 'number' && typeof right === 'number'
      ? left - right
      : String(left).localeCompare(String(right));
    return sort.descending ? -result : result;
  });
}

function mockTables(runId: string): TableSummaryRecord[] {
  return legacyScan.tables.map((table) => {
    const stats = table.stats;
    const affectedRows = stats?.rows_with_findings ?? new Set(table.findings.map((finding) => finding.row_no)).size;
    return {
      scan_id: runId,
      table_id: `${table.schema}.${table.table}`,
      schema: table.schema,
      table: table.table,
      status: table.failed ? 'failed' : table.cancelled ? 'cancelled' : 'done',
      rows_fetched: stats?.rows_fetched ?? table.rows_scanned,
      rows_sampled: stats?.rows_sampled ?? table.rows_scanned,
      rows_analyzed: stats?.rows_analyzed ?? table.rows_scanned,
      total_findings: stats?.findings_count ?? table.findings.length + table.meta_risks.length,
      affected_rows: affectedRows,
      risk_summary: JSON.stringify({ sensitive_review_required: table.sensitive_review_required ?? false, meta_risks: table.meta_risks.length }),
      error: table.error,
      checkpoint: null,
    };
  });
}

function mockColumns(runId: string): ColumnSummaryRecord[] {
  const records = new Map<string, ColumnSummaryRecord>();
  const affectedRows = new Map<string, Set<number>>();
  for (const table of legacyScan.tables) {
    const tableId = `${table.schema}.${table.table}`;
    for (const finding of table.findings) {
      const key = `${tableId}:${finding.column}:${finding.finding.pii_type}`;
      const previous = records.get(key);
      const rows = affectedRows.get(key) ?? new Set<number>();
      rows.add(finding.row_no);
      affectedRows.set(key, rows);
      records.set(key, {
        scan_id: runId,
        table_id: tableId,
        column_id: finding.column,
        pii_type: finding.finding.pii_type,
        findings_count: (previous?.findings_count ?? 0) + 1,
        affected_rows: rows.size,
        confidence: Math.max(previous?.confidence ?? 0, finding.finding.confidence),
        risk_level: finding.finding.confidence >= 0.8 ? 'high' : finding.finding.confidence >= 0.5 ? 'medium' : 'low',
        data_type: COLUMNS[table.table]?.find((column) => column[0] === finding.column)?.[1] ?? 'unknown',
      });
    }
  }
  return [...records.values()];
}

function mockFindings(runId: string): FindingSampleRecord[] {
  const records: FindingSampleRecord[] = [];
  for (const table of legacyScan.tables) {
    const tableId = `${table.schema}.${table.table}`;
    for (const finding of table.findings) {
      records.push({
        id: records.length + 1,
        scan_id: runId,
        table_id: tableId,
        column_id: finding.column,
        pii_type: finding.finding.pii_type,
        masked_value: '••••••',
        fingerprint: `mock-fingerprint-${records.length + 1}`,
        evidence: finding.finding.detail,
        row_no: finding.row_no,
        row_key: `mock-key-${finding.row_no}`,
        confidence: finding.finding.confidence,
        created_at: legacyScan.summary.started_at,
        schema: table.schema,
        table: table.table,
        data_type: COLUMNS[table.table]?.find((column) => column[0] === finding.column)?.[1] ?? 'unknown',
      });
    }
  }
  return records;
}

function filteredTables(runId: string, search?: string, status?: string, sort?: ResultSort): TableSummaryRecord[] {
  const query = search?.toLowerCase();
  return mockSort(
    mockTables(runId).filter((table) =>
      (!query || table.table_id.toLowerCase().includes(query)) && (!status || table.status === status)
    ),
    sort,
    (table) => (table as unknown as Record<string, string | number>)[sort?.column ?? 'table_id'] ?? '',
  );
}

function filteredColumns(runId: string, tableId: string, piiType?: string, search?: string, sort?: ResultSort): ColumnSummaryRecord[] {
  const query = search?.toLowerCase();
  return mockSort(
    mockColumns(runId).filter((column) =>
      column.table_id === tableId && (!piiType || column.pii_type === piiType) &&
      (!query || column.column_id.toLowerCase().includes(query))
    ),
    sort,
    (column) => (column as unknown as Record<string, string | number>)[sort?.column ?? 'column_id'] ?? '',
  );
}

function filteredFindings(
  runId: string,
  tableId?: string,
  columnId?: string,
  piiType?: string,
  search?: string,
  minConfidence?: number,
  sort?: ResultSort,
): FindingSampleRecord[] {
  const query = search?.toLowerCase();
  return mockSort(
    mockFindings(runId).filter((finding) =>
      (!tableId || finding.table_id === tableId) && (!columnId || finding.column_id === columnId) &&
      (!piiType || finding.pii_type === piiType) && (minConfidence === undefined || finding.confidence >= minConfidence) &&
      (!query || finding.masked_value.toLowerCase().includes(query) || finding.evidence.toLowerCase().includes(query))
    ),
    sort,
    (finding) => (finding as unknown as Record<string, string | number>)[sort?.column ?? 'id'] ?? '',
  );
}

function publicConnection(conn: ConnectionConfig): ConnectionConfig {
  // Keep the mock's session credential internally, but mirror the real IPC
  // contract: only redacted metadata crosses the boundary.
  const metadata: ConnectionConfig = { ...conn };
  delete metadata.password;
  return {
    ...metadata,
    has_password: Boolean(conn.password || conn.password_env),
  };
}

async function invoke(cmd: string, args?: Args): Promise<unknown> {
  switch (cmd) {
    // ---- connections ----
    case 'connections_list':
      return state.connections.map(publicConnection);
    case 'connections_save': {
      const cfg = args?.['cfg'] as ConnectionConfig;
      const existing = state.connections.find((c) => c.id === cfg.id);
      if (existing) {
        const envChanged = (existing.password_env ?? null) !== (cfg.password_env ?? null);
        const password = cfg.password || (envChanged ? undefined : existing.password);
        Object.assign(existing, cfg);
        existing.password = password;
      } else state.connections.push({ ...cfg, id: crypto.randomUUID() });
      return null;
    }
    case 'connections_remove': {
      const id = args?.['id'] as string;
      const before = state.connections.length;
      state.connections = state.connections.filter((c) => c.id !== id);
      return state.connections.length < before;
    }
    case 'connections_test': {
      const id = args?.['id'] as string;
      const conn = state.connections.find((c) => c.id === id);
      if (!conn) return { ok: false, error: `connection not found: ${id}` } satisfies TestResult;
      return { ok: true, server_version: '3.45.1 (SQLite)', latency_ms: 4 } satisfies TestResult;
    }

    // ---- explorer ----
    case 'explorer_schemas':
      return ['main'];
    case 'explorer_tables':
      return TABLES;
    case 'explorer_columns':
      return colInfo(String(args?.['table'] ?? ''));

    // ---- models ----
    case 'models_catalog':
      return catalogFixture as CatalogModel[];
    case 'models_installed':
      return state.installed;
    case 'models_download': {
      const key = String(args?.['key']);
      const cat = (catalogFixture as CatalogModel[]).find((m) => m.key === key);
      if (!cat) throw new Error(`unknown model: ${key}`);
      const im: InstalledModel = {
        key: cat.key,
        repo: cat.repo,
        file: cat.files[0] ?? `${cat.key}.bin`,
        files: cat.files,
        display_name: cat.display_name,
        kind: cat.kind,
        size_bytes: 486539264,
        installed_at: new Date().toISOString(),
        source: 'mock',
      };
      state.installed = [...state.installed, im];
      return im;
    }
    case 'models_remove': {
      const key = String(args?.['key']);
      const before = state.installed.length;
      state.installed = state.installed.filter((m) => m.key !== key);
      return state.installed.length < before;
    }
    case 'models_search': {
      const q = String(args?.['query'] ?? '');
      const hits: HubModel[] = [
        { id: `${q}-ner-ko`, downloads: 12345, likes: 42, pipeline_tag: 'token-classification', description: 'Korean NER demo hit' },
        { id: `${q}-judge-8b`, downloads: 6789, likes: 17, pipeline_tag: 'text-generation', description: 'Judge LLM demo hit' },
      ];
      return hits;
    }
    case 'models_hf_files': {
      return [
        { rfilename: 'config.json', size: 1187 },
        { rfilename: 'README.md', size: 4200 },
        { rfilename: 'tokenizer.json', size: 2100000 },
        { rfilename: 'model.safetensors', size: 1300000000 },
      ] satisfies HubFileInfo[];
    }
    case 'models_download_repo': {
      const repo = String(args?.['repo'] ?? '');
      const files = (args?.['files'] as string[]) ?? [];
      const kind = (args?.['kind'] as InstalledModel['kind']) ?? 'ner_onnx';
      const displayName = (args?.['displayName'] as string) || repo;
      const im: InstalledModel = {
        key: repo.replace(/\//g, '__').toLowerCase(),
        repo,
        file: files[0] ?? '',
        files,
        display_name: displayName,
        kind,
        size_bytes: files.length * 325000000,
        installed_at: new Date().toISOString(),
        source: 'hf',
      };
      state.installed = [...state.installed, im];
      return im;
    }

    // ---- settings / AI ----
    case 'settings_get':
      return state.settings;
    case 'settings_save': {
      state.settings = { ...(args?.['settings'] as Settings) };
      return null;
    }
    case 'ai_status': {
      const s = state.settings;
      const backend = s.llm_backend ?? 'none';
      const note =
        backend === 'jevai'
          ? 'Jev는 TypeSafe System One Choice API로 연결합니다. TYPESAFE_API_KEY가 필요합니다.'
          : backend === 'byo'
            ? 'BYO LLM은 OpenAI 호환 completions API로 연결합니다.'
            : backend === 'anthropic'
              ? 'Anthropic은 Messages API로 연결합니다. ANTHROPIC_API_KEY와 모델 ID가 필요합니다.'
              : backend === 'alibaba'
                ? 'Alibaba는 Model Studio OpenAI 호환 API로 연결합니다. DASHSCOPE_API_KEY와 Base URL이 필요합니다.'
                : s.language === 'ko'
                  ? '기본 2차 검토는 오프라인 메타데이터 휴리스틱이며, 로컬 GGUF/ONNX 추론은 포함되지 않았습니다.'
                  : 'The default second pass is offline metadata heuristics. Local GGUF/ONNX inference is not compiled in this build.';
      const status: AiStatus = {
        enabled: s.ai_enabled,
        judge_backend: backend,
        judge_model: s.llm_model || null,
        ner_backend: 'none',
        ner_model: null,
        notes: [note],
      };
      return status;
    }

    // ---- release update notification (demo only; never installs anything) ----
    case 'check_for_updates':
      return {
        current_version: '0.9.0',
        latest_version: 'v0.9.0',
        release_url: 'https://github.com/gomin90/piiscan/releases/tag/v0.9.0',
        published_at: null,
        update_available: false,
      } satisfies ReleaseStatus;

    // ---- scan ----
    case 'scan_plan':
      return mockPlan(args?.['options'] as ScanOptions);
    case 'scan_start':
    case 'scan_start_persistent': {
      state.scanStep = 0;
      state.mockRunId = `run-mock-${Date.now()}`;
      return state.mockRunId;
    }
    case 'scan_progress': {
      const runId = String(args?.['runId'] ?? state.mockRunId);
      const step = SCAN_STEPS[Math.min(state.scanStep, SCAN_STEPS.length - 1)];
      state.scanStep += 1;
      return {
        run_id: runId,
        ...step,
        stats: {
          rows_fetched: step.rows_scanned,
          rows_sampled: step.rows_scanned,
          rows_analyzed: step.rows_scanned,
          rows_with_findings: step.rows_scanned,
          findings_count: step.findings_total,
        },
      };
    }
    case 'scan_cancel': {
      state.scanStep = SCAN_STEPS.length; // next poll reports done
      return null;
    }
    case 'scan_result':
      return legacyScan;
    case 'scan_run_summary': {
      const runId = String(args?.['runId'] ?? state.mockRunId);
      if (state.deletedRuns.has(runId)) throw new Error(`unknown persisted run: ${runId}`);
      return mockStoredRun(runId);
    }
    case 'scan_runs_list': {
      const runs = state.deletedRuns.has(state.mockRunId) ? [] : [mockStoredRun(state.mockRunId)];
      return mockPage(runs, Number(args?.['limit'] ?? 50), Number(args?.['offset'] ?? 0));
    }
    case 'scan_run_delete': {
      const runId = String(args?.['runId'] ?? '');
      if (!runId || state.deletedRuns.has(runId)) return false;
      state.deletedRuns.add(runId);
      return true;
    }
    case 'scan_runs_prune':
      return { removed_run_ids: [], removed_bytes: 0, remaining_runs: state.deletedRuns.size ? 0 : 1, remaining_bytes: 0, failed_run_ids: [] };
    case 'scan_table_summaries':
    case 'scan_table_summaries_sorted': {
      const runId = String(args?.['runId'] ?? state.mockRunId);
      const tableId = args?.['tableId'] ? String(args['tableId']) : undefined;
      const sort = args?.['sort'] as ResultSort | undefined;
      const items = filteredTables(runId, undefined, undefined, sort).filter((table) => !tableId || table.table_id === tableId);
      return mockPage(items, Number(args?.['limit'] ?? 50), Number(args?.['offset'] ?? 0));
    }
    case 'scan_table_summaries_filtered': {
      const runId = String(args?.['runId'] ?? state.mockRunId);
      const tableId = args?.['tableId'] ? String(args['tableId']) : undefined;
      const search = args?.['search'] ? String(args['search']) : undefined;
      const status = args?.['status'] ? String(args['status']) : undefined;
      const items = filteredTables(runId, search, status, args?.['sort'] as ResultSort | undefined)
        .filter((table) => !tableId || table.table_id === tableId);
      return mockPage(items, Number(args?.['limit'] ?? 50), Number(args?.['offset'] ?? 0));
    }
    case 'scan_column_summaries':
    case 'scan_column_summaries_sorted': {
      const runId = String(args?.['runId'] ?? state.mockRunId);
      const tableId = String(args?.['tableId'] ?? '');
      const piiType = args?.['piiType'] ? String(args['piiType']) : undefined;
      const search = args?.['search'] ? String(args['search']) : undefined;
      const items = filteredColumns(runId, tableId, piiType, search, args?.['sort'] as ResultSort | undefined);
      return mockPage(items, Number(args?.['limit'] ?? 50), Number(args?.['offset'] ?? 0));
    }
    case 'scan_finding_samples':
    case 'scan_finding_samples_sorted':
    case 'scan_finding_samples_filtered': {
      const runId = String(args?.['runId'] ?? state.mockRunId);
      const tableId = args?.['tableId'] ? String(args['tableId']) : undefined;
      const columnId = args?.['columnId'] ? String(args['columnId']) : undefined;
      const piiType = args?.['piiType'] ? String(args['piiType']) : undefined;
      const search = args?.['search'] ? String(args['search']) : undefined;
      const minConfidence = args?.['minConfidence'] === null || args?.['minConfidence'] === undefined
        ? undefined
        : Number(args['minConfidence']);
      const items = filteredFindings(runId, tableId, columnId, piiType, search, minConfidence, args?.['sort'] as ResultSort | undefined);
      return mockPage(items, Number(args?.['limit'] ?? 50), Number(args?.['offset'] ?? 0));
    }
    case 'scan_error_page':
      return mockPage<ScanErrorRecord>([], Number(args?.['limit'] ?? 50), Number(args?.['offset'] ?? 0));
    case 'scan_table_progress': {
      const runId = String(args?.['runId'] ?? state.mockRunId);
      const items: TableProgressRecord[] = mockTables(runId).map((table) => ({
        scan_id: runId,
        table_id: table.table_id,
        rows_fetched: table.rows_fetched,
        rows_sampled: table.rows_sampled,
        rows_analyzed: table.rows_analyzed,
        last_cursor: null,
        status: table.status,
        updated_at: legacyScan.summary.finished_at ?? legacyScan.summary.started_at,
      }));
      return mockPage(items, Number(args?.['limit'] ?? 50), Number(args?.['offset'] ?? 0));
    }
    case 'choose_export_path':
      // Browser dev cannot create a Tauri file dialog or a real report file.
      return null;
    case 'export_report':
      throw new Error('Report export is unavailable in the browser dev mock.');
    case 'export_cancel':
      return null;
    case 'export_progress':
      return { run_id: String(args?.['runId'] ?? state.mockRunId), format: 'html', status: 'done', records_written: 0, bytes_written: 0, cancelled: false };
    case 'open_html_report':
      throw new Error('Opening reports is unavailable in the browser dev mock.');

    default:
      return null;
  }
}

export function installDevMock(): void {
  const w = window as unknown as { __TAURI_INTERNALS__?: unknown };
  if (w.__TAURI_INTERNALS__) return;

  let cbSeq = 0;
  const callbacks = new Map<number, (...args: unknown[]) => void>();

  w.__TAURI_INTERNALS__ = {
    transformCallback: (cb: (...args: unknown[]) => void, _once?: boolean): number => {
      const id = ++cbSeq;
      callbacks.set(id, cb);
      return id;
    },
    unregisterCallback: (id: number): void => {
      callbacks.delete(id);
    },
    postMessage: (): void => {},
    invoke: async (cmd: string, args?: Args): Promise<unknown> => {
      // small artificial latency so loading/disabled states are observable
      await new Promise((r) => setTimeout(r, 60));
      return invoke(cmd, args);
    },
    metadata: { currentWebviewLabel: 'main', currentWindowLabel: 'main' },
  };
}