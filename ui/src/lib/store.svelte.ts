// Global app store: Svelte 5 runes ($state) — no legacy stores.
// Also registers the single global Tauri event listener (model download progress).
import { listen } from '@tauri-apps/api/event';
import { api } from './tauri';
import { t, type Lang } from './i18n';
import type {
  ConnectionConfig,
  DownloadProgress,
  ScanOptions,
  ScanProgress,
  ScanResult,
  PersistentResultRef,
  PlanReport,
  Settings,
  SavedReport,
  ColumnInfo,
  TableInfo,
  TableSummaryRecord,
  ColumnSummaryRecord,
  FindingSampleRecord,
  StoredScanRun,
} from './types';
import { planApprovalFailure } from './scanPlan';
import {
  clampOutputHeight,
  clampPaneSize,
  defaultWorkspace,
  MAX_SAVED_REPORTS,
  MAX_WORKSPACE_TABS,
  parseWorkspace,
  serializeWorkspace,
  WORKSPACE_STORAGE_KEY,
  WORKSPACE_VERSION,
  type WorkspaceSnapshot,
  type WorkspaceTab,
} from './workspace';
import type { ProgressSample } from './workbenchMetrics';

export type ActivityView = 'overview' | 'connections' | 'scan' | 'settings' | 'results' | 'progress' | 'report';

export type TabKind = 'overview' | 'columns' | 'scan' | 'settings' | 'result' | 'progress' | 'report';

export type DetailSelection =
  | { kind: 'table'; connId: string; schema: string; table: string; tableKind: TableInfo['kind']; rowEstimate?: number; comment?: string }
  | { kind: 'column'; connId: string; schema: string; table: string; column: ColumnInfo }
  | { kind: 'finding'; runId: string; finding: FindingSampleRecord }
  | { kind: 'table-summary'; runId: string; table: TableSummaryRecord }
  | { kind: 'column-summary'; runId: string; column: ColumnSummaryRecord };

export interface Tab {
  id: string;
  kind: TabKind;
  title: string;
  // kind-specific payload:
  // columns: { connId: string; schema: string; table: string }
  // result/report: ScanResult | PersistentResultRef | null
  // overview/progress/scan/settings have no payload.
  payload?: unknown;
}

export type LogLevel = 'info' | 'warn' | 'error' | 'ok';

export interface LogEntry {
  ts: number;
  level: LogLevel;
  message: string;
}

export interface StatusMessage {
  text: string;
  kind: LogLevel;
}

/** Canonical scan defaults (docs/spec-ui.md REVISED block). */
export const DEFAULT_SCAN_OPTIONS: ScanOptions = {
  mode: 'full',
  tables: [],
  batch_size: 5000,
  max_rows: 0,
  sample_rate: 1.0,
  ai_review: false,
  include_clean: false,
};

let tabSeq = 0;

function errText(e: unknown): string {
  if (e instanceof Error) return e.message;
  return String(e);
}

class Store {
  // --- UI state ---
  activity = $state<ActivityView>('overview');
  tabs = $state<Tab[]>([]);
  activeTabId = $state<string | null>(null);
  outputOpen = $state(false);
  outputHeight = $state(180);
  leftWidth = $state(260);
  rightWidth = $state(320);
  detailOpen = $state(false);
  detailSelection = $state<DetailSelection | null>(null);
  commandPaletteOpen = $state(false);
  logs = $state<LogEntry[]>([]);
  statusMessage = $state<StatusMessage | null>(null);
  lang = $state<Lang>('ko');
  /** True when running without the Tauri shell (browser dev fallback IPC). */
  devMock = $state(false);

  // --- Data state ---
  connections = $state<ConnectionConfig[]>([]);
  activeConnectionId = $state<string | null>(null);
  settings = $state<Settings | null>(null);
  savedReports = $state<SavedReport[]>([]);

