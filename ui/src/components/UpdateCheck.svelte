<script lang="ts">
  import { api } from '../lib/tauri';
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import type { ReleaseStatus } from '../lib/types';

  let status = $state<ReleaseStatus | null>(null);
  let error = $state<string | null>(null);
  let checking = $state(false);

  async function checkForUpdates(): Promise<void> {
    if (checking) return;
    checking = true;
    error = null;
    try {
      status = await api.checkForUpdates();
    } catch (e) {
      status = null;
      error = e instanceof Error ? e.message : String(e);
    } finally {
      checking = false;
    }
  }
</script>

<div class="update-settings">
  <p class="dim update-settings-note">{t(store.lang, 'update_settings_hint')}</p>
  <div class="row">
    <button
      class="btn btn-sm"
      type="button"
      onclick={() => void checkForUpdates()}
      disabled={checking}
    >
      {checking ? t(store.lang, 'checking_updates') : t(store.lang, 'check_updates')}
    </button>
  </div>
  {#if error}
    <p class="error-box" role="alert">{t(store.lang, 'update_check_failed')}: {error}</p>
  {/if}
  {#if status}
    <div class="update-status" role="status" aria-live="polite">
      <span class="mono">{t(store.lang, 'current_version')}: {status.current_version}</span>
      {#if status.update_available}
        <span>{t(store.lang, 'update_available')}: {status.latest_version}</span>
        <a href={status.release_url} target="_blank" rel="noopener noreferrer">
          {t(store.lang, 'open_release')}
        </a>
      {:else}
        <span>{t(store.lang, 'up_to_date')}: {status.latest_version}</span>
      {/if}
    </div>
  {/if}
</div>
