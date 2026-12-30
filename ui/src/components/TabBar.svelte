<script lang="ts">
import { store, type TabKind } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Icon from './Icon.svelte';

const kindIcon: Record<TabKind, string> = {
  columns: 'table',
  scan: 'search',
  settings: 'gear',
  result: 'chart',
};
</script>

<div class="tabbar">
  {#each store.tabs as tab (tab.id)}
    <button
      class="tab {tab.id === store.activeTabId ? 'active' : ''}"
      title={tab.title}
      onclick={() => store.selectTab(tab.id)}
    >
      <span class="tab-icon"><Icon name={kindIcon[tab.kind]} size={14} /></span>
      <span class="tab-title">{tab.title}</span>
      <span
        class="tab-close"
        role="button"
        tabindex="0"
        title={t(store.lang, 'close')}
        onkeydown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            e.stopPropagation();
            store.closeTab(tab.id);
          }
        }}
        onclick={(e) => {
          e.stopPropagation();
          store.closeTab(tab.id);
        }}
      ><Icon name="close" size={12} /></span>
    </button>
  {/each}
</div>