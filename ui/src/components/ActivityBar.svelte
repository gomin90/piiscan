<script lang="ts">
import { store, type ActivityView } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Icon from './Icon.svelte';

const items: { view: ActivityView; icon: string; label: string }[] = [
  { view: 'overview', icon: 'database', label: 'overview' },
  { view: 'connections', icon: 'folder', label: 'connections' },
  { view: 'scan', icon: 'search', label: 'scan' },
  { view: 'progress', icon: 'bolt', label: 'scan_progress' },
  { view: 'results', icon: 'chart', label: 'results' },
];
</script>

<nav class="activitybar" aria-label="Primary navigation">
  {#each items as item (item.view)}
    <button
      class="activity-btn {store.activity === item.view ? 'active' : ''}"
      title={t(store.lang, item.label)}
      aria-label={t(store.lang, item.label)}
      onclick={() => store.selectActivity(item.view)}
    >
      <Icon name={item.icon} size={20} />
      <span class="activity-label">{t(store.lang, item.label)}</span>
    </button>
  {/each}
  <span class="activity-spacer"></span>
  <button
    class="activity-btn {store.activity === 'settings' ? 'active' : ''}"
    title={t(store.lang, 'settings')}
    aria-label={t(store.lang, 'settings')}
    onclick={() => store.selectActivity('settings')}
  >
    <Icon name="gear" size={20} />
    <span class="activity-label">{t(store.lang, 'settings')}</span>
  </button>
</nav>