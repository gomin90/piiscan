<script lang="ts">
import { store, type TabKind } from '../lib/store.svelte';
import Icon from './Icon.svelte';

interface ColumnsPayload {
  connId: string;
  schema: string;
  table: string;
}

const kindIcon: Record<TabKind, string> = {
  columns: 'table',
  scan: 'search',
  models: 'chip',
  settings: 'sliders',
  result: 'chart',
};

const tab = $derived(store.activeTab);
const kindIconName = $derived(tab ? kindIcon[tab.kind] : 'table');

const crumbs = $derived.by(() => {
  const t = store.activeTab;
  if (!t) return [];
  if (t.kind === 'columns') {
    const p = t.payload as ColumnsPayload | undefined;
    if (p) return [p.schema, p.table];
    const parts = t.title.split('.');
    return parts.length === 2 ? parts : [t.title];
  }
  return [t.title];
});
</script>

{#if crumbs.length > 0}
  <div class="breadcrumbs">
    {#each crumbs as c, i}
      {#if i > 0}
        <span class="sep"><Icon name="chevron-right" size={12} /></span>
      {/if}
      <span class="crumb">
        {#if i === 0}
          <Icon name={kindIconName} size={14} />
        {/if}
        {c}
      </span>
    {/each}
  </div>
{/if}