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
import ModelsView from './components/ModelsView.svelte';
import SettingsView from './components/SettingsView.svelte';
import ResultView from './components/ResultView.svelte';
import type { ColumnInfo, ScanResult } from './lib/types';

interface ColumnsPayload {
  connId: string;
  schema: string;
  table: string;
}

let columns = $state<ColumnInfo[]>([]);
let columnsError = $state<string | null>(null);

const activeTab = $derived(store.activeTab);

// load columns whenever a columns-tab becomes active
$effect(() => {
  const tab = store.activeTab;
  if (!tab || tab.kind !== 'columns') return;
  const p = tab.payload as ColumnsPayload | undefined;
  if (!p) return;
  void (async () => {
    try {
      columnsError = null;
      columns = await api.explorerColumns(p.connId, p.schema, p.table);
    } catch (e) {
      columnsError = e instanceof Error ? e.message : String(e);
      columns = [];
    }
  })();
});

onMount(() => {
  void store.init();
  void store.refreshAiStatus();
});

// inline "add to scan targets" action for the columns editor (UX review P0:
// scanning flow must not bounce back to the sidebar)
const colsPayload = $derived.by(() => {
  const tab = store.activeTab;
  if (!tab || tab.kind !== 'columns') return null;
  return (tab.payload as ColumnsPayload | undefined) ?? null;
});
const colsTarget = $derived(colsPayload ? `${colsPayload.schema}.${colsPayload.table}` : null);
const colsSelected = $derived(colsTarget !== null && store.scanTargets.includes(colsTarget));
function toggleColsTarget(): void {
  if (colsTarget) store.toggleScanTarget(colsTarget);
}
</script>

<div class="shell">
  <TitleBar />
  <div class="body">
    <ActivityBar />
    <Sidebar />
    <main class="editor">
      <TabBar />
      <Breadcrumbs />
      <div class="tab-content">
        {#if !activeTab}
          <div class="watermark">
            <span class="wm-icon"><Icon name="shield" size={88} sw={0.8} /></span>
            <div class="wm-title">piiscan</div>
            <div class="wm-sub">{t(store.lang, 'wm_sub')}</div>
            <div class="wm-hints">
              <div class="wm-hint"><Icon name="search" size={14} /> {t(store.lang, 'wm_hint_targets')}</div>
              <div class="wm-hint"><Icon name="play" size={14} /> {t(store.lang, 'wm_hint_scan')}</div>
              <div class="wm-hint"><Icon name="info" size={14} /> {t(store.lang, 'wm_hint_output')}</div>
            </div>
          </div>
        {:else if activeTab.kind === 'scan'}
          <ScanView />
        {:else if activeTab.kind === 'models'}
          <ModelsView />
        {:else if activeTab.kind === 'settings'}
          <SettingsView />
        {:else if activeTab.kind === 'result'}
          <ResultView result={(activeTab.payload as ScanResult | null) ?? null} />
        {:else if activeTab.kind === 'columns'}
          {#if colsTarget}
            <div class="row" style="margin-bottom:10px">
              <button class="btn btn-sm {colsSelected ? 'btn-primary' : ''}" onclick={toggleColsTarget}>
                <Icon name={colsSelected ? 'check' : 'plus'} size={12} />
                {t(store.lang, colsSelected ? 'remove_target_cols' : 'add_target_cols')}
              </button>
            </div>
          {/if}
          {#if columnsError}
            <div class="error-box">{columnsError}</div>
          {:else if columns.length === 0}
            <div class="dim">…</div>
          {:else}
            <table class="grid-table">
              <thead>
                <tr>
                  <th>#</th><th>{t(store.lang, 'name')}</th><th>{t(store.lang, 'col_type')}</th>
                  <th>{t(store.lang, 'col_null')}</th><th>PK</th><th>{t(store.lang, 'col_maxlen')}</th><th>{t(store.lang, 'col_comment')}</th>
                </tr>
              </thead>
              <tbody>
                {#each columns as col (col.position)}
                  <tr>
                    <td class="mono dim">{col.position}</td>
                    <td class="mono">{col.name}</td>
                    <td class="mono">{col.data_type}</td>
                    <td>{col.is_nullable ? '✓' : ''}</td>
                    <td class="dim">{#if col.is_primary_key}<Icon name="key" size={12} />{/if}</td>
                    <td class="mono">{col.max_length ?? '—'}</td>
                    <td class="dim">{col.comment ?? ''}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        {/if}
      </div>
      <OutputPanel />
    </main>
  </div>
  <StatusBar />
</div>