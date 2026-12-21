<script lang="ts">
import { store, type ActivityView } from '../lib/store.svelte';
import { t } from '../lib/i18n';

const items: { view: ActivityView; icon: string; label: string }[] = [
  { view: 'connections', icon: '🗂', label: 'connections' },
  { view: 'scan', icon: '🔍', label: 'scan' },
  { view: 'models', icon: '🧠', label: 'models' },
  { view: 'settings', icon: '⚙️', label: 'settings' },
  { view: 'results', icon: '📊', label: 'results' },
];
</script>

<nav class="activitybar">
  {#each items as item (item.view)}
    <button
      class="activity-btn"
      class:active={store.activity === item.view}
      title={t(store.lang, item.label)}
      onclick={() => store.selectActivity(item.view)}
    >
      {item.icon}
    </button>
  {/each}
</nav>