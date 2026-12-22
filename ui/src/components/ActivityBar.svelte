<script lang="ts">
import { store, type ActivityView } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Icon from './Icon.svelte';

const items: { view: ActivityView; icon: string; label: string }[] = [
  { view: 'connections', icon: 'database', label: 'connections' },
  { view: 'scan', icon: 'search', label: 'scan' },
  { view: 'models', icon: 'chip', label: 'models' },
  { view: 'results', icon: 'chart', label: 'results' },
];
</script>

<nav class="activitybar">
  {#each items as item (item.view)}
    <button
      class="activity-btn {store.activity === item.view ? 'active' : ''}"
      title={t(store.lang, item.label)}
      onclick={() => store.selectActivity(item.view)}
    >
      <Icon name={item.icon} size={22} />
    </button>
  {/each}
  <span class="activity-spacer"></span>
  <button
    class="activity-btn {store.activity === 'settings' ? 'active' : ''}"
    title={t(store.lang, 'settings')}
    onclick={() => store.selectActivity('settings')}
  >
    <Icon name="gear" size={22} />
  </button>
</nav>