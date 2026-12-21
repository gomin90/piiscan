<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Icon from './Icon.svelte';
</script>

<header class="titlebar">
  <span class="logo"><Icon name="shield" size={18} /></span>
  <span class="app-name">{t(store.lang, 'app_name')}</span>
  {#if store.activeConnection}
    <span class="conn-label">{store.activeConnection.name} · {store.activeConnection.kind}</span>
  {/if}
</header>