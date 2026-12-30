<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import { api } from '../lib/tauri';
import Icon from './Icon.svelte';
import Badge from './Badge.svelte';
import type { ConnectionConfig, TestResult } from '../lib/types';

let showForm = $state(false);
let form = $state<ConnectionConfig>(emptyForm());
let testResult = $state<TestResult | null>(null);
let testing = $state(false);
// edit mode: null = creating new, otherwise the connection id being edited
let editingId = $state<string | null>(null);
let editingHasPassword = $state(false);

type Row = (typeof store.connections)[number];

function emptyForm(): ConnectionConfig {
  return { name: '', kind: 'sqlite', database: '', host: '', port: 5432, username: '', password: '', sqlite_path: '' };
}

function resetForm(): void {
  showForm = false;
  form = emptyForm();
  editingId = null;
  testResult = null;
}

// prefill from the redacted summary (password never crosses IPC — blank in
// edit mode means "keep the existing stored secret")
function startEdit(row: Row): void {
  form = {
    id: row.id,
    name: row.name,
    kind: row.kind,
    host: row.host ?? '',
    port: row.port ?? 5432,
    username: row.username ?? '',
    password: '',
    database: row.database ?? '',
    sqlite_path: row.sqlite_path ?? '',
  };
  editingId = row.id ?? null;
  editingHasPassword = row.has_password === true;
  showForm = true;
}

const isServer = $derived(form.kind !== 'sqlite');

async function onSave(): Promise<void> {
  const cfg: ConnectionConfig = {
    ...(form.id ? { id: form.id } : {}),
    name: form.name,
    kind: form.kind,
    database: form.database || undefined,
    ...(isServer
      ? {
          host: form.host,
          port: Number(form.port),
          username: form.username,
          // blank in edit mode = keep existing stored secret
          password: form.password || undefined,
        }
      : { sqlite_path: form.sqlite_path }),
  };
  const ok = await store.saveConnection(cfg);
  if (ok) {
    resetForm();
  }
}

async function onTest(conn: ConnectionConfig): Promise<void> {
  if (!conn.id) return;
  // No stored credential would just produce a cryptic server auth error —
  // surface the real cause first.
  if (conn.kind !== 'sqlite' && conn.has_password === false) {
    testResult = { ok: false, error: t(store.lang, 'no_stored_password') };
    return;
  }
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
  <div class="sec-head">
    <span class="sec-title">{t(store.lang, 'connections')}</span>
    <span class="sec-actions">
      <button
        class="icon-btn"
        title={t(store.lang, 'new_connection')}
        onclick={() => {
          if (!showForm) {
            form = emptyForm();
            editingId = null;
          }
          showForm = !showForm;
        }}
      >
        <Icon name="plus" size={14} />
      </button>
      <button
        class="icon-btn"
        title={t(store.lang, 'refresh')}
        onclick={() => void store.refreshConnections()}
      >
        <Icon name="refresh" size={14} />
      </button>
    </span>
  </div>

  <div class="sec-body">
    {#if store.connections.length === 0}
      <div class="dim">{t(store.lang, 'no_connections')}</div>
    {/if}
    {#each store.connections as conn (conn.id ?? conn.name)}
      <div
        class="list-row {conn.id === store.activeConnectionId ? 'active' : ''}"
        role="button"
        tabindex="0"
        onkeydown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            store.selectConnection(conn.id ?? null);
          }
        }}
        onclick={() => store.selectConnection(conn.id ?? null)}
      >
        <Icon name="database" size={14} />
        <span class="tree-name">{conn.name}</span>
        {#if conn.kind !== 'sqlite' && conn.has_password === false}
          <Badge text={t(store.lang, 'no_password_badge')} tone="warn" />
        {/if}
        <span class="row-actions">
          <button
            class="icon-btn"
            title={t(store.lang, 'edit_connection')}
            onclick={(e) => {
              e.stopPropagation();
              startEdit(conn);
            }}><Icon name="pencil" size={13} /></button>
          <button
            class="icon-btn"
            disabled={testing || !conn.id}
            title={t(store.lang, 'test')}
            onclick={(e) => {
              e.stopPropagation();
              void onTest(conn);
            }}><Icon name="bolt" size={13} /></button>
          <button
            class="icon-btn danger"
            title={t(store.lang, 'remove')}
            onclick={(e) => {
              e.stopPropagation();
              if (conn.id) void store.removeConnection(conn.id);
            }}><Icon name="trash" size={13} /></button>
        </span>
      </div>
    {/each}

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
        <div class="section-title">{t(store.lang, editingId ? 'edit_connection' : 'new_connection')}</div>
        {#if editingId && isServer && !editingHasPassword}
          <div class="warn-box">{t(store.lang, 'no_stored_password')}</div>
        {/if}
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
            <input
              class="input"
              type="password"
              bind:value={form.password}
              autocomplete="new-password"
              placeholder={editingId ? t(store.lang, 'keep_password_hint') : ''}
            />
          </label>
          <div class="warn-box">{t(store.lang, 'password_storage_hint')}</div>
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
          <button class="btn" onclick={resetForm}>
            {t(store.lang, 'cancel')}
          </button>
        </div>
      </div>
    {/if}
  </div>
</div>