  // --- Scan state: targets are "schema.table" strings checked in the tree ---
  scanTargets = $state<string[]>([]);
  /** Schemas of the active connection (explorer + scan schema targets). */
  schemas = $state<string[]>([]);
  /** Bumped after connection saves so the explorer reloads (password fix etc). */
  schemaRev = $state(0);
  runId = $state<string | null>(null);
  progress = $state<ScanProgress | null>(null);
  scanResults = $state<ScanResult[]>([]);
  persistentRuns = $state<StoredScanRun[]>([]);
  runHistoryOffset = $state(0);
  runHistoryHasMore = $state(false);
  progressSamples = $state<ProgressSample[]>([]);
  scanDraft = $state<ScanOptions>({ ...DEFAULT_SCAN_OPTIONS, tables: [] });
  currentRunOptions = $state<ScanOptions | null>(null);
  currentRunStored = $state<StoredScanRun | null>(null);
  runEstimatedRows = $state<number | null>(null);
  private plannedEstimatedRows: number | null = null;
  private workspaceReady = false;
  private initialized = false;
  /** Metadata-only planner result shown before the explicit start approval. */
  scanPlanReport = $state<PlanReport | null>(null);
  scanPlanPending = $state(false);
  scanPlanError = $state<string | null>(null);
  /** True while the approved scan_start_persistent request is in flight. */
  scanStartPending = $state(false);

  // --- Model download progress, keyed by file name ---
  downloads = $state<Record<string, DownloadProgress>>({});

  private pollTimer: ReturnType<typeof setInterval> | null = null;
  private pollInFlight = false;
  private pollGeneration = 0;
  private currentRunSummaryRequest = 0;
  private listenersReady = false;
  private scanPlanRequest = 0;
  private schemaRequest = 0;
  private runHistoryRequest = 0;
  private plannedConnectionId: string | null = null;
  private plannedOptions: ScanOptions | null = null;

  // ---------- logging / status ----------
  log(level: LogLevel, message: string): void {
    this.logs = [...this.logs, { ts: Date.now(), level, message }];
    if (this.logs.length > 1000) this.logs = this.logs.slice(-1000);
  }

  info(message: string): void {
    this.log('info', message);
  }

  error(e: unknown, context?: string): void {
    const text = context ? `${context}: ${errText(e)}` : errText(e);
    this.log('error', text);
    this.setStatus(text, 'error');
  }

  setStatus(text: string, kind: LogLevel = 'info'): void {
    this.statusMessage = { text, kind };
  }

  clearLogs(): void {
    this.logs = [];
  }

  // ---------- workspace persistence ----------
  private persistWorkspace(): void {
    if (!this.workspaceReady || typeof localStorage === 'undefined') return;
    const snapshot: WorkspaceSnapshot = {
      version: WORKSPACE_VERSION,
      leftWidth: this.leftWidth,
      rightWidth: this.rightWidth,
      detailOpen: this.detailOpen,
      outputOpen: this.outputOpen,
      outputHeight: this.outputHeight,
      activeConnectionId: this.activeConnectionId,
      activeTabId: this.activeTabId,
      tabs: this.tabs.flatMap((tab): WorkspaceTab[] => {
        if (tab.kind === 'result' || tab.kind === 'report') {
          const payload = tab.payload;
          if (!payload || typeof payload !== 'object' || !('runId' in payload)) {
            // Legacy in-memory results are deliberately session-only.
            return [];
          }
          const runId = (payload as { runId?: unknown }).runId;
          if (typeof runId !== 'string' || runId.trim().length === 0) return [];
          return [{ id: tab.id, kind: tab.kind, title: tab.title, payload: { runId } }];
        }
        if (tab.kind === 'columns') {
          const payload = tab.payload;
          if (!payload || typeof payload !== 'object') return [];
          const { connId, schema, table } = payload as Record<string, unknown>;
          if (
            typeof connId !== 'string' || !connId.trim() ||
            typeof schema !== 'string' || !schema.trim() ||
            typeof table !== 'string' || !table.trim()
          ) {
            return [];
          }
          // Rebuild the descriptor instead of persisting arbitrary payload fields.
          return [{ id: tab.id, kind: 'columns', title: tab.title, payload: { connId, schema, table } }];
        }
        return [{ id: tab.id, kind: tab.kind, title: tab.title }];
      }),
      savedReports: this.savedReports,
    };
    try {
      localStorage.setItem(WORKSPACE_STORAGE_KEY, serializeWorkspace(snapshot));
    } catch {
      // Storage can be unavailable in a restricted webview; the workbench still works.
    }
  }

  resizeLeft(delta: number): void {
    this.leftWidth = clampPaneSize(this.leftWidth + delta, this.leftWidth);
    this.persistWorkspace();
  }

  resizeRight(delta: number): void {
    this.rightWidth = clampPaneSize(this.rightWidth - delta, this.rightWidth);
    this.persistWorkspace();
  }

  resizeOutput(delta: number): void {
    this.outputHeight = clampOutputHeight(this.outputHeight - delta, this.outputHeight);
    this.persistWorkspace();
  }

  toggleOutput(): void {
    this.outputOpen = !this.outputOpen;
    this.persistWorkspace();
  }

