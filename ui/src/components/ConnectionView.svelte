<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import { api } from '../lib/tauri';
import type { ConnectionConfig, TestResult } from '../lib/types';

let showForm = $state(false);
let form = $state<ConnectionConfig>(emptyForm());
let testResult = $state<TestResult | null>(null);
let testing = $state(false);

function emptyForm(): ConnectionConfig {
  return { name: '', kind: 'sqlite', database: '', host: '', port: 5432, username: '', password: '', sqlite_path: '' };
}

const isServer = $derived(form.kind !== 'sqlite');

async function onSave(): Promise<void> {
  const cfg: ConnectionConfig = {
    ...(form.id ? { id: form.id } : {}),
    name: form.name,
    kind: form.kind,
    database: form.database || undefined,
    ...(isServer
      ? { host: form.host, port: Number(form.port), username: form.username, password: form.password }
      : { sqlite_path: form.sqlite_path }),
  };
  const ok = await store.saveConnection(cfg);
  if (ok) {
    showForm = false;
    form = emptyForm();
    testResult = null;
  }
}

async function onTest(conn: ConnectionConfig): Promise<void> {
  if (!conn.id) return;
  testing = true;
  testResult = null;
  try {
    testResult = await api.connectionsTest(conn.id);
  } catch (e) {
    testResult = { ok: false, error: e instanceof Error ? e.message : String(e) };
  } finally {
    testing = false;
  }
}
</script>

<div class="side-section">
  <h3>{t(store.lang, 'connections')}</h3>
  {#if store.connections.length === 0}
    <div class="dim">{t(store.lang, 'no_connections')}</div>
  {/if}
  {#each store.connections as conn (conn.id ?? conn.name)}
    <div
      class="list-row"
      class:active={conn.id === store.activeConnectionId}
      onclick={() => store.selectConnection(conn.id ?? null)}
    >
      <span class="tree-name">💾 {conn.name}</span>
      <span class="spacer" style="flex:1"></span>
      <button
        class="btn btn-sm"
        disabled={testing || !conn.id}
        title={t(store.lang, 'test')}
        onclick={(e) => {
          e.stopPropagation();
          void onTest(conn);
        }}>⚡</button>
      <button
        class="btn btn-sm btn-danger"
        title={t(store.lang, 'remove')}
        onclick={(e) => {
          e.stopPropagation();
          if (conn.id) void store.removeConnection(conn.id);
        }}>✕</button>
    </div>
  {/each}
  <div class="row mt">
    <button class="btn" onclick={() => (showForm = !showForm)}>
      {showForm ? t(store.lang, 'cancel') : `+ ${t(store.lang, 'new_connection')}`}
    </button>
  </div>

  {#if testResult}
    <div class="card mt">
      {#if testResult.ok}
        <span class="badge badge-ok">{t(store.lang, 'test_ok')}</span>
      {:else}
        <span class="badge badge-error">{t(store.lang, 'test_failed')}</span>
      {/if}
      {#if testResult.error}<div class="error-box">{testResult.error}</div>{/if}
      {#if testResult.server_version}<div class="dim mono">{t(store.lang, 'version')}: {testResult.server_version}{#if testResult.latency_ms} ({testResult.latency_ms} ms){/if}</div>{/if}
    </div>
  {/if}

  {#if showForm}
    <div class="card mt">
      <label class="field">{t(store.lang, 'name')}
        <input class="input" bind:value={form.name} />
      </label>
      <label class="field">{t(store.lang, 'kind')}
        <select
          class="input"
          onchange={(e) => (form.kind = e.currentTarget.value as ConnectionConfig['kind'])}
        >
          <option value="sqlite" selected={form.kind === 'sqlite'}>SQLite</option>
          <option value="postgres" selected={form.kind === 'postgres'}>PostgreSQL</option>
          <option value="mysql" selected={form.kind === 'mysql'}>MySQL</option>
        </select>
      </label>
      {#if isServer}
        <label class="field">{t(store.lang, 'host')}
          <input class="input" bind:value={form.host} />
        </label>
        <label class="field">{t(store.lang, 'port')}
          <input class="input" type="number" value={form.port ?? ''}
            oninput={(e) => (form.port = Number(e.currentTarget.value))} />
        </label>
        <label class="field">{t(store.lang, 'user')}
          <input class="input" bind:value={form.username} />
        </label>
        <label class="field">{t(store.lang, 'password')}
          <input class="input" type="password" bind:value={form.password} autocomplete="new-password" />
        </label>
      {:else}
        <label class="field">{t(store.lang, 'path')}
          <input class="input" bind:value={form.sqlite_path} placeholder="/abs/path/db.sqlite" />
        </label>
      {/if}
      <label class="field">{t(store.lang, 'database')}
        <input class="input" bind:value={form.database} />
      </label>
      <div class="row">
        <button class="btn btn-primary" disabled={!form.name} onclick={() => void onSave()}>
          {t(store.lang, 'save')}
        </button>
      </div>
    </div>
  {/if}
</div>