export const WORKSPACE_STORAGE_KEY = 'piiscan.workspace.v1';
export const WORKSPACE_VERSION = 1;

export const MIN_PANE_SIZE = 160;
export const MAX_PANE_SIZE = 1200;
export const MIN_OUTPUT_HEIGHT = 120;
export const MAX_OUTPUT_HEIGHT = 600;
export const MAX_WORKSPACE_TABS = 100;
export const MAX_SAVED_REPORTS = 100;

/** These kinds intentionally match the store's TabKind without importing it. */
export type WorkspaceTabKind =
  | 'overview'
  | 'scan'
  | 'settings'
  | 'columns'
  | 'result'
  | 'progress'
  | 'report';

export interface ColumnTabPayload {
  connId: string;
  schema: string;
  table: string;
}

/** Only a persistent run reference is persisted, never a ScanResult. */
export interface PersistentResultTabPayload {
  runId: string;
}

export type SavedReportFormat = 'html' | 'csv' | 'csv_masked' | 'jsonl';

/** Workspace-local export metadata; no report or record values are persisted. */
export interface SavedReport {
  runId: string;
  format: SavedReportFormat;
  path: string;
  timestamp: string;
}

export type WorkspaceTab =
  | {
      id: string;
      kind: 'overview' | 'scan' | 'settings' | 'progress';
      title: string;
      payload?: undefined;
    }
  | { id: string; kind: 'columns'; title: string; payload: ColumnTabPayload }
  | { id: string; kind: 'result' | 'report'; title: string; payload: PersistentResultTabPayload };

export interface WorkspaceSnapshot {
  version: number;
  leftWidth: number;
  rightWidth: number;
  detailOpen: boolean;
  outputOpen: boolean;
  outputHeight: number;
  activeConnectionId: string | null;
  activeTabId: string | null;
  tabs: WorkspaceTab[];
  savedReports: SavedReport[];
}

export const DEFAULT_WORKSPACE: WorkspaceSnapshot = {
  version: WORKSPACE_VERSION,
  leftWidth: 260,
  rightWidth: 320,
  detailOpen: false,
  outputOpen: false,
  outputHeight: 180,
  activeConnectionId: null,
  activeTabId: null,
  tabs: [],
  savedReports: [],
};

