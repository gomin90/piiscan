<script lang="ts">
import { store } from '../lib/store.svelte';
import { api } from '../lib/tauri';
import { t } from '../lib/i18n';
import Badge from './Badge.svelte';
import Icon from './Icon.svelte';
import type { TableInfo } from '../lib/types';

let schemas = $derived(store.schemas);
let expanded = $state<Record<string, boolean>>({});
let tablesBySchema = $state<Record<string, TableInfo[]>>({});
let schemaError = $state<string | null>(null);
let contextMenu = $state<{ x: number; y: number; table: TableInfo } | null>(null);
let explorerGeneration = 0;

function closeContextMenu(): void {
  contextMenu = null;
}

interface ColumnsPayload {
  connId: string;
  schema: string;
  table: string;
}

// highlight follows the active columns tab (no stale selection)
const selected = $derived.by(() => {
  const t = store.activeTab;
  if (!t || t.kind !== 'columns') return null;
  const p = t.payload as ColumnsPayload | undefined;
  return p ? `${p.schema}.${p.table}` : null;
});

// (re)load schema list whenever the active connection or a save revision changes
$effect(() => {
  const connId = store.activeConnectionId;
  store.schemaRev; // re-run after connection saves (e.g. password re-entry)
  explorerGeneration++;
  expanded = {};
  tablesBySchema = {};
  schemaError = null;
  if (!connId) return;
  void (async () => {
    const error = await store.loadSchemas(connId);
    if (connId === store.activeConnectionId) schemaError = error;
  })();
});

async function toggleSchema(schema: string): Promise<void> {
  const connId = store.activeConnectionId;
  if (!connId) return;
  const next = !expanded[schema];
  expanded = { ...expanded, [schema]: next };
  if (next && !tablesBySchema[schema]) {
    const generation = explorerGeneration;
    try {
      const tables = await api.explorerTables(connId, schema);
      if (
        generation !== explorerGeneration ||
        connId !== store.activeConnectionId ||
        !expanded[schema]
      ) return;
      tablesBySchema = { ...tablesBySchema, [schema]: tables };
    } catch (e) {
      if (generation === explorerGeneration && connId === store.activeConnectionId) {
        store.error(e, 'explorer_tables');
      }
    }
  }
}

function collapseAll(): void {
  expanded = {};
}

async function reload(): Promise<void> {
  const connId = store.activeConnectionId;
  if (!connId) return;
  explorerGeneration++;
  tablesBySchema = {};
  expanded = {};
  try {
    const error = await store.loadSchemas(connId);
    if (connId === store.activeConnectionId) schemaError = error;
  } catch (e) {
    if (connId === store.activeConnectionId) {
      schemaError = e instanceof Error ? e.message : String(e);
      store.error(e, 'explorer_schemas');
    }
  }
}

function fullName(tbl: TableInfo): string {
  return `${tbl.schema}.${tbl.name}`;
}

function openColumns(tbl: TableInfo): void {
  const connId = store.activeConnectionId;
  if (!connId) return;
  const schema = tbl.schema;
  const table = tbl.name;
  store.selectDetail({
    kind: 'table',
    connId,
    schema,
    table,
    tableKind: tbl.kind,
    rowEstimate: tbl.row_estimate,
    comment: tbl.comment,
  });
  store.openTab({
    id: `tab-cols-${connId}-${schema}-${table}`,
    kind: 'columns',
    title: `${schema}.${table}`,
    payload: { connId, schema, table },
  });
}

function moveFocus(event: KeyboardEvent, direction: 1 | -1): void {
  const current = event.currentTarget as HTMLElement;
  const rows = Array.from(current.parentElement?.querySelectorAll<HTMLElement>('.tree-row') ?? []);
  const index = rows.indexOf(current);
  rows[index + direction]?.focus();
}
</script>

