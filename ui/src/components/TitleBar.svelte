<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
</script>

<header class="titlebar">
  <span class="app-name">{t(store.lang, 'app_name')}</span>
  <span class="conn-label">
    {#if store.activeConnection}
      {store.activeConnection.name} ({store.activeConnection.kind})
    {/if}
  </span>
</header>