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
} from './types';
import { planApprovalFailure } from './scanPlan';

export type ActivityView = 'connections' | 'scan' | 'settings' | 'results';

export type TabKind = 'columns' | 'scan' | 'settings' | 'result';

export interface Tab {
  id: string;
  kind: TabKind;
  title: string;
  // kind-specific payload:
  // columns: { connId: string; schema: string; table: string }
  // result: ScanResult | PersistentResultRef | null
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
  activity = $state<ActivityView>('connections');
  tabs = $state<Tab[]>([]);
  activeTabId = $state<string | null>(null);
  outputOpen = $state(false); // collapsed by default (UX review: reclaim vertical space)
  logs = $state<LogEntry[]>([]);
  statusMessage = $state<StatusMessage | null>(null);
  lang = $state<Lang>('ko');
  /** True when running without the Tauri shell (browser dev fallback IPC). */
  devMock = $state(false);

  // --- Data state ---
  connections = $state<ConnectionConfig[]>([]);
  activeConnectionId = $state<string | null>(null);
  settings = $state<Settings | null>(null);

  // --- Scan state: targets are "schema.table" strings checked in the tree ---
  scanTargets = $state<string[]>([]);
  /** Schemas of the active connection (explorer + scan schema targets). */
  schemas = $state<string[]>([]);
  /** Bumped after connection saves so the explorer reloads (password fix etc). */
  schemaRev = $state(0);
  runId = $state<string | null>(null);
  progress = $state<ScanProgress | null>(null);
  scanResults = $state<ScanResult[]>([]);
  persistentRuns = $state<PersistentResultRef[]>([]);
  /** Metadata-only planner result shown before the explicit start approval. */
  scanPlanReport = $state<PlanReport | null>(null);
  scanPlanPending = $state(false);
  scanPlanError = $state<string | null>(null);
  /** True while the approved scan_start_persistent request is in flight. */
  scanStartPending = $state(false);

  // --- Model download progress, keyed by file name ---
  downloads = $state<Record<string, DownloadProgress>>({});

  private pollTimer: ReturnType<typeof setInterval> | null = null;
  private listenersReady = false;
  private scanPlanRequest = 0;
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

  // ---------- tabs ----------
  openTab(tab: Omit<Tab, 'id'> & { id?: string }): string {
    const id = tab.id ?? `tab-${++tabSeq}`;
    // keep the activity bar in sync with the opened/focused tab (UX review P1)
    const actMap: Partial<Record<TabKind, ActivityView>> = {
      scan: 'scan',
      settings: 'settings',
      result: 'results',
    };
    const act = actMap[tab.kind];
    if (act) this.activity = act;
    const existing = this.tabs.find((t) => t.id === id);
    if (existing) {
      existing.title = tab.title;
      existing.payload = tab.payload;
      this.activeTabId = id;
      return id;
    }
    this.tabs = [...this.tabs, { ...tab, id }];
    this.activeTabId = id;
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
  }

  selectTab(id: string): void {
    this.activeTabId = id;
  }

  get activeTab(): Tab | null {
    return this.tabs.find((t) => t.id === this.activeTabId) ?? null;
  }

  // ---------- activity bar ----------
  selectActivity(view: ActivityView): void {
    this.activity = view;
    if (view === 'scan') this.openTab({ id: 'tab-scan', kind: 'scan', title: this.tr('scan') });
    else if (view === 'settings') this.openTab({ id: 'tab-settings', kind: 'settings', title: this.tr('settings') });
    else if (view === 'results') {
      const resultTabs = this.tabs.filter((tab) => tab.kind === 'result');
      const latestTab = resultTabs[resultTabs.length - 1];
      if (latestTab) {
        this.openTab({
          id: latestTab.id,
          kind: 'result',
          title: latestTab.title,
          payload: latestTab.payload,
        });
        return;
      }
      const persistent = this.persistentRuns[this.persistentRuns.length - 1];
      const latest = this.scanResults[this.scanResults.length - 1];
      this.openTab({
        id: 'tab-results',
        kind: 'result',
        title: this.tr('results'),
        payload: persistent ?? latest ?? null,
      });
    }
  }

