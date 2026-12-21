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
</script>

<div class="shell">
  <TitleBar />
  <div class="body">
    <ActivityBar />
    <Sidebar />
    <main class="editor">
      <TabBar />
      <div class="tab-content">
        {#if !activeTab}
          <div class="empty-hint">piiscan</div>
        {:else if activeTab.kind === 'scan'}
          <ScanView />
        {:else if activeTab.kind === 'models'}
          <ModelsView />
        {:else if activeTab.kind === 'settings'}
          <SettingsView />
        {:else if activeTab.kind === 'result'}
          <ResultView result={(activeTab.payload as ScanResult | null) ?? null} />
        {:else if activeTab.kind === 'columns'}
          {#if columnsError}
            <div class="error-box">{columnsError}</div>
          {:else if columns.length === 0}
            <div class="dim">…</div>
          {:else}
            <table class="grid-table">
              <thead>
                <tr>
                  <th>#</th><th>{t(store.lang, 'name')}</th><th>type</th>
                  <th>null</th><th>PK</th><th>max_len</th><th>comment</th>
                </tr>
              </thead>
              <tbody>
                {#each columns as col (col.position)}
                  <tr>
                    <td class="mono dim">{col.position}</td>
                    <td class="mono">{col.name}</td>
                    <td class="mono">{col.data_type}</td>
                    <td>{col.is_nullable ? '✓' : ''}</td>
                    <td>{col.is_primary_key ? '🔑' : ''}</td>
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