  openOutput(): void {
    if (this.outputOpen) return;
    this.outputOpen = true;
    this.persistWorkspace();
  }

  requestCommandPalette(): void {
    this.commandPaletteOpen = true;
  }

  selectDetail(selection: DetailSelection): void {
    this.detailSelection = selection;
    this.detailOpen = true;
    this.persistWorkspace();
  }

  closeDetail(): void {
    this.detailOpen = false;
    this.persistWorkspace();
  }

  // ---------- tabs ----------
  private nextTabId(): string {
    let id = `tab-${++tabSeq}`;
    while (this.tabs.some((tab) => tab.id === id)) id = `tab-${++tabSeq}`;
    return id;
  }

  openTab(tab: Omit<Tab, 'id'> & { id?: string }): string {
    const id = tab.id ?? this.nextTabId();
    const actMap: Partial<Record<TabKind, ActivityView>> = {
      overview: 'overview',
      scan: 'scan',
      settings: 'settings',
      result: 'results',
      progress: 'progress',
      report: 'report',
    };
    const act = actMap[tab.kind];
    if (act) this.activity = act;
    const existing = this.tabs.find((t) => t.id === id);
    if (existing) {
      existing.kind = tab.kind;
      existing.title = tab.title;
      existing.payload = tab.payload;
      this.activeTabId = id;
    } else {
      // Keep the tab strip and persisted workspace bounded during long sessions.
      this.tabs = [...this.tabs, { ...tab, id }].slice(-MAX_WORKSPACE_TABS);
      this.activeTabId = id;
    }
    this.persistWorkspace();
    return id;
  }

  closeTab(id: string): void {
    const idx = this.tabs.findIndex((t) => t.id === id);
    if (idx === -1) return;
    const next = this.tabs.filter((t) => t.id !== id);
    this.tabs = next;
    if (this.activeTabId === id) {
      this.activeTabId = next.length > 0 ? next[Math.min(idx, next.length - 1)].id : null;
    }
    this.persistWorkspace();
  }

  selectTab(id: string): void {
    if (!this.tabs.some((tab) => tab.id === id)) return;
    this.activeTabId = id;
    const tab = this.tabs.find((item) => item.id === id);
    if (tab) this.activity = tab.kind === 'result' ? 'results' : tab.kind === 'columns' ? 'connections' : tab.kind;
    this.persistWorkspace();
  }

  get activeTab(): Tab | null {
    return this.tabs.find((t) => t.id === this.activeTabId) ?? null;
  }

  // ---------- activity bar / workbench destinations ----------
  selectActivity(view: ActivityView): void {
    this.activity = view;
    if (view === 'overview') this.openTab({ id: 'tab-overview', kind: 'overview', title: this.tr('overview') });
    else if (view === 'scan') this.openTab({ id: 'tab-scan', kind: 'scan', title: this.tr('scan_configuration') });
    else if (view === 'progress') this.openTab({ id: 'tab-progress', kind: 'progress', title: this.tr('scan_progress') });
    else if (view === 'report') this.openReport();
    else if (view === 'settings') this.openTab({ id: 'tab-settings', kind: 'settings', title: this.tr('settings') });
    else if (view === 'connections') {
      // Connection management remains available in the explorer; keep that
      // destination highlighted while showing the workspace overview.
      this.openTab({ id: 'tab-overview', kind: 'overview', title: this.tr('overview') });
      this.activity = 'connections';
    } else if (view === 'results') {
      this.openResults();
    }
  }

  openResults(): void {
    const resultTabs = this.tabs.filter((tab) => tab.kind === 'result');
    const latestTab = resultTabs[resultTabs.length - 1];
    if (latestTab) {
      this.openTab({ id: latestTab.id, kind: 'result', title: latestTab.title, payload: latestTab.payload });
      return;
    }
    const persistent = this.persistentRuns[this.persistentRuns.length - 1];
    const latest = this.scanResults[this.scanResults.length - 1];
    this.openTab({
      id: persistent ? `tab-result-${persistent.summary.run_id}` : 'tab-results',
      kind: 'result',
      title: this.tr('scan_results'),
      payload: persistent ? { runId: persistent.summary.run_id } : latest ?? null,
    });
  }

  openRun(runId: string): void {
    const stored = this.persistentRuns.find((run) => run.summary.run_id === runId);
    this.openTab({
      id: `tab-result-${runId}`,
      kind: 'result',
      title: `${this.tr('scan_results')} · ${stored?.summary.connection_label ?? runId}`,
      payload: { runId },
    });
  }