  private tr(key: string): string {
    // kept in sync with i18n.ts labels used for dynamic strings
    const map: Record<string, Record<Lang, string>> = {
      scan: { ko: '스캔', en: 'Scan' },
      models: { ko: '모델', en: 'Models' },
      settings: { ko: '설정', en: 'Settings' },
      results: { ko: '결과', en: 'Results' },
      save: { ko: '저장됨', en: 'Saved' },
      removed: { ko: '삭제됨', en: 'Removed' },
      no_conn: { ko: '커넥션을 먼저 선택하세요.', en: 'Select a connection first.' },
      all_tables: { ko: '전체 테이블', en: 'all tables' },
    };
    return map[key]?.[this.lang] ?? key;
  }  // ---------- connections ----------
  async refreshConnections(): Promise<void> {
    try {
      this.connections = await api.connectionsList();
      if (this.connections.length > 0 && !this.activeConnectionId) {
        this.activeConnectionId = this.connections[0].id ?? null;
      }
      if (
        this.activeConnectionId &&
        !this.connections.some((c) => c.id === this.activeConnectionId)
      ) {
        this.activeConnectionId = this.connections[0]?.id ?? null;
      }
    } catch (e) {
      this.error(e, 'connections_list');
    }
  }

  selectConnection(id: string | null): void {
    this.activeConnectionId = id;
    this.schemas = [];
    if (id) void this.loadSchemas(id);
  }

  /** Load schema list for a connection; returns an error message on failure. */
  async loadSchemas(connId: string): Promise<string | null> {
    try {
      this.schemas = await api.explorerSchemas(connId);
      return null;
    } catch (e) {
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
  }

  removeScanTarget(fullName: string): void {
    this.scanTargets = this.scanTargets.filter((t) => t !== fullName);
  }

  clearScanTargets(): void {
    this.scanTargets = [];
  }

  // ---------- scan run ----------
  get scanning(): boolean {
    const s = this.progress?.status;
    return s === 'running' || s === 'pending';
  }

  private scanOptions(partial: Partial<ScanOptions>): ScanOptions {
    return {
      ...DEFAULT_SCAN_OPTIONS,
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
      this.clearScanPlan();
      this.runId = runId;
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

  private beginPolling(runId: string): void {
    this.stopPolling();
    let lastMessage = '';
    this.pollTimer = setInterval(async () => {
      try {
        const p = await api.scanProgress(runId);
        this.progress = p;
        if (p.message && p.message !== lastMessage) {
          lastMessage = p.message;
          this.info(p.message);
        }
        if (p.status !== 'running' && p.status !== 'pending') {
          this.stopPolling();
          void this.finishScan(p);
        }
      } catch (e) {
        this.stopPolling();
        this.error(e, 'scan_progress');
      }
    }, 500);
  }

  private stopPolling(): void {
    if (this.pollTimer !== null) {
      clearInterval(this.pollTimer);
      this.pollTimer = null;
    }
  }

  private async finishScan(p: ScanProgress): Promise<void> {
    const label = p.status === 'done' ? '✓' : p.status === 'cancelled' ? '⊘' : '✗';
    this.info(`scan ${p.status} ${label} (${p.rows_scanned} rows, ${p.findings_total} findings)`);
    try {
      let persistentError: unknown = null;
      const stored = await api.scanRunSummary(p.run_id).catch((e) => {
        persistentError = e;
        return null;
      });
      if (stored) {
        const ref: PersistentResultRef = { runId: p.run_id };
        this.persistentRuns = [
          ...this.persistentRuns.filter((run) => run.runId !== p.run_id),
          ref,
        ];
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
        if (!result) {
          throw persistentError ?? new Error(`no result available for ${p.run_id}`);
        }
        this.scanResults = [...this.scanResults, result];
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
      this.error(e, 'scan_result');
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
  }  // ---------- settings / AI ----------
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
    if (this.listenersReady) return;
    this.listenersReady = true;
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
    await this.refreshConnections();
    this.info('piiscan UI ready');
  }
}

export const store = new Store();