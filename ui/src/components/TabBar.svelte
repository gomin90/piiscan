<script lang="ts">
import { store, type TabKind } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Icon from './Icon.svelte';

const kindIcon: Record<TabKind, string> = {
  overview: 'database',
  columns: 'table',
  scan: 'search',
  settings: 'gear',
  result: 'chart',
  progress: 'bolt',
  report: 'download',
};
</script>

<div class="tabbar" role="tablist" aria-label={t(store.lang, 'workbench')}>
  {#each store.tabs as tab (tab.id)}
    <div class="tab {tab.id === store.activeTabId ? 'active' : ''}" role="presentation">
      <button
        class="tab-select"
        role="tab"
        aria-selected={tab.id === store.activeTabId}
        title={tab.title}
        onclick={() => store.selectTab(tab.id)}
      >
        <span class="tab-icon"><Icon name={kindIcon[tab.kind]} size={14} /></span>
        <span class="tab-title">{tab.title}</span>
      </button>
      <button
        class="tab-close"
        type="button"
        title={t(store.lang, 'close')}
        aria-label={`${t(store.lang, 'close')}: ${tab.title}`}
        onclick={() => store.closeTab(tab.id)}
      ><Icon name="close" size={12} /></button>
    </div>
  {/each}
</div>
