<script lang="ts">
import { store, type TabKind } from '../lib/store.svelte';
import Icon from './Icon.svelte';

const kindIcon: Record<TabKind, string> = {
  columns: 'table',
  scan: 'search',
  models: 'chip',
  settings: 'sliders',
  result: 'chart',
};
</script>

<div class="tabbar">
  {#each store.tabs as tab (tab.id)}
    <button
      class="tab"
      class:active={tab.id === store.activeTabId}
      onclick={() => store.selectTab(tab.id)}
    >
      <span class="tab-icon"><Icon name={kindIcon[tab.kind]} size={14} /></span>
      <span>{tab.title}</span>
      <span
        class="tab-close"
        role="button"
        title="close"
        onclick={(e) => {
          e.stopPropagation();
          store.closeTab(tab.id);
        }}
      ><Icon name="close" size={12} /></span>
    </button>
  {/each}
</div>