<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';

const p = $derived(store.progress);
const progressText = $derived(
  p ? `${p.tables_done}/${p.tables_total} tables · ${p.rows_scanned} rows · ${p.findings_total} findings` : '',
);
</script>

<footer class="statusbar">
  {#if store.statusMessage}
    <span class="msg-{store.statusMessage.kind}">{store.statusMessage.text}</span>
  {/if}
  {#if p && store.scanning}
    <span class="mono">{progressText}</span>
  {/if}
  <span class="spacer"></span>
  <span>{t(store.lang, 'version')}: 0.1.0</span>
  <span>{store.lang.toUpperCase()}</span>
</footer>