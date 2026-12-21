<script lang="ts">
import { store } from '../lib/store.svelte';
import { api } from '../lib/tauri';
import { t } from '../lib/i18n';
import Badge from './Badge.svelte';
import type { TableInfo } from '../lib/types';

let schemas = $state<string[]>([]);
let expanded = $state<Record<string, boolean>>({});
let tablesBySchema = $state<Record<string, TableInfo[]>>({});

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

function fullName(tbl: TableInfo): string {
  return `${tbl.schema}.${tbl.name}`;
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
  <h3>{t(store.lang, 'explorer')}</h3>
  <select
    class="input"
    value={store.activeConnectionId ?? ''}
    onchange={(e) => store.selectConnection(e.currentTarget.value || null)}
  >
    <option value="" disabled>{t(store.lang, 'connections')}</option>
    {#each store.connections as conn (conn.id ?? conn.name)}
      <option value={conn.id}>{conn.name}</option>
    {/each}
  </select>

  {#if !store.activeConnectionId}
    <div class="dim mt">{t(store.lang, 'no_connections')}</div>
  {:else if schemas.length === 0}
    <div class="dim mt">{t(store.lang, 'no_schemas')}</div>
  {:else}
    <div class="mt">
      {#each schemas as schema (schema)}
        <div class="tree-node">
          <div class="tree-row" onclick={() => void toggleSchema(schema)}>
            <span class="caret">{expanded[schema] ? '▾' : '▸'}</span>
            <span class="tree-name">📁 {schema}</span>
          </div>
          {#if expanded[schema]}
            <div class="tree-children">
              {#if !tablesBySchema[schema]}
                <div class="dim" style="padding-left:16px">…</div>
              {:else if tablesBySchema[schema].length === 0}
                <div class="dim" style="padding-left:16px">{t(store.lang, 'no_tables')}</div>
              {/if}
              {#each tablesBySchema[schema] ?? [] as tbl (fullName(tbl))}
                <div class="tree-row">
                  <input
                    type="checkbox"
                    checked={store.scanTargets.includes(fullName(tbl))}
                    onchange={() => store.toggleScanTarget(fullName(tbl))}
                    title={t(store.lang, 'add_target')}
                  />
                  <span
                    class="tree-name"
                    title={tbl.comment ?? fullName(tbl)}
                    onclick={() => openColumns(tbl.schema, tbl.name)}
                  >
                    {tbl.kind === 'VIEW' ? '👁' : '🗋'} {tbl.name}
                  </span>
                  <Badge text={tbl.kind} tone={tbl.kind === 'VIEW' ? 'accent' : 'dim'} />
                  {#if tbl.row_estimate !== undefined}
                    <span class="tree-meta">~{tbl.row_estimate}</span>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</div>