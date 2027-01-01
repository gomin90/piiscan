<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';

  function selectConnection(event: Event): void {
    const value = (event.currentTarget as HTMLSelectElement).value;
    store.selectConnection(value || null);
  }
</script>

<header class="titlebar workbench-toolbar">
  <div class="brand titlebar-drag">
    <span class="logo"><Icon name="shield" size={18} /></span>
    <span class="app-name">{t(store.lang, 'app_name')}</span>
    <span class="brand-tag">{t(store.lang, 'brand_tag')}</span>
  </div>

  <label class="connection-picker" title={t(store.lang, 'select_connection')}>
    <Icon name="database" size={13} />
    <select
      aria-label={t(store.lang, 'select_connection')}
      value={store.activeConnectionId ?? ''}
      onchange={selectConnection}
    >
      <option value="">{t(store.lang, 'select_connection')}</option>
      {#each store.connections as connection (connection.id)}
        <option value={connection.id ?? ''}>{connection.name} · {connection.kind}</option>
      {/each}
    </select>
  </label>

  <div class="toolbar-actions">
    <button class="btn btn-sm" onclick={() => store.selectActivity('scan')}>
      <Icon name="plus" size={13} /> {t(store.lang, 'new_scan')}
    </button>
    <button class="btn btn-sm btn-primary" disabled={store.scanning || store.scanStartPending} onclick={() => void store.runFromToolbar()}>
      <Icon name="play" size={13} /> {t(store.lang, 'run')}
    </button>
    <button class="btn btn-sm btn-danger" disabled={!store.scanning} onclick={() => void store.cancelScan()}>
      <Icon name="stop" size={13} /> {t(store.lang, 'stop_scan')}
    </button>
    <button class="btn btn-sm" onclick={() => store.openReport()}>
      <Icon name="chart" size={13} /> {t(store.lang, 'report')}
    </button>
    <button class="btn btn-sm" onclick={() => store.openExport()}>
      <Icon name="download" size={13} /> {t(store.lang, 'export')}
    </button>
    <button class="btn btn-sm btn-quiet" onclick={() => store.selectActivity('settings')}>
      <Icon name="gear" size={13} /> {t(store.lang, 'settings')}
    </button>
    <button class="icon-btn command-hint" title={t(store.lang, 'command_palette_hint')} aria-label={t(store.lang, 'command_palette_hint')} onclick={() => store.requestCommandPalette()}>
      <Icon name="search" size={14} />
    </button>
  </div>
</header>