  openReportForRun(runId: string): void {
    this.openTab({ id: `tab-report-${runId}`, kind: 'report', title: `${this.tr('report')} · ${runId}`, payload: { runId } });
  }

  openReport(): void {
    const active = this.activeTab;
    const activePayload = active?.payload;
    const activeRunId =
      activePayload && typeof activePayload === 'object' && 'runId' in activePayload
        ? (activePayload as { runId?: unknown }).runId
        : activePayload && typeof activePayload === 'object' && 'summary' in activePayload
          ? (activePayload as { summary?: { run_id?: unknown } }).summary?.run_id
          : undefined;
    const runId =
      (typeof activeRunId === 'string' ? activeRunId : undefined) ??
      this.runId ??
      this.persistentRuns[this.persistentRuns.length - 1]?.summary.run_id ??
      this.scanResults[this.scanResults.length - 1]?.summary.run_id;
    if (runId) this.openReportForRun(runId);
    else this.setStatus(this.tr('no_results'), 'warn');
  }

  openExport(): void {
    this.openReport();
  }

  async runFromToolbar(): Promise<void> {
    this.selectActivity('scan');
    if (this.scanning || this.scanStartPending || this.scanPlanPending) return;
    if (this.canStartScan(this.scanDraft)) {
      // This is the second, explicit approval step after a valid preview.
      await this.startScan(this.scanDraft);
    } else {
      // A toolbar Run never bypasses planning: the first invocation previews.
      await this.previewScan(this.scanDraft);
    }
  }

  private tr(key: string): string {
    // kept in sync with i18n.ts labels used for dynamic strings
    const map: Record<string, Record<Lang, string>> = {
      scan: { ko: '스캔', en: 'Scan' },
      models: { ko: '모델', en: 'Models' },
      settings: { ko: '설정', en: 'Settings' },
      results: { ko: '결과', en: 'Results' },
      overview: { ko: '개요', en: 'Overview' },
      scan_configuration: { ko: '스캔 구성', en: 'Scan Configuration' },
      scan_progress: { ko: '스캔 진행', en: 'Scan Progress' },
      scan_results: { ko: '스캔 결과', en: 'Scan Results' },
      report: { ko: '보고서', en: 'Report' },
      save: { ko: '저장됨', en: 'Saved' },
      removed: { ko: '삭제됨', en: 'Removed' },
      no_conn: { ko: '커넥션을 먼저 선택하세요.', en: 'Select a connection first.' },
      no_results: { ko: '아직 스캔 결과가 없습니다.', en: 'No scan results yet.' },
      all_tables: { ko: '전체 테이블', en: 'all tables' },
    };
    return map[key]?.[this.lang] ?? key;
  }  // ---------- connections ----------
  async refreshConnections(): Promise<void> {
    try {
      this.connections = await api.connectionsList();
      let nextActiveId = this.activeConnectionId;
      if (this.connections.length > 0 && !nextActiveId) {
        nextActiveId = this.connections[0].id ?? null;
      }
      if (
        nextActiveId &&
        !this.connections.some((c) => c.id === nextActiveId)
      ) {
        nextActiveId = this.connections[0]?.id ?? null;
      }
      const previousActiveId = this.activeConnectionId;
      this.setActiveConnection(nextActiveId);
      if (previousActiveId !== nextActiveId) this.persistWorkspace();
    } catch (e) {
      this.error(e, 'connections_list');
    }
  }

  private setActiveConnection(id: string | null): void {
    if (this.activeConnectionId === id) return;
    this.activeConnectionId = id;
    this.schemas = [];
    // Targets are connection-scoped. Carrying them over can approve a scan
    // against identically named tables on a different database.
    this.scanTargets = [];
    this.scanDraft = { ...this.scanDraft, tables: [] };
    this.clearScanPlan();
  }

  selectConnection(id: string | null): void {
    this.setActiveConnection(id);
    this.schemas = [];
    this.clearScanPlan();
    if (id) void this.loadSchemas(id);
    this.persistWorkspace();
  }

  /** Load schema list for a connection; returns an error message on failure. */
  async loadSchemas(connId: string): Promise<string | null> {
    const request = ++this.schemaRequest;
    try {
      const schemas = await api.explorerSchemas(connId);
      if (request !== this.schemaRequest || this.activeConnectionId !== connId) return null;
      this.schemas = schemas;
      return null;
    } catch (e) {
      if (request !== this.schemaRequest || this.activeConnectionId !== connId) return null;
      this.schemas = [];
      this.error(e, 'explorer_schemas');
      return e instanceof Error ? e.message : String(e);
    }
  }

