<script lang="ts">
import { store } from '../lib/store.svelte';
</script>

<div class="tabbar">
  {#each store.tabs as tab (tab.id)}
    <button
      class="tab"
      class:active={tab.id === store.activeTabId}
      onclick={() => store.selectTab(tab.id)}
    >
      <span>{tab.title}</span>
      <span
        class="tab-close"
        role="button"
        title="close"
        onclick={(e) => {
          e.stopPropagation();
          store.closeTab(tab.id);
        }}
      >×</span>
    </button>
  {/each}
</div>