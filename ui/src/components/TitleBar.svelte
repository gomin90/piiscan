<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Icon from './Icon.svelte';
</script>

<header class="titlebar">
  <div class="brand">
    <span class="logo"><Icon name="shield" size={19} /></span>
    <span class="app-name">{t(store.lang, 'app_name')}</span>
    <span class="brand-tag">{t(store.lang, 'brand_tag')}</span>
  </div>
  <span class="titlebar-spacer"></span>
  {#if store.activeConnection}
    <span class="conn-label"><span class="connection-dot"></span>{store.activeConnection.name} · {store.activeConnection.kind}</span>
  {:else}
    <span class="conn-label conn-empty">{t(store.lang, 'select_connection')}</span>
  {/if}
</header>