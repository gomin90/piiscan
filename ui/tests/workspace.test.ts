import assert from 'node:assert/strict';
import test from 'node:test';
import {
  DEFAULT_WORKSPACE,
  MAX_OUTPUT_HEIGHT,
  MAX_PANE_SIZE,
  MAX_SAVED_REPORTS,
  MAX_WORKSPACE_TABS,
  MIN_OUTPUT_HEIGHT,
  MIN_PANE_SIZE,
  WORKSPACE_STORAGE_KEY,
  WORKSPACE_VERSION,
  defaultWorkspace,
  parseWorkspace,
  parseWorkspaceJson,
  serializeWorkspace,
} from '../src/lib/workspace.ts';
import type { SavedReport, WorkspaceSnapshot } from '../src/lib/workspace.ts';

test('workspace storage is versioned and malformed input returns fresh defaults', () => {
  assert.equal(WORKSPACE_STORAGE_KEY, 'piiscan.workspace.v1');
  assert.equal(WORKSPACE_VERSION, 1);
  assert.deepEqual(parseWorkspace(null), defaultWorkspace());
  assert.deepEqual(parseWorkspace('{not json'), defaultWorkspace());
  assert.deepEqual(parseWorkspace({ version: 2 }), defaultWorkspace());
  assert.notEqual(parseWorkspace(null).tabs, parseWorkspace(null).tabs);
  assert.notEqual(parseWorkspace(null).savedReports, parseWorkspace(null).savedReports);
  assert.deepEqual(DEFAULT_WORKSPACE, defaultWorkspace());
});

test('valid workspace fields survive JSON parsing', () => {
  const input: WorkspaceSnapshot = {
    version: 1,
    leftWidth: 300,
    rightWidth: 900,
    detailOpen: false,
    outputOpen: true,
    outputHeight: 180,
    activeConnectionId: 'conn-1',
    activeTabId: 'scan-1',
    tabs: [{ id: 'scan-1', kind: 'scan', title: 'Scan' }],
    savedReports: [],
  };
  const parsed = parseWorkspaceJson(JSON.stringify(input));
  assert.deepEqual(parsed, input);
  assert.deepEqual(parseWorkspace(JSON.stringify(input)), input);
});

test('invalid field types fall back and finite dimensions are clamped', () => {
  const parsed = parseWorkspace({
    version: 1,
    leftWidth: -100,
    rightWidth: Number.POSITIVE_INFINITY,
    detailOpen: 'yes',
    outputOpen: 1,
    outputHeight: Number.MAX_SAFE_INTEGER,
    activeConnectionId: 42,
    activeTabId: 'missing',
    tabs: 'not-an-array',
  });
  assert.equal(parsed.leftWidth, MIN_PANE_SIZE);
  assert.equal(parsed.rightWidth, DEFAULT_WORKSPACE.rightWidth);
  assert.equal(parsed.detailOpen, DEFAULT_WORKSPACE.detailOpen);
  assert.equal(parsed.outputOpen, DEFAULT_WORKSPACE.outputOpen);
  assert.equal(parsed.outputHeight, MAX_OUTPUT_HEIGHT);
  assert.equal(parsed.activeConnectionId, null);
  assert.equal(parsed.activeTabId, null);
  assert.deepEqual(parsed.tabs, []);

  assert.equal(parseWorkspace({ version: 1, leftWidth: Number.MAX_SAFE_INTEGER }).leftWidth, MAX_PANE_SIZE);
  assert.equal(parseWorkspace({ version: 1, outputHeight: -1 }).outputHeight, MIN_OUTPUT_HEIGHT);
});

