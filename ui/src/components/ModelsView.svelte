<script lang="ts">
import { store } from '../lib/store.svelte';
import { api } from '../lib/tauri';
import { t } from '../lib/i18n';
import Badge from './Badge.svelte';
import ProgressBar from './ProgressBar.svelte';
import Icon from './Icon.svelte';
import type { CatalogModel, HubModel, InstalledModel } from '../lib/types';

let catalog = $state<CatalogModel[]>([]);
let installed = $state<InstalledModel[]>([]);
let hubQuery = $state('');
let hubResults = $state<HubModel[] | null>(null);

$effect(() => {
  void (async () => {
    try {
      catalog = await api.modelsCatalog();
      installed = await api.modelsInstalled();
    } catch (e) {
      store.error(e, 'models');
    }
  })();
});

function modelDownload(m: CatalogModel) {
  // DownloadProgress is keyed by file name; find any in-flight file of this model.
  for (const file of m.files) {
    const d = store.downloads[file];
    if (d) return d;
  }
  return null;
}

async function onDownload(m: CatalogModel): Promise<void> {
  try {
    store.info(`models_download → ${m.key}`);
    await api.modelsDownload(m.key);
    installed = await api.modelsInstalled();
  } catch (e) {
    store.error(e, 'models_download');
  }
}

async function onRemove(key: string): Promise<void> {
  try {
    const ok = await api.modelsRemove(key);
    store.info(`models_remove ${key} → ${ok}`);
    installed = await api.modelsInstalled();
  } catch (e) {
    store.error(e, 'models_remove');
  }
}

async function setActive(kind: 'judge' | 'ner', key: string): Promise<void> {
  const s = store.settings;
  if (!s) return;
  const next = { ...s, ...(kind === 'judge' ? { active_judge_model: key } : { active_ner_model: key }) };
  await store.saveSettings(next);
}

async function onSearch(): Promise<void> {
  if (!hubQuery.trim()) return;
  try {
    hubResults = await api.modelsSearch(hubQuery.trim());
  } catch (e) {
    store.error(e, 'models_search');
    hubResults = null;
  }
}

function fmtSize(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${(bytes / 1e6).toFixed(1)} MB`;
  return `${bytes} B`;
}

// catalog cards pre-combined with any in-flight download progress
const cards = $derived(catalog.map((m) => ({ m, dl: modelDownload(m) })));
</script>

<div>
  <h2 class="view-title">{t(store.lang, 'models')}</h2>

  <div class="section-title">{t(store.lang, 'catalog')}</div>
  <div class="card-grid">
    {#each cards as { m, dl } (m.key)}
      <div class="card">
        <div class="row" style="justify-content:space-between">
          <strong>{m.display_name}</strong>
          <span class="row">
            {#if m.recommended}<Badge text={t(store.lang, 'recommended')} tone="ok" />{/if}
            <Badge text={m.kind === 'ner_onnx' ? t(store.lang, 'ner_model') : t(store.lang, 'judge_llm')} tone="accent" />
          </span>
        </div>
        <div class="dim mt">{m.purpose_ko || m.purpose_en}</div>
        <div class="dim mono mt" style="font-size:11px">
          {m.size_hint} · {m.license} · min {m.min_ram_gb}GB · {m.languages.join(', ')}
        </div>
        {#if m.notes_ko}<div class="warn-box mt">{m.notes_ko}</div>{/if}
        {#if dl}
          <div class="mt">
            <ProgressBar
              value={dl.total > 0 ? (dl.downloaded / dl.total) * 100 : 0}
              label={`${t(store.lang, 'downloading')}: ${dl.file} (${fmtSize(dl.downloaded)}/${fmtSize(dl.total)})`}
            />
          </div>
        {:else}
          <div class="row mt">
            <button
              class="btn btn-primary btn-sm"
              disabled={!m.runnable}
              title={m.runnable ? undefined : t(store.lang, 'not_runnable')}
              onclick={() => void onDownload(m)}
            ><Icon name="download" size={12} /> {t(store.lang, 'download')}</button>
            <a href="https://huggingface.co/{m.repo}" target="_blank" rel="noreferrer">HF <Icon name="external-link" size={11} /></a>
          </div>
        {/if}
      </div>
    {/each}
  </div>  <div class="section-title">{t(store.lang, 'installed')}</div>
  {#if installed.length === 0}
    <div class="dim">{t(store.lang, 'no_models')}</div>
  {:else}
    <table class="grid-table">
      <thead>
        <tr><th>{t(store.lang, 'name')}</th><th>kind</th><th>size</th><th>{t(store.lang, 'download')}</th><th></th></tr>
      </thead>
      <tbody>
        {#each installed as im (im.key)}
          <tr>
            <td class="mono">{im.display_name}</td>
            <td><Badge text={im.kind === 'ner_onnx' ? 'NER' : 'JUDGE'} tone="accent" /></td>
            <td class="mono">{fmtSize(im.size_bytes)}</td>
            <td class="mono dim">{im.installed_at}</td>
            <td>
              <span class="row">
                <button class="btn btn-sm" onclick={() => void setActive('judge', im.key)}>
                  {t(store.lang, 'set_as_judge')}
                </button>
                <button class="btn btn-sm" onclick={() => void setActive('ner', im.key)}>
                  {t(store.lang, 'set_as_ner')}
                </button>
                <button class="btn btn-sm btn-danger" onclick={() => void onRemove(im.key)}>
                  {t(store.lang, 'remove')}
                </button>
              </span>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}

  <div class="section-title">{t(store.lang, 'hf_search')}</div>
  <div class="row">
    <input
      class="input"
      style="max-width:360px"
      placeholder={t(store.lang, 'search')}
      bind:value={hubQuery}
      onkeydown={(e) => e.key === 'Enter' && void onSearch()}
    />
    <button class="btn" onclick={() => void onSearch()}>{t(store.lang, 'search')}</button>
  </div>
  {#if hubResults}
    {#if hubResults.length === 0}
      <div class="dim mt">—</div>
    {:else}
      <table class="grid-table mt">
        <thead><tr><th>id</th><th>tag</th><th>downloads</th><th>likes</th><th></th></tr></thead>
        <tbody>
          {#each hubResults as hm (hm.id)}
            <tr>
              <td class="mono">{hm.id}</td>
              <td>{hm.pipeline_tag ?? '—'}</td>
              <td class="mono">{hm.downloads}</td>
              <td class="mono">{hm.likes}</td>
              <td class="dim">{t(store.lang, 'planned_v02')}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  {/if}
</div>