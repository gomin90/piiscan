<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import Icon from './Icon.svelte';
// Build-time version (ui/package.json); kept in lockstep with the Cargo
// workspace + tauri.conf versions at bump time.
import { version } from '../../package.json';

const p = $derived(store.progress);
const progressText = $derived(
  p
    ? `${p.tables_done}/${p.tables_total} ${t(store.lang, 'tables')} · ${p.rows_scanned} ${t(store.lang, 'rows')} · ${p.findings_total} ${t(store.lang, 'findings')}`
    : '',
);
</script>

<footer class="statusbar">
  {#if store.devMock}
    <span class="status-item mock" title={t(store.lang, 'dev_mock_hint')}>
      <Icon name="warning" size={12} /> {t(store.lang, 'dev_mock')}
    </span>
  {/if}
  {#if store.statusMessage}
    <span class="status-item msg-{store.statusMessage.kind}">
      <Icon
        name={store.statusMessage.kind === 'info' ? 'info' : store.statusMessage.kind === 'ok' ? 'check' : 'warning'}
        size={12}
      />
      {store.statusMessage.text}
    </span>
  {/if}
  {#if p && store.scanning}
    <span class="status-item mono">{progressText}</span>
  {/if}
  <span class="spacer"></span>
  {#if p}
    <span class="status-item mono">
      <Icon name="search" size={12} /> {p.rows_scanned} {t(store.lang, 'rows')} / {p.findings_total} {t(store.lang, 'findings')}
    </span>
  {/if}
  <span class="status-item">{t(store.lang, 'version')}: {version}</span>
  <span class="status-item">{store.lang.toUpperCase()}</span>
</footer>