test('only safe tab descriptors are retained and payloads are allowlisted', () => {
  const parsed = parseWorkspace({
    version: 1,
    activeTabId: 'report',
    tabs: [
      { id: 'overview', kind: 'overview', title: 'Overview', payload: { secret: 'raw' } },
      { id: 'scan', kind: 'scan', title: 'Scan', payload: { records: [{ secret: 'raw' }] } },
      { id: 'settings', kind: 'settings', title: 'Settings' },
      { id: 'progress', kind: 'progress', title: 'Progress', payload: { secret: 'raw' } },
      {
        id: 'columns',
        kind: 'columns',
        title: 'Columns',
        payload: { connId: 'c', schema: 'public', table: 'people', records: ['raw'] },
      },
      {
        id: 'result',
        kind: 'result',
        title: 'Result',
        payload: { runId: 'run-1', tables: [{ secret: 'raw' }] },
      },
      {
        id: 'report',
        kind: 'report',
        title: 'Report',
        payload: { runId: 'run-1', rawRecords: [{ secret: 'raw' }] },
      },
      {
        id: 'legacy',
        kind: 'result',
        title: 'Legacy result',
        payload: { summary: { run_id: 'old' }, tables: [{ secret: 'raw' }] },
      },
      { id: 'bad-report', kind: 'report', title: 'Bad report', payload: null },
      { id: 'unknown', kind: 'other', title: 'Unknown' },
    ],
  });

  assert.deepEqual(parsed.tabs, [
    { id: 'overview', kind: 'overview', title: 'Overview' },
    { id: 'scan', kind: 'scan', title: 'Scan' },
    { id: 'settings', kind: 'settings', title: 'Settings' },
    { id: 'progress', kind: 'progress', title: 'Progress' },
    {
      id: 'columns',
      kind: 'columns',
      title: 'Columns',
      payload: { connId: 'c', schema: 'public', table: 'people' },
    },
    { id: 'result', kind: 'result', title: 'Result', payload: { runId: 'run-1' } },
    { id: 'report', kind: 'report', title: 'Report', payload: { runId: 'run-1' } },
  ]);
  assert.equal(parsed.activeTabId, 'report');
  assert.equal(JSON.stringify(parsed).includes('raw'), false);
});

test('saved reports are strictly validated and serialized without extra records', () => {
  const report: SavedReport = {
    runId: 'run-1',
    format: 'html',
    path: '/tmp/report.html',
    timestamp: '2027-01-01T00:00:00.000Z',
  };
  const second: SavedReport = {
    runId: 'run-2',
    format: 'jsonl',
    path: '/tmp/report.jsonl',
    timestamp: '2027-01-01T00:01:00.000Z',
  };
  const parsed = parseWorkspace({
    version: 1,
    savedReports: [
      report,
      { ...second, rawRecords: [{ secret: 'do-not-persist' }] },
      { ...report, format: 'pdf' },
      { ...report, runId: 42 },
      { ...report, path: null },
      { ...report, timestamp: 42 },
    ],
  });
  assert.deepEqual(parsed.savedReports, [report, second]);
  assert.deepEqual(parseWorkspace({ version: 1, savedReports: 'bad' }).savedReports, []);
  assert.equal(JSON.stringify(parsed).includes('do-not-persist'), false);

  const serialized = serializeWorkspace({
    ...defaultWorkspace(),
    savedReports: [{ ...report, rawRecords: [{ secret: 'do-not-persist' }] }],
  } as unknown as WorkspaceSnapshot);
  assert.deepEqual(parseWorkspace(serialized).savedReports, [report]);
  assert.equal(serialized.includes('do-not-persist'), false);
});

test('serialization strips unsafe data and parses back to a safe snapshot', () => {
  const input = {
    version: 1,
    leftWidth: 250,
    rightWidth: 850,
    detailOpen: true,
    outputOpen: false,
    outputHeight: 200,
    activeConnectionId: 'conn-1',
    activeTabId: 'result-1',
    rawRecords: [{ secret: 'do-not-persist' }],
    tabs: [
      {
        id: 'result-1',
        kind: 'persistent-result',
        title: 'Result',
        payload: { runId: 'run-1', rawRecords: [{ secret: 'do-not-persist' }] },
      },
    ],
  } as unknown as WorkspaceSnapshot;

  const serialized = serializeWorkspace(input);
  assert.equal(serialized.includes('do-not-persist'), false);
  assert.deepEqual(parseWorkspace(serialized).tabs, [
    { id: 'result-1', kind: 'result', title: 'Result', payload: { runId: 'run-1' } },
  ]);
});

test('workspace arrays are bounded before they reach the UI', () => {
  const tabs = Array.from({ length: MAX_WORKSPACE_TABS + 20 }, (_, index) => ({
    id: `tab-${index}`,
    kind: 'scan',
    title: `Scan ${index}`,
  }));
  const report = {
    runId: 'run-1',
    format: 'html',
    path: '/tmp/report.html',
    timestamp: '2027-01-01T00:00:00.000Z',
  };
  const parsed = parseWorkspace({
    version: 1,
    tabs,
    savedReports: Array.from({ length: MAX_SAVED_REPORTS + 20 }, (_, index) => ({
      ...report,
      path: `/tmp/report-${index}.html`,
    })),
  });
  assert.equal(parsed.tabs.length, MAX_WORKSPACE_TABS);
  assert.equal(parsed.savedReports.length, MAX_SAVED_REPORTS);
});
