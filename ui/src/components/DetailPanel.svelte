<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import { api } from '../lib/tauri';
  import type { ColumnInfo } from '../lib/types';
  import Badge from './Badge.svelte';
  import Icon from './Icon.svelte';

  let columns = $state<ColumnInfo[]>([]);
  let loading = $state(false);
  let error = $state<string | null>(null);

  const selection = $derived(store.detailSelection);

  $effect(() => {
    const current = store.detailSelection;
    if (!current || current.kind !== 'table') {
      columns = [];
      error = null;
      loading = false;
      return;
    }
    const connId = current.connId;
    const schema = current.schema;
    const table = current.table;
    let cancelled = false;
    columns = [];
    loading = true;
    error = null;
    void api.explorerColumns(connId, schema, table)
      .then((items) => {
        if (!cancelled) columns = items;
      })
      .catch((e: unknown) => {
        if (!cancelled) error = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  function selectColumn(column: ColumnInfo): void {
    if (!selection || selection.kind !== 'table') return;
    store.selectDetail({ kind: 'column', connId: selection.connId, schema: selection.schema, table: selection.table, column });
  }

  function confidence(value: number): string {
    return `${Math.round(value * 100)}%`;
  }
</script>

<aside class="detail-panel" aria-label={t(store.lang, 'details')}>
  <div class="panel-head">
    <div><span class="section-kicker">{t(store.lang, 'details')}</span><h2>{t(store.lang, 'selection_details')}</h2></div>
    <button class="icon-btn" title={t(store.lang, 'close')} aria-label={t(store.lang, 'close')} onclick={() => store.closeDetail()}><Icon name="close" size={14} /></button>
  </div>
  <div class="detail-body">
    {#if !selection}
      <div class="empty-hint">{t(store.lang, 'select_item_detail')}</div>
    {:else if selection.kind === 'table'}
      <div class="detail-title"><Icon name="table" size={16} /><strong class="mono">{selection.schema}.{selection.table}</strong></div>
      <dl class="detail-list">
        <div><dt>{t(store.lang, 'kind')}</dt><dd>{selection.tableKind === 'VIEW' ? t(store.lang, 'kind_view') : t(store.lang, 'kind_table')}</dd></div>
        {#if selection.rowEstimate !== undefined}<div><dt>{t(store.lang, 'estimated_rows')}</dt><dd class="mono">{selection.rowEstimate}</dd></div>{/if}
        {#if selection.comment}<div><dt>{t(store.lang, 'col_comment')}</dt><dd>{selection.comment}</dd></div>{/if}
      </dl>
      <div class="section-title">{t(store.lang, 'columns')} ({columns.length})</div>
      {#if loading}<div class="loading-state"><span class="loading-dot"></span>{t(store.lang, 'loading')}</div>{/if}
      {#if error}<div class="error-box">{error}</div>{/if}
      {#if !loading && !error && columns.length === 0}<div class="dim">{t(store.lang, 'no_columns')}</div>{/if}
      <div class="detail-column-list">
        {#each columns as column (column.position)}
          <button class="detail-column-row" onclick={() => selectColumn(column)}>
            <span class="mono">{column.name}</span><span class="mono dim">{column.data_type}</span>
            {#if column.is_primary_key}<Badge text="PK" tone="accent" />{/if}
          </button>
        {/each}
      </div>
    {:else if selection.kind === 'column'}
      <div class="detail-title"><Icon name="chip" size={16} /><strong class="mono">{selection.column.name}</strong></div>
      <p class="dim mono">{selection.schema}.{selection.table}</p>
      <dl class="detail-list">
        <div><dt>{t(store.lang, 'col_type')}</dt><dd class="mono">{selection.column.data_type}</dd></div>
        <div><dt>{t(store.lang, 'col_null')}</dt><dd>{selection.column.is_nullable ? t(store.lang, 'yes') : t(store.lang, 'no')}</dd></div>
        <div><dt>PK</dt><dd>{selection.column.is_primary_key ? t(store.lang, 'yes') : t(store.lang, 'no')}</dd></div>
        {#if selection.column.max_length !== undefined}<div><dt>{t(store.lang, 'col_maxlen')}</dt><dd class="mono">{selection.column.max_length}</dd></div>{/if}
        {#if selection.column.comment}<div><dt>{t(store.lang, 'col_comment')}</dt><dd>{selection.column.comment}</dd></div>{/if}
      </dl>
    {:else if selection.kind === 'finding'}
      <div class="detail-title"><Icon name="warning" size={16} /><strong>{selection.finding.pii_type}</strong></div>
      <div class="privacy-callout"><Icon name="shield" size={14} />{t(store.lang, 'masked_only_detail')}</div>
      <dl class="detail-list">
        <div><dt>{t(store.lang, 'masked_value')}</dt><dd class="mono masked-value">{selection.finding.masked_value || '—'}</dd></div>
        <div><dt>{t(store.lang, 'rows')} / {t(store.lang, 'row_no')}</dt><dd class="mono">{selection.finding.row_no}</dd></div>
        <div><dt>{t(store.lang, 'row_fingerprint')}</dt><dd class="mono break-anywhere">{selection.finding.fingerprint}</dd></div>
        <div><dt>{t(store.lang, 'key_fingerprint')}</dt><dd class="mono break-anywhere">{selection.finding.row_key || '—'}</dd></div>
        <div><dt>{t(store.lang, 'column')}</dt><dd class="mono">{selection.finding.column_id}</dd></div>
        <div><dt>{t(store.lang, 'table')}</dt><dd class="mono">{selection.finding.table_id}</dd></div>
        <div><dt>{t(store.lang, 'confidence')}</dt><dd>{confidence(selection.finding.confidence)}</dd></div>
        <div><dt>{t(store.lang, 'reason')}</dt><dd>{selection.finding.evidence || '—'}</dd></div>
        {#if selection.finding.data_type}<div><dt>{t(store.lang, 'col_type')}</dt><dd class="mono">{selection.finding.data_type}</dd></div>{/if}
      </dl>
    {:else if selection.kind === 'table-summary'}
      <div class="detail-title"><Icon name="table" size={16} /><strong class="mono">{selection.table.table_id}</strong></div>
      <div class="detail-badges"><Badge text={selection.table.status} tone={selection.table.status === 'done' ? 'ok' : selection.table.status === 'failed' ? 'error' : 'warn'} /></div>
      <dl class="detail-list">
        <div><dt>{t(store.lang, 'rows_fetched')}</dt><dd class="mono">{selection.table.rows_fetched}</dd></div>
        <div><dt>{t(store.lang, 'rows_sampled')}</dt><dd class="mono">{selection.table.rows_sampled}</dd></div>
        <div><dt>{t(store.lang, 'rows_analyzed')}</dt><dd class="mono">{selection.table.rows_analyzed}</dd></div>
        <div><dt>{t(store.lang, 'finding_count')}</dt><dd class="mono">{selection.table.total_findings}</dd></div>
        <div><dt>{t(store.lang, 'affected_rows')}</dt><dd class="mono">{selection.table.affected_rows}</dd></div>
        <div><dt>{t(store.lang, 'risk_summary')}</dt><dd>{selection.table.risk_summary || '—'}</dd></div>
        {#if selection.table.error}<div><dt>{t(store.lang, 'error')}</dt><dd class="error-text">{selection.table.error}</dd></div>{/if}
      </dl>
    {:else if selection.kind === 'column-summary'}
      <div class="detail-title"><Icon name="chip" size={16} /><strong class="mono">{selection.column.column_id}</strong></div>
      <div class="detail-badges"><Badge text={selection.column.pii_type} tone="warn" /><Badge text={selection.column.risk_level} tone="accent" /></div>
      <dl class="detail-list">
        <div><dt>{t(store.lang, 'table')}</dt><dd class="mono">{selection.column.table_id}</dd></div>
        <div><dt>{t(store.lang, 'finding_count')}</dt><dd class="mono">{selection.column.findings_count}</dd></div>
        <div><dt>{t(store.lang, 'affected_rows')}</dt><dd class="mono">{selection.column.affected_rows}</dd></div>
        <div><dt>{t(store.lang, 'confidence')}</dt><dd>{confidence(selection.column.confidence)}</dd></div>
        {#if selection.column.data_type}<div><dt>{t(store.lang, 'col_type')}</dt><dd class="mono">{selection.column.data_type}</dd></div>{/if}
      </dl>
    {/if}
  </div>
</aside>
