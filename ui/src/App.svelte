<script lang="ts">
  import { onMount } from 'svelte';
  import { store } from './lib/store.svelte';
  import { api } from './lib/tauri';
  import { t } from './lib/i18n';
  import TitleBar from './components/TitleBar.svelte';
  import ActivityBar from './components/ActivityBar.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import TabBar from './components/TabBar.svelte';
  import StatusBar from './components/StatusBar.svelte';
  import OutputPanel from './components/OutputPanel.svelte';
  import Breadcrumbs from './components/Breadcrumbs.svelte';
  import Icon from './components/Icon.svelte';
  import ScanView from './components/ScanView.svelte';
  import SettingsView from './components/SettingsView.svelte';
  import ResultView from './components/ResultView.svelte';
  import PersistentResultView from './components/PersistentResultView.svelte';
  import WorkspaceOverview from './components/WorkspaceOverview.svelte';
  import ScanProgressView from './components/ScanProgressView.svelte';
  import ReportView from './components/ReportView.svelte';
  import DetailPanel from './components/DetailPanel.svelte';
  import CommandPalette from './components/CommandPalette.svelte';
  import SplitHandle from './components/SplitHandle.svelte';
  import type { ColumnInfo, PersistentResultRef, ScanResult } from './lib/types';

  interface ColumnsPayload {
    connId: string;
    schema: string;
    table: string;
  }

  let columns = $state<ColumnInfo[]>([]);
  let columnsError = $state<string | null>(null);
  let columnsLoading = $state(false);

  const activeTab = $derived(store.activeTab);
  const persistentRunId = $derived.by(() => {
    const payload = activeTab?.payload;
    if (payload && typeof payload === 'object' && 'runId' in payload) {
      return (payload as PersistentResultRef).runId;
    }
    return null;
  });
  const showDetail = $derived(store.detailOpen);

  $effect(() => {
    const tab = store.activeTab;
    if (!tab || tab.kind !== 'columns') {
      columns = [];
      columnsError = null;
      columnsLoading = false;
      return;
    }
    const payload = tab.payload as ColumnsPayload | undefined;
    if (!payload) {
      columns = [];
      columnsError = null;
      columnsLoading = false;
      return;
    }
    let cancelled = false;
    columns = [];
    columnsLoading = true;
    columnsError = null;
    void api.explorerColumns(payload.connId, payload.schema, payload.table)
      .then((items) => { if (!cancelled) columns = items; })
      .catch((e: unknown) => {
        if (!cancelled) {
          columnsError = e instanceof Error ? e.message : String(e);
          columns = [];
        }
      })
      .finally(() => { if (!cancelled) columnsLoading = false; });
    return () => { cancelled = true; };
  });

  onMount(() => {
    void store.init();
  });

  $effect(() => {
    const theme = store.settings?.theme === 'light' ? 'light' : 'dark';
    document.documentElement.dataset.theme = theme;
  });

  const colsPayload = $derived.by(() => {
    const tab = store.activeTab;
    return tab?.kind === 'columns' ? (tab.payload as ColumnsPayload | undefined) ?? null : null;
  });
  const colsTarget = $derived(colsPayload ? `${colsPayload.schema}.${colsPayload.table}` : null);
  const colsSelected = $derived(colsTarget !== null && store.scanTargets.includes(colsTarget));
  function toggleColsTarget(): void {
    if (colsTarget) store.toggleScanTarget(colsTarget);
  }
  function selectColumn(column: ColumnInfo): void {
    const payload = colsPayload;
    if (!payload) return;
    store.selectDetail({
      kind: 'column',
      connId: payload.connId,
      schema: payload.schema,
      table: payload.table,
      column,
    });
  }
</script>

<div class="shell app-shell">
  <TitleBar />
  <div
    class="body workbench-body"
    style={`--left-width:${store.leftWidth}px;--right-width:${store.rightWidth}px`}
  >
    <ActivityBar />
    <div class="workbench-left"><Sidebar /></div>
    <SplitHandle direction="vertical" label={t(store.lang, 'resize_explorer')} onResize={(delta) => store.resizeLeft(delta)} />
    <main class="editor workbench-editor">
      <TabBar />
      <Breadcrumbs />
      <div class="workspace-main">
        <div class="center-pane">
          <div class="tab-content">
            {#if !activeTab || activeTab.kind === 'overview'}
              <WorkspaceOverview />
            {:else if activeTab.kind === 'scan'}
              <div class="view-frame"><ScanView /></div>
            {:else if activeTab.kind === 'settings'}
              <div class="view-frame"><SettingsView /></div>
            {:else if activeTab.kind === 'progress'}
              <div class="view-frame"><ScanProgressView /></div>
            {:else if activeTab.kind === 'report'}
              <div class="view-frame">
                {#if persistentRunId}<ReportView runId={persistentRunId} />{:else}<div class="empty-hint">{t(store.lang, 'no_results')}</div>{/if}
              </div>
            {:else if activeTab.kind === 'result'}
              <div class="view-frame">
                {#if persistentRunId}
                  <PersistentResultView runId={persistentRunId} />
                {:else}
                  <ResultView result={(activeTab.payload as ScanResult | null) ?? null} />
                {/if}
              </div>
            {:else if activeTab.kind === 'columns'}
              <div class="view-frame columns-view">
                <div class="view-heading">
                  <div><div class="section-kicker">{t(store.lang, 'explorer')}</div><h2 class="view-title">{colsTarget}</h2></div>
                  {#if colsTarget}<button class="btn btn-sm {colsSelected ? 'btn-primary' : ''}" onclick={toggleColsTarget}><Icon name={colsSelected ? 'check' : 'plus'} size={12} />{t(store.lang, colsSelected ? 'remove_target_cols' : 'add_target_cols')}</button>{/if}
                </div>
                {#if columnsError}<div class="error-box">{columnsError}</div>
                {:else if columnsLoading}<div class="loading-state"><span class="loading-dot"></span>{t(store.lang, 'loading')}</div>
                {:else if columns.length === 0}<div class="empty-hint">{t(store.lang, 'no_columns')}</div>
                {:else}
                  <div class="table-card"><table class="grid-table"><thead><tr><th>#</th><th>{t(store.lang, 'name')}</th><th>{t(store.lang, 'col_type')}</th><th>{t(store.lang, 'col_null')}</th><th>PK</th><th>{t(store.lang, 'col_maxlen')}</th><th>{t(store.lang, 'col_comment')}</th></tr></thead><tbody>
                    {#each columns as col (col.position)}<tr class="selectable-row" tabindex="0" onclick={() => selectColumn(col)} onkeydown={(event) => { if (event.key === 'Enter') selectColumn(col); }}><td class="mono dim">{col.position}</td><td class="mono">{col.name}</td><td class="mono">{col.data_type}</td><td>{col.is_nullable ? '✓' : '—'}</td><td>{#if col.is_primary_key}<Icon name="key" size={12} />{/if}</td><td class="mono">{col.max_length ?? '—'}</td><td class="dim">{col.comment ?? ''}</td></tr>{/each}
                  </tbody></table></div>
                {/if}
              </div>
            {/if}
          </div>
        </div>
        {#if showDetail}
          <SplitHandle direction="vertical" label={t(store.lang, 'resize_details')} onResize={(delta) => store.resizeRight(delta)} />
          <DetailPanel />
        {/if}
      </div>
      {#if store.outputOpen}<SplitHandle direction="horizontal" label={t(store.lang, 'resize_output')} onResize={(delta) => store.resizeOutput(delta)} />{/if}
      <OutputPanel />
    </main>
  </div>
  <StatusBar />
  <CommandPalette />
</div>