  get activeConnection(): ConnectionConfig | null {
    return this.connections.find((c) => c.id === this.activeConnectionId) ?? null;
  }

  async saveConnection(cfg: ConnectionConfig): Promise<boolean> {
    try {
      await api.connectionsSave(cfg);
      this.info(`${this.tr('save')}: ${cfg.name}`);
      this.schemaRev++;
      await this.refreshConnections();
      return true;
    } catch (e) {
      // never log the config itself (it may contain a password)
      this.error(e, 'connections_save');
      return false;
    }
  }

  async removeConnection(id: string): Promise<boolean> {
    try {
      const ok = await api.connectionsRemove(id);
      this.info(`${this.tr('removed')}: ${id} → ${ok}`);
      await this.refreshConnections();
      return ok;
    } catch (e) {
      this.error(e, 'connections_remove');
      return false;
    }
  }

  // ---------- scan targets ("schema.table" strings) ----------
  toggleScanTarget(fullName: string): void {
    if (this.scanTargets.includes(fullName)) {
      this.scanTargets = this.scanTargets.filter((t) => t !== fullName);
    } else {
      this.scanTargets = [...this.scanTargets, fullName];
    }
    this.scanDraft = { ...this.scanDraft, tables: [...this.scanTargets] };
    this.clearScanPlan();
  }

  removeScanTarget(fullName: string): void {
    this.scanTargets = this.scanTargets.filter((t) => t !== fullName);
    this.scanDraft = { ...this.scanDraft, tables: [...this.scanTargets] };
    this.clearScanPlan();
  }

  clearScanTargets(): void {
    this.scanTargets = [];
    this.scanDraft = { ...this.scanDraft, tables: [] };
    this.clearScanPlan();
  }

  // ---------- scan run ----------
  get scanning(): boolean {
    const s = this.progress?.status;
    return s === 'running' || s === 'pending';
  }

  private scanOptions(partial: Partial<ScanOptions> = {}): ScanOptions {
    return {
      ...this.scanDraft,
      ...partial,
      // targets always come from the tree checkboxes (empty = all tables)
      tables: [...this.scanTargets],
    };
  }

  private clearScanPlan(): void {
    this.scanPlanRequest++;
    this.scanPlanReport = null;
    this.scanPlanPending = false;
    this.scanPlanError = null;
    this.plannedConnectionId = null;
    this.plannedOptions = null;
    this.plannedEstimatedRows = null;
  }

  /** True only for the exact connection/options that received a valid preview. */
  canStartScan(partial: Partial<ScanOptions> = {}): boolean {
    if (
      this.scanning ||
      this.scanStartPending ||
      this.scanPlanPending ||
      this.scanPlanError ||
      !this.activeConnectionId
    ) {
      return false;
    }
    const options = this.scanOptions(partial);
    return (
      planApprovalFailure(
        this.scanPlanReport,
        this.activeConnectionId,
        options,
        this.plannedConnectionId,
        this.plannedOptions,
      ) === null
    );
  }

  /** Fetch a metadata-only plan; this method never starts a scan. */
  async previewScan(partial: Partial<ScanOptions> = {}): Promise<boolean> {
    if (this.scanning || this.scanStartPending) return false;
    const connId = this.activeConnectionId;
    if (!connId) {
      this.setStatus(this.tr('no_conn'), 'warn');
      return false;
    }
    const options = this.scanOptions(partial);
    const request = ++this.scanPlanRequest;
    this.scanPlanReport = null;
    this.scanPlanPending = true;
    this.scanPlanError = null;
    this.plannedConnectionId = null;
    this.plannedOptions = null;
    try {
      const report = await api.scanPlan(connId, options);
      if (request !== this.scanPlanRequest) return false;
      this.scanPlanReport = report;
      this.plannedConnectionId = connId;
      this.plannedOptions = { ...options, tables: [...options.tables] };
      this.plannedEstimatedRows = report.plans.length > 0 && report.plans.every((plan) => plan.estimated_rows !== null)
        ? report.plans.reduce((total, plan) => total + (plan.estimated_rows ?? 0), 0)
        : null;
      const failure = planApprovalFailure(
        report,
        connId,
        options,
        this.plannedConnectionId,
        this.plannedOptions,
      );
      if (failure) {
        this.scanPlanError =
          failure === 'empty'
            ? this.tr('plan_empty')
            : report && report.errors.length > 0
              ? report.errors.join(' · ')
              : this.tr('plan_failed');
        this.setStatus(this.tr('plan_failed'), 'error');
        return false;
      }
      this.info(`scan_plan → ${report.plans.length} ${t(this.lang, 'tables')} (metadata only)`);
      return true;
    } catch (e) {
      if (request === this.scanPlanRequest) {
        this.scanPlanError = errText(e);
        this.error(e, 'scan_plan');
      }
      return false;
    } finally {
      if (request === this.scanPlanRequest) this.scanPlanPending = false;
    }
  }

