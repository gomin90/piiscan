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
import type { ColumnInfo, PersistentResultRef, ScanResult } from './lib/types';

interface ColumnsPayload {
  connId: string;
  schema: string;
  table: string;
}

let columns = $state<ColumnInfo[]>([]);
let columnsError = $state<string | null>(null);

const activeTab = $derived(store.activeTab);
const persistentRunId = $derived.by(() => {
  const payload = activeTab?.payload;
  if (payload && typeof payload === 'object' && 'runId' in payload) {
    return (payload as PersistentResultRef).runId;
  }
  return null;
});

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

<div class="shell app-shell">
  <TitleBar />
  <div class="body">
    <ActivityBar />
    <Sidebar />
    <main class="editor {activeTab ? 'has-tab' : 'is-overview'}">
      <TabBar />
      <Breadcrumbs />
      <div class="tab-content">
        {#if !activeTab}
          <section class="welcome" aria-labelledby="workspace-title">
            <div class="welcome-hero">
              <div class="hero-copy">
                <div class="eyebrow"><span class="eyebrow-dot"></span>{t(store.lang, 'app_name')} · {t(store.lang, 'status')}</div>
                <h1 id="workspace-title" class="welcome-title">{t(store.lang, 'app_name')}<span class="title-mark">.</span></h1>
                <p class="welcome-sub">{t(store.lang, 'wm_sub')}</p>
                <div class="hero-actions">
                  <button class="btn btn-primary" onclick={() => store.selectActivity('scan')}>
                    <Icon name="play" size={14} /> {t(store.lang, 'start_scan')}
                  </button>
                  <button class="btn btn-quiet" onclick={() => store.selectActivity('connections')}>
                    <Icon name="database" size={14} /> {t(store.lang, 'connections')}
                  </button>
                </div>
              </div>
              <div class="hero-art" aria-hidden="true">
                <span class="art-orbit art-orbit-one"></span>
                <span class="art-orbit art-orbit-two"></span>
                <span class="art-shield"><Icon name="shield" size={76} sw={0.85} /></span>
                <span class="art-spark art-spark-one"></span>
                <span class="art-spark art-spark-two"></span>
              </div>
            </div>

            <div class="welcome-metrics">
              <article class="metric-card">
                <span class="metric-label">{t(store.lang, 'connections')}</span>
                <strong class="metric-value">{store.connections.length.toString().padStart(2, '0')}</strong>
                <span class="metric-note">{store.activeConnection ? store.activeConnection.name : t(store.lang, 'no_connections')}</span>
              </article>
              <article class="metric-card metric-accent">
                <span class="metric-label">{t(store.lang, 'scan_targets')}</span>
                <strong class="metric-value">{store.scanTargets.length.toString().padStart(2, '0')}</strong>
                <span class="metric-note">{t(store.lang, 'add_target')}</span>
              </article>
              <article class="metric-card">
                <span class="metric-label">{t(store.lang, 'status')}</span>
                <strong class="metric-value metric-text">{store.progress ? t(store.lang, `status_${store.progress.status}`) : t(store.lang, 'idle')}</strong>
                <span class="metric-note">{store.progress ? `${store.progress.rows_scanned} ${t(store.lang, 'rows')}` : t(store.lang, 'wm_hint_scan')}</span>
              </article>
            </div>

            <div class="welcome-steps">
              <article class="step-card">
                <span class="step-number">01</span>
                <div><h3>{t(store.lang, 'scan_targets')}</h3><p>{t(store.lang, 'wm_hint_targets')}</p></div>
                <Icon name="search" size={18} />
              </article>
              <article class="step-card">
                <span class="step-number">02</span>
                <div><h3>{t(store.lang, 'scan')}</h3><p>{t(store.lang, 'wm_hint_scan')}</p></div>
                <Icon name="play" size={18} />
              </article>
              <article class="step-card">
                <span class="step-number">03</span>
                <div><h3>{t(store.lang, 'output')}</h3><p>{t(store.lang, 'wm_hint_output')}</p></div>
                <Icon name="info" size={18} />
              </article>
            </div>
          </section>
        {:else if activeTab.kind === 'scan'}
          <div class="view-frame"><ScanView /></div>
        {:else if activeTab.kind === 'settings'}
          <div class="view-frame"><SettingsView /></div>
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
              <div>
                <div class="section-kicker">{t(store.lang, 'explorer')}</div>
                <h2 class="view-title">{colsTarget}</h2>
              </div>
              {#if colsTarget}
                <button class="btn btn-sm {colsSelected ? 'btn-primary' : ''}" onclick={toggleColsTarget}>
                  <Icon name={colsSelected ? 'check' : 'plus'} size={12} />
                  {t(store.lang, colsSelected ? 'remove_target_cols' : 'add_target_cols')}
                </button>
              {/if}
            </div>
            {#if columnsError}
              <div class="error-box">{columnsError}</div>
            {:else if columns.length === 0}
              <div class="loading-state"><span class="loading-dot"></span><span class="dim">…</span></div>
            {:else}
              <div class="table-card">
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
              </div>
            {/if}
          </div>
        {/if}
      </div>
      <OutputPanel />
    </main>
  </div>
  <StatusBar />
</div>