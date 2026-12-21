// Global app store: Svelte 5 runes ($state) — no legacy stores.
// Also registers the single global Tauri event listener (model download progress).
import { listen } from '@tauri-apps/api/event';
import { api } from './tauri';
import type {
  ConnectionConfig,
  DownloadProgress,
  Lang,
  ScanOptions,
  ScanProgress,
  ScanResult,
  ScanTarget,
  Settings,
  AiStatus,
} from './types';

export type ActivityView = 'connections' | 'scan' | 'models' | 'settings' | 'results';

export type TabKind = 'columns' | 'scan' | 'models' | 'settings' | 'result';

export interface Tab {
  id: string;
  kind: TabKind;
  title: string;
  // kind-specific payload:
  // columns: { connId: string; schema: string; table: string }
  // result: ScanResult
  payload?: unknown;
}

export type LogLevel = 'info' | 'warn' | 'error' | 'ok';

export interface LogEntry {
  ts: number;
  level: LogLevel;
  message: string;
}

export interface ScanTargetEntry extends ScanTarget {
  columns?: string[];
  pkSuggested?: string;
}

export interface StatusMessage {
  text: string;
  kind: LogLevel;
}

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
  outputOpen = $state(true);
  logs = $state<LogEntry[]>([]);
  statusMessage = $state<StatusMessage | null>(null);
  lang = $state<Lang>('ko');

  // --- Data state ---
  connections = $state<ConnectionConfig[]>([]);
  activeConnectionId = $state<string | null>(null);
  settings = $state<Settings | null>(null);
  aiStatus = $state<AiStatus | null>(null);

  // --- Scan state ---
  scanTargets = $state<ScanTargetEntry[]>([]);
  runId = $state<string | null>(null);
  progress = $state<ScanProgress | null>(null);
  scanResults = $state<ScanResult[]>([]);

  // --- Model download progress, keyed by file name ---
  downloads = $state<Record<string, DownloadProgress>>({});

  private pollTimer: ReturnType<typeof setInterval> | null = null;
  private listenersReady = false;  // ---------- logging / status ----------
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
  }  // ---------- activity bar ----------
  selectActivity(view: ActivityView): void {
    this.activity = view;
    if (view === 'scan') this.openTab({ id: 'tab-scan', kind: 'scan', title: this.tr('scan') });
    else if (view === 'models') this.openTab({ id: 'tab-models', kind: 'models', title: this.tr('models') });
    else if (view === 'settings') this.openTab({ id: 'tab-settings', kind: 'settings', title: this.tr('settings') });
    else if (view === 'results') {
      const latest = this.scanResults[this.scanResults.length - 1];
      this.openTab({
        id: 'tab-results',
        kind: 'result',
        title: this.tr('results'),
        payload: latest ?? null,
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
      already: { ko: '에 이미 추가됨', en: 'already added' },
      no_conn: { ko: '커넥션을 먼저 선택하세요.', en: 'Select a connection first.' },
      no_targets: { ko: '스캔 대상이 없습니다.', en: 'No scan targets.' },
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
  }

  get activeConnection(): ConnectionConfig | null {
    return this.connections.find((c) => c.id === this.activeConnectionId) ?? null;
  }

  async saveConnection(cfg: ConnectionConfig): Promise<boolean> {
    try {
      await api.connectionsSave(cfg);
      this.info(`${this.tr('save')}: ${cfg.name}`);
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
  }  // ---------- scan targets ----------
  addTarget(schema: string, table: string, columns?: string[], pkSuggested?: string): void {
    if (this.scanTargets.some((t) => t.schema === schema && t.table === table)) {
      this.setStatus(`${schema}.${table} ${this.tr('already')}`, 'warn');
      return;
    }
    this.scanTargets = [
      ...this.scanTargets,
      { schema, table, key_column: pkSuggested, columns, pkSuggested },
    ];
    this.info(`+ ${schema}.${table}`);
  }

  removeTarget(schema: string, table: string): void {
    this.scanTargets = this.scanTargets.filter((t) => !(t.schema === schema && t.table === table));
  }

  setTargetKeyColumn(schema: string, table: string, keyColumn: string): void {
    this.scanTargets = this.scanTargets.map((t) =>
      t.schema === schema && t.table === table ? { ...t, key_column: keyColumn || undefined } : t,
    );
  }

  // ---------- scan run ----------
  get scanning(): boolean {
    return this.progress?.state === 'running';
  }

  async startScan(runName?: string): Promise<void> {
    if (this.scanning) return;
    if (!this.activeConnectionId) {
      this.setStatus(this.tr('no_conn'), 'warn');
      return;
    }
    if (this.scanTargets.length === 0) {
      this.setStatus(this.tr('no_targets'), 'warn');
      return;
    }
    const options: ScanOptions = {
      targets: this.scanTargets.map((t) => ({
        schema: t.schema,
        table: t.table,
        ...(t.key_column ? { key_column: t.key_column } : {}),
      })),
      ...(runName ? { run_name: runName } : {}),
    };
    try {
      const runId = await api.scanStart(this.activeConnectionId, options);
      this.runId = runId;
      this.progress = {
        run_id: runId,
        state: 'running',
        phase: 'start',
        total_units: 0,
        done_units: 0,
        rows_scanned: 0,
        hits: 0,
        message: '',
      };
      this.info(`scan_start → ${runId}`);
      this.beginPolling(runId);
    } catch (e) {
      this.error(e, 'scan_start');
    }
  }  private beginPolling(runId: string): void {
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
        if (p.state !== 'running') {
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
    const label = p.state === 'done' ? '✓' : p.state === 'cancelled' ? '⊘' : '✗';
    this.info(`scan ${p.state} ${label} (${p.rows_scanned} rows, ${p.hits} hits)`);
    try {
      const result = await api.scanResult(p.run_id);
      if (result) {
        this.scanResults = [...this.scanResults, result];
        this.openTab({
          id: `tab-result-${p.run_id}`,
          kind: 'result',
          title: `${this.tr('results')} · ${p.run_id.slice(0, 8)}`,
          payload: result,
        });
      }
      this.setStatus(
        `scan ${p.state}: ${p.rows_scanned} rows / ${p.hits} hits`,
        p.state === 'done' ? 'ok' : p.state === 'failed' ? 'error' : 'warn',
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

  async refreshAiStatus(): Promise<void> {
    try {
      this.aiStatus = await api.aiStatus();
    } catch (e) {
      this.error(e, 'ai_status');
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