<div class="side-section grow">
  <div class="sec-head">
    <span class="sec-title">
      {t(store.lang, 'explorer')}
      {#if store.activeConnection?.database}
        <span class="dim mono" style="font-size:10px;margin-left:6px">· {store.activeConnection.database}</span>
      {/if}
    </span>
    <span class="sec-actions">
      <button class="icon-btn" title={t(store.lang, 'refresh')} onclick={() => void reload()}>
        <Icon name="refresh" size={14} />
      </button>
      <button class="icon-btn" title={t(store.lang, 'collapse_all')} onclick={collapseAll}>
        <Icon name="collapse" size={14} />
      </button>
    </span>
  </div>

  <div class="sec-body">
    {#if !store.activeConnectionId}
      <div class="dim">{t(store.lang, 'no_connections')}</div>
    {:else if schemas.length === 0}
      {#if schemaError}
        <div class="error-box" style="margin:8px">{schemaError}</div>
      {:else}
        <div class="dim" style="margin:8px">{t(store.lang, 'no_schemas')}</div>
        {#if store.activeConnection?.kind === 'postgres' || store.activeConnection?.kind === 'mysql'}
          <div class="dim" style="margin:8px;font-size:11px">{t(store.lang, 'pg_hint')}</div>
        {/if}
      {/if}
    {:else}
      {#each schemas as schema (schema)}
        <div class="tree-node">
          <div
            class="tree-row"
            role="treeitem"
            aria-expanded={expanded[schema]}
            aria-selected={false}
            tabindex="0"
            onkeydown={(e) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                void toggleSchema(schema);
              } else if (e.key === 'ArrowRight' && !expanded[schema]) {
                e.preventDefault();
                void toggleSchema(schema);
              } else if (e.key === 'ArrowLeft' && expanded[schema]) {
                e.preventDefault();
                void toggleSchema(schema);
              } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
                e.preventDefault();
                moveFocus(e, e.key === 'ArrowDown' ? 1 : -1);
              }
            }}
            onclick={() => void toggleSchema(schema)}
          >
            <span class="caret">
              <Icon name={expanded[schema] ? 'chevron-down' : 'chevron-right'} size={14} />
            </span>
            <button
              class="icon-btn schema-target-btn {store.scanTargets.includes(`schema:${schema}`) ? 'active' : ''}"
              title={t(store.lang, store.scanTargets.includes(`schema:${schema}`) ? 'remove_target_cols' : 'add_schema_target')}
              onclick={(e) => {
                e.stopPropagation();
                store.toggleScanTarget(`schema:${schema}`);
              }}
            >
              <Icon name={store.scanTargets.includes(`schema:${schema}`) ? 'check' : 'plus'} size={12} />
            </button>
            <Icon name="folder" size={14} />
            <span class="tree-name">{schema}</span>
          </div>
          {#if expanded[schema]}
            <div class="tree-children">
              {#if !tablesBySchema[schema]}
                <div class="dim" style="padding-left:16px">…</div>
              {:else if tablesBySchema[schema].length === 0}
                <div class="dim" style="padding-left:16px">{t(store.lang, 'no_tables')}</div>
              {/if}
              {#each tablesBySchema[schema] ?? [] as tbl (fullName(tbl))}
                <div
                  class="tree-row {selected === fullName(tbl) ? 'selected' : ''}"
                  role="treeitem"
                  aria-selected={selected === fullName(tbl)}
                  tabindex="0"
                  onclick={() => openColumns(tbl)}
                  oncontextmenu={(e) => {
                    e.preventDefault();
                    contextMenu = { x: e.clientX, y: e.clientY, table: tbl };
                  }}
                  onkeydown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      openColumns(tbl);
                    } else if (e.key === ' ') {
                      e.preventDefault();
                      store.toggleScanTarget(fullName(tbl));
                    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
                      e.preventDefault();
                      moveFocus(e, e.key === 'ArrowDown' ? 1 : -1);
                    }
                  }}
                >
                  <input
                    class="tree-check"
                    type="checkbox"
                    checked={store.scanTargets.includes(fullName(tbl))}
                    onclick={(e) => e.stopPropagation()}
                    onchange={() => store.toggleScanTarget(fullName(tbl))}
                    title={t(store.lang, 'add_target')}
                  />
                  <span class="tree-name" title={tbl.comment ?? fullName(tbl)}>
                    <Icon name={tbl.kind === 'VIEW' ? 'eye' : 'table'} size={14} />
                  </span>
                  <span class="tree-name">{tbl.name}</span>
                  <Badge
                    text={t(store.lang, tbl.kind === 'VIEW' ? 'kind_view' : 'kind_table')}
                    tone={tbl.kind === 'VIEW' ? 'accent' : 'dim'}
                  />
                  {#if tbl.row_estimate !== undefined}
                    <span class="tree-meta">~{tbl.row_estimate} {t(store.lang, 'rows')}</span>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
        </div>
      {/each}
    {/if}
  </div>
</div>

<svelte:window
  onkeydown={(event) => { if (event.key === 'Escape') closeContextMenu(); }}
  onclick={closeContextMenu}
/>
{#if contextMenu}
  <div class="context-menu" style={`left:${contextMenu.x}px;top:${contextMenu.y}px`}>
    <button onclick={() => { const table = contextMenu?.table; closeContextMenu(); if (table) openColumns(table); }}>{t(store.lang, 'open_columns')}</button>
    <button onclick={() => { const table = contextMenu?.table; closeContextMenu(); if (table) store.toggleScanTarget(fullName(table)); }}>{t(store.lang, 'toggle_target')}</button>
    <button onclick={closeContextMenu}>{t(store.lang, 'close')}</button>
  </div>
{/if}