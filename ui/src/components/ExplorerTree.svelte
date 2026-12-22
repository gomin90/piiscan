<script lang="ts">
import { store } from '../lib/store.svelte';
import { api } from '../lib/tauri';
import { t } from '../lib/i18n';
import Badge from './Badge.svelte';
import Icon from './Icon.svelte';
import type { TableInfo } from '../lib/types';

let schemas = $state<string[]>([]);
let expanded = $state<Record<string, boolean>>({});
let tablesBySchema = $state<Record<string, TableInfo[]>>({});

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

// (re)load schema list whenever the active connection changes
$effect(() => {
  const connId = store.activeConnectionId;
  schemas = [];
  expanded = {};
  tablesBySchema = {};
  if (!connId) return;
  void (async () => {
    try {
      const list = await api.explorerSchemas(connId);
      schemas = list;
    } catch (e) {
      store.error(e, 'explorer_schemas');
    }
  })();
});

async function toggleSchema(schema: string): Promise<void> {
  const connId = store.activeConnectionId;
  if (!connId) return;
  const next = !expanded[schema];
  expanded = { ...expanded, [schema]: next };
  if (next && !tablesBySchema[schema]) {
    try {
      const tables = await api.explorerTables(connId, schema);
      tablesBySchema = { ...tablesBySchema, [schema]: tables };
    } catch (e) {
      store.error(e, 'explorer_tables');
    }
  }
}

function collapseAll(): void {
  expanded = {};
}

async function reload(): Promise<void> {
  const connId = store.activeConnectionId;
  if (!connId) return;
  try {
    schemas = await api.explorerSchemas(connId);
    tablesBySchema = {};
    expanded = {};
  } catch (e) {
    store.error(e, 'explorer_schemas');
  }
}

function fullName(tbl: TableInfo): string {
  return `${tbl.schema}.${tbl.name}`;
}

// schema-level bulk select (UX review P0: multi-select must be discoverable)
function schemaAllSelected(schema: string): boolean {
  const tables = tablesBySchema[schema];
  if (!tables || tables.length === 0) return false;
  return tables.every((tbl) => store.scanTargets.includes(fullName(tbl)));
}

async function toggleSchemaAll(schema: string): Promise<void> {
  const connId = store.activeConnectionId;
  if (!connId) return;
  if (!tablesBySchema[schema]) {
    try {
      const tables = await api.explorerTables(connId, schema);
      tablesBySchema = { ...tablesBySchema, [schema]: tables };
    } catch {
      return;
    }
  }
  const all = schemaAllSelected(schema);
  for (const tbl of tablesBySchema[schema] ?? []) {
    const fn = fullName(tbl);
    if (all === store.scanTargets.includes(fn)) store.toggleScanTarget(fn);
  }
}

function openColumns(schema: string, table: string): void {
  const connId = store.activeConnectionId;
  if (!connId) return;
  store.openTab({
    id: `tab-cols-${connId}-${schema}-${table}`,
    kind: 'columns',
    title: `${schema}.${table}`,
    payload: { connId, schema, table },
  });
}
</script>

<div class="side-section grow">
  <div class="sec-head">
    <span class="sec-title">{t(store.lang, 'explorer')}</span>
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
      <div class="dim">{t(store.lang, 'no_schemas')}</div>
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
              }
            }}
            onclick={() => void toggleSchema(schema)}
          >
            <input
              class="tree-check"
              type="checkbox"
              checked={schemaAllSelected(schema)}
              onclick={(e) => e.stopPropagation()}
              onchange={() => void toggleSchemaAll(schema)}
              title={t(store.lang, 'select_all_schema')}
            />
            <span class="caret">
              <Icon name={expanded[schema] ? 'chevron-down' : 'chevron-right'} size={14} />
            </span>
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
                  onclick={() => openColumns(tbl.schema, tbl.name)}
                  onkeydown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      openColumns(tbl.schema, tbl.name);
                    } else if (e.key === ' ') {
                      e.preventDefault();
                      store.toggleScanTarget(fullName(tbl));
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