  /**
   * The button that calls this method is the explicit user approval. Re-check
   * the preview here as well, so changed options or a failed preview cannot
   * reach scan_start_persistent.
   */
  async startScan(partial: Partial<ScanOptions> = {}): Promise<void> {
    if (this.scanning || this.scanStartPending || this.scanPlanPending) return;
    const connId = this.activeConnectionId;
    if (!connId) {
      this.setStatus(this.tr('no_conn'), 'warn');
      return;
    }
    const options = this.scanOptions(partial);
    const failure = planApprovalFailure(
      this.scanPlanReport,
      connId,
      options,
      this.plannedConnectionId,
      this.plannedOptions,
    );
    if (failure || this.scanPlanError) {
      const key =
        failure === 'stale'
          ? 'plan_stale'
          : failure === 'missing'
            ? 'plan_approval_required'
            : 'plan_failed';
      this.setStatus(this.tr(key), failure === 'stale' ? 'warn' : 'error');
      return;
    }
    this.scanStartPending = true;
    try {
      const runId = await api.scanStart(connId, options);
      const estimatedRows = this.plannedEstimatedRows;
      this.clearScanPlan();
      this.currentRunSummaryRequest++;
      this.runId = runId;
      this.currentRunOptions = { ...options, tables: [...options.tables] };
      this.currentRunStored = null;
      this.runEstimatedRows = estimatedRows;
      this.progressSamples = [];
      this.progress = {
        run_id: runId,
        status: 'pending',
        current_table: null,
        tables_total: 0,
        tables_done: 0,
        rows_scanned: 0,
        findings_total: 0,
        rows_in_table: 0,
        message: '',
      };
      const scope =
        options.tables.length === 0
          ? this.tr('all_tables')
          : `${options.tables.length} ${t(this.lang, 'tables')}`;
      this.info(`scan_start_persistent → ${runId} (${scope})`);
      this.beginPolling(runId);
    } catch (e) {
      this.error(e, 'scan_start');
    } finally {
      this.scanStartPending = false;
    }
  }

  private recordProgress(p: ScanProgress): void {
    this.progress = p;
    const sample: ProgressSample = {
      at: Date.now(),
      rowsAnalyzed: p.stats?.rows_analyzed ?? p.rows_scanned,
    };
    this.progressSamples = [...this.progressSamples, sample].slice(-120);
  }

  private beginPolling(runId: string): void {
    this.stopPolling();
    const generation = ++this.pollGeneration;
    this.pollInFlight = false;
    let lastMessage = '';
    const poll = async (): Promise<void> => {
      if (generation !== this.pollGeneration || this.pollInFlight) return;
      this.pollInFlight = true;
      try {
        const p = await api.scanProgress(runId);
        if (generation !== this.pollGeneration || this.runId !== runId) return;
        this.recordProgress(p);
        if (p.message && p.message !== lastMessage) {
          lastMessage = p.message;
          // Progress messages are status text, never connection credentials or
          // raw result records. The output panel also exposes persisted errors.
          this.info(p.message);
        }
        if (p.status !== 'running' && p.status !== 'pending') {
          this.stopPolling();
          void this.finishScan(p);
        }
      } catch (e) {
        if (generation === this.pollGeneration && this.runId === runId) {
          this.stopPolling();
          this.error(e, 'scan_progress');
        }
      } finally {
        if (generation === this.pollGeneration) this.pollInFlight = false;
      }
    };
    void poll();
    this.pollTimer = setInterval(() => void poll(), 500);
  }

  private stopPolling(): void {
    this.pollGeneration++;
    this.pollInFlight = false;
    if (this.pollTimer !== null) {
      clearInterval(this.pollTimer);
      this.pollTimer = null;
    }
  }