export function defaultWorkspace(): WorkspaceSnapshot {
  return { ...DEFAULT_WORKSPACE, tabs: [], savedReports: [] };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function nonEmptyString(value: unknown): string | null {
  return typeof value === 'string' && value.trim().length > 0 ? value : null;
}

function nullableId(value: unknown): string | null {
  return value === null || value === undefined ? null : nonEmptyString(value);
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

export function clampPaneSize(
  value: unknown,
  fallback: number = DEFAULT_WORKSPACE.leftWidth,
): number {
  const safeFallback = Number.isFinite(fallback) ? fallback : DEFAULT_WORKSPACE.leftWidth;
  const safeValue = typeof value === 'number' && Number.isFinite(value) ? value : safeFallback;
  return clamp(safeValue, MIN_PANE_SIZE, MAX_PANE_SIZE);
}

export function clampOutputHeight(value: unknown, fallback: number): number {
  const safeFallback = Number.isFinite(fallback) ? fallback : DEFAULT_WORKSPACE.outputHeight;
  const safeValue = typeof value === 'number' && Number.isFinite(value) ? value : safeFallback;
  return clamp(safeValue, MIN_OUTPUT_HEIGHT, MAX_OUTPUT_HEIGHT);
}

function safeTab(value: unknown): WorkspaceTab | null {
  if (!isRecord(value)) return null;
  const id = nonEmptyString(value.id);
  const title = nonEmptyString(value.title);
  if (id === null || title === null) return null;

  if (
    value.kind === 'overview' ||
    value.kind === 'scan' ||
    value.kind === 'settings' ||
    value.kind === 'progress'
  ) {
    // These views deliberately have no persisted payload.
    return { id, kind: value.kind, title };
  }

  if (value.kind === 'columns') {
    if (!isRecord(value.payload)) return null;
    const connId = nonEmptyString(value.payload.connId);
    const schema = nonEmptyString(value.payload.schema);
    const table = nonEmptyString(value.payload.table);
    if (connId === null || schema === null || table === null) return null;
    return { id, kind: 'columns', title, payload: { connId, schema, table } };
  }

  // Accept the old descriptive alias, but emit the store's `result` kind.
  if (value.kind === 'result' || value.kind === 'report' || value.kind === 'persistent-result') {
    if (!isRecord(value.payload)) return null;
    const runId = nonEmptyString(value.payload.runId);
    if (runId === null) return null;
    const kind = value.kind === 'report' ? 'report' : 'result';
    // Rebuild the payload so extra result/raw-record fields cannot leak through.
    return { id, kind, title, payload: { runId } };
  }

  return null;
}

function safeSavedReport(value: unknown): SavedReport | null {
  if (!isRecord(value)) return null;
  const runId = nonEmptyString(value.runId);
  const format = value.format;
  const path = nonEmptyString(value.path);
  const timestamp = nonEmptyString(value.timestamp);
  if (
    runId === null ||
    path === null ||
    timestamp === null ||
    (format !== 'html' && format !== 'csv' && format !== 'csv_masked' && format !== 'jsonl')
  ) {
    return null;
  }
  // Rebuild rather than spreading untrusted objects with extra record fields.
  return { runId, format, path, timestamp };
}

/**
 * Parse either a JSON string or an already-parsed value. Invalid input never
 * throws; malformed fields fall back independently and unsafe tabs are removed.
 */
export function parseWorkspace(input: unknown): WorkspaceSnapshot {
  const fallback = defaultWorkspace();
  let value = input;
  if (typeof value === 'string') {
    try {
      value = JSON.parse(value) as unknown;
    } catch {
      return fallback;
    }
  }
  if (!isRecord(value) || value.version !== WORKSPACE_VERSION) return fallback;

  const tabs: WorkspaceTab[] = [];
  const ids = new Set<string>();
  if (Array.isArray(value.tabs)) {
    for (const candidate of value.tabs.slice(0, MAX_WORKSPACE_TABS)) {
      const tab = safeTab(candidate);
      if (tab !== null && !ids.has(tab.id)) {
        tabs.push(tab);
        ids.add(tab.id);
      }
    }
  }

  const savedReports: SavedReport[] = [];
  const reportKeys = new Set<string>();
  if (Array.isArray(value.savedReports)) {
    for (const candidate of value.savedReports.slice(0, MAX_SAVED_REPORTS)) {
      const report = safeSavedReport(candidate);
      if (report === null) continue;
      const key = `${report.runId}\u0000${report.format}\u0000${report.path}`;
      if (!reportKeys.has(key)) {
        savedReports.push(report);
        reportKeys.add(key);
      }
    }
  }

  const requestedActiveTabId = nullableId(value.activeTabId);
  const activeTabId =
    requestedActiveTabId !== null && ids.has(requestedActiveTabId) ? requestedActiveTabId : null;

  return {
    version: WORKSPACE_VERSION,
    leftWidth: clampPaneSize(value.leftWidth, fallback.leftWidth),
    rightWidth: clampPaneSize(value.rightWidth, fallback.rightWidth),
    detailOpen: typeof value.detailOpen === 'boolean' ? value.detailOpen : fallback.detailOpen,
    outputOpen: typeof value.outputOpen === 'boolean' ? value.outputOpen : fallback.outputOpen,
    outputHeight: clampOutputHeight(value.outputHeight, fallback.outputHeight),
    activeConnectionId: nullableId(value.activeConnectionId),
    activeTabId,
    tabs,
    savedReports,
  };
}

/** Serialize only the validated, allowlisted workspace representation. */
export function serializeWorkspace(snapshot: WorkspaceSnapshot): string {
  return JSON.stringify(parseWorkspace(snapshot));
}

/** Convenience helper for a Svelte store reading localStorage. */
export function parseWorkspaceJson(input: string): WorkspaceSnapshot {
  return parseWorkspace(input);
}