  private async finishScan(p: ScanProgress): Promise<void> {
    if (this.runId !== p.run_id) return;
    const label = p.status === 'done' ? '✓' : p.status === 'cancelled' ? '⊘' : '✗';
    this.info(`scan ${p.status} ${label} (${p.rows_scanned} rows, ${p.findings_total} findings)`);
    try {
      let persistentError: unknown = null;
      const stored = await api.scanRunSummary(p.run_id).catch((e) => {
        persistentError = e;
        return null;
      });
      if (this.runId !== p.run_id) return;
      if (stored) {
        const ref: PersistentResultRef = { runId: p.run_id };
        this.currentRunSummaryRequest++;
        this.currentRunStored = stored;
        this.persistentRuns = [
          ...this.persistentRuns.filter((run) => run.summary.run_id !== p.run_id),
          stored,
        ].slice(-50);
        const conn = stored.summary.connection_label || this.activeConnection?.name || '';
        const time = new Date().toLocaleTimeString(this.lang === 'ko' ? 'ko-KR' : 'en-US', {
          hour: '2-digit',
          minute: '2-digit',
        });
        this.openTab({
          id: `tab-result-${p.run_id}`,
          kind: 'result',
          title: `${this.tr('results')} · ${conn} ${time}`.trim(),
          payload: ref,
        });
      } else {
        // Compatibility fallback for older IPC clients and the browser mock.
        const result = await api.scanResult(p.run_id);
        if (this.runId !== p.run_id) return;
        if (!result) {
          throw persistentError ?? new Error(`no result available for ${p.run_id}`);
        }
        this.scanResults = [...this.scanResults, result].slice(-50);
        const conn = result.summary.connection_label || this.activeConnection?.name || '';
        const time = new Date().toLocaleTimeString(this.lang === 'ko' ? 'ko-KR' : 'en-US', {
          hour: '2-digit',
          minute: '2-digit',
        });
        this.openTab({
          id: `tab-result-${p.run_id}`,
          kind: 'result',
          title: `${this.tr('results')} · ${conn} ${time}`.trim(),
          payload: result,
        });
      }
      const kind: LogLevel =
        p.status === 'done' ? 'ok' : p.status === 'failed' ? 'error' : 'warn';
      this.setStatus(
        `${t(this.lang, 'scan')} ${p.status === 'done' ? t(this.lang, 'test_ok') : p.status}: ${p.rows_scanned} ${t(this.lang, 'rows')} / ${p.findings_total} ${t(this.lang, 'findings')}`,
        kind,
      );
    } catch (e) {
      if (this.runId === p.run_id) this.error(e, 'scan_result');
    }
  }

  async cancelScan(): Promise<void> {
    if (!this.runId) return;
    try {
      await api.scanCancel(this.runId);
      this.info('scan_cancel requested');
    } catch (e) {
      this.error(e, 'scan_cancel');
    }
  }

  // ---------- persistent history / reports ----------
  async refreshRunHistory(offset = 0): Promise<void> {
    const request = ++this.runHistoryRequest;
    try {
      const page = await api.scanRunsList(50, offset);
      if (request !== this.runHistoryRequest) return;
      this.persistentRuns = page.items;
      this.runHistoryOffset = offset;
      this.runHistoryHasMore = page.has_more;
    } catch (e) {
      if (request === this.runHistoryRequest) this.error(e, 'scan_runs_list');
    }
  }

  async deleteRun(runId: string): Promise<boolean> {
    try {
      const removed = await api.scanRunDelete(runId);
      if (!removed) {
        this.setStatus(this.tr('no_results'), 'warn');
        return false;
      }
      this.persistentRuns = this.persistentRuns.filter((run) => run.summary.run_id !== runId);
      this.scanResults = this.scanResults.filter((result) => result.summary.run_id !== runId);
      this.savedReports = this.savedReports.filter((report) => report.runId !== runId);
      for (const tab of [...this.tabs]) {
        const payload = tab.payload;
        const payloadRunId =
          payload && typeof payload === 'object' && 'runId' in payload
            ? (payload as { runId?: unknown }).runId
            : payload && typeof payload === 'object' && 'summary' in payload
              ? (payload as { summary?: { run_id?: unknown } }).summary?.run_id
              : undefined;
        if (payloadRunId === runId) this.closeTab(tab.id);
      }
      if (this.runId === runId) {
        this.stopPolling();
        this.runId = null;
        this.progress = null;
        this.currentRunStored = null;
      }
      if (this.detailSelection && 'runId' in this.detailSelection && this.detailSelection.runId === runId) {
        this.detailSelection = null;
      }
      this.persistWorkspace();
      this.info(`${t(this.lang, 'run_deleted')}: ${runId}`);
      await this.refreshRunHistory(this.runHistoryOffset);
      return true;
    } catch (e) {
      this.error(e, 'scan_run_delete');
      return false;
    }
  }

  async refreshCurrentRunSummary(): Promise<void> {
    const runId = this.runId;
    if (!runId) return;
    const request = ++this.currentRunSummaryRequest;
    try {
      const stored = await api.scanRunSummary(runId);
      if (request !== this.currentRunSummaryRequest || this.runId !== runId) return;
      this.currentRunStored = stored;
      this.info(`persisted summary refreshed: ${runId}`);
    } catch (e) {
      if (request === this.currentRunSummaryRequest && this.runId === runId) {
        this.error(e, 'scan_run_summary');
      }
    }
  }

  recordSavedReport(report: SavedReport): void {
    const next = this.savedReports.filter((item) => !(
      item.runId === report.runId && item.format === report.format && item.path === report.path
    ));
    this.savedReports = [...next, report].slice(-MAX_SAVED_REPORTS);
    this.persistWorkspace();
  }

  removeSavedReport(report: SavedReport): void {
    this.savedReports = this.savedReports.filter((item) => !(
      item.runId === report.runId && item.format === report.format && item.path === report.path && item.timestamp === report.timestamp
    ));
    this.persistWorkspace();
  }

  // ---------- settings / AI ----------
  async refreshSettings(): Promise<void> {
    try {
      this.settings = await api.settingsGet();
      this.lang = this.settings.language === 'en' ? 'en' : 'ko';
    } catch (e) {
      this.error(e, 'settings_get');
    }
  }

  async saveSettings(settings: Settings): Promise<boolean> {
    try {
      await api.settingsSave(settings);
      this.settings = settings;
      this.lang = settings.language === 'en' ? 'en' : 'ko';
      this.setStatus(this.tr('save'), 'ok');
      return true;
    } catch (e) {
      this.error(e, 'settings_save');
      return false;
    }
  }

  // ---------- init ----------
  async init(): Promise<void> {
    if (this.initialized) return;
    this.initialized = true;
    this.listenersReady = true;

    let saved = defaultWorkspace();
    try {
      const raw = typeof localStorage === 'undefined' ? null : localStorage.getItem(WORKSPACE_STORAGE_KEY);
      if (raw) saved = parseWorkspace(raw);
    } catch {
      saved = defaultWorkspace();
    }
    this.leftWidth = saved.leftWidth;
    this.rightWidth = saved.rightWidth;
    this.outputOpen = saved.outputOpen;
    this.outputHeight = saved.outputHeight;
    this.activeConnectionId = saved.activeConnectionId;
    this.savedReports = saved.savedReports ?? [];
    this.tabs = saved.tabs.map((tab) => ({ ...tab })) as Tab[];
    this.activeTabId = saved.activeTabId;
    // Restore only the safe panel-open flag. Detail records themselves remain
    // session-only; the restored panel shows a selection prompt instead.
    this.detailOpen = saved.detailOpen;
    this.detailSelection = null;
    if (this.tabs.length === 0) {
      this.tabs = [
        { id: 'tab-overview', kind: 'overview', title: this.tr('overview') },
        { id: 'tab-scan', kind: 'scan', title: this.tr('scan_configuration') },
        { id: 'tab-progress', kind: 'progress', title: this.tr('scan_progress') },
        { id: 'tab-report', kind: 'report', title: this.tr('report') },
      ];
      this.activeTabId = 'tab-overview';
    } else if (!this.activeTabId) {
      this.activeTabId = this.tabs[0].id;
    }
    this.workspaceReady = true;

    // Single global listener for model download progress.
    listen<DownloadProgress>('piiscan://model-download', (ev) => {
      const p = ev.payload;
      this.downloads = { ...this.downloads, [p.file]: p };
      if (p.total > 0 && p.downloaded >= p.total) {
        setTimeout(() => {
          const next = { ...this.downloads };
          delete next[p.file];
          this.downloads = next;
        }, 1500);
      }
    }).catch(() => {
      // Running outside Tauri (plain browser dev): ignore.
    });
    await this.refreshSettings();
    if (this.settings) {
      this.scanDraft = {
        ...this.scanDraft,
        batch_size: this.settings.scan_batch_size,
        max_rows: this.settings.scan_max_rows,
        sample_rate: this.settings.scan_sample_rate,
        tables: [...this.scanTargets],
      };
    }
    await this.refreshConnections();
    await this.refreshRunHistory(0);
    this.persistWorkspace();
    this.info('piiscan UI ready');
  }
}

export const store = new Store();