<script lang="ts">
import { store } from '../lib/store.svelte';
import { api } from '../lib/tauri';
import { t } from '../lib/i18n';
import Badge from './Badge.svelte';
import ProgressBar from './ProgressBar.svelte';
import Icon from './Icon.svelte';
import type { CatalogModel, HubFileInfo, HubModel, InstalledModel } from '../lib/types';

let catalog = $state<CatalogModel[]>([]);
let installed = $state<InstalledModel[]>([]);
let hubQuery = $state('');
let hubResults = $state<HubModel[] | null>(null);
// In-view tabs: catalog / installed / HF search. Keeps every section one
// click away at any window height instead of one long blind scroll column.
let modelsTab = $state<'catalog' | 'installed' | 'search'>('catalog');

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

// ---- HF search-result download picker (arbitrary repos) ----
let pickerRepo = $state<string | null>(null);
let pickerFiles = $state<HubFileInfo[] | null>(null);
let pickerSel = $state<string[]>([]);
let pickerKind = $state<'ner_onnx' | 'judge_gguf'>('ner_onnx');
let pickerLoading = $state(false);

async function openPicker(repo: string): Promise<void> {
  pickerRepo = repo;
  pickerFiles = null;
  pickerSel = [];
  pickerLoading = true;
  try {
    pickerFiles = await api.modelsHfFiles(repo);
  } catch (e) {
    store.error(e, 'models_hf_files');
    pickerRepo = null;
  } finally {
    pickerLoading = false;
  }
}

function closePicker(): void {
  pickerRepo = null;
  pickerFiles = null;
  pickerSel = [];
}

function toggleFile(f: string): void {
  pickerSel = pickerSel.includes(f) ? pickerSel.filter((x) => x !== f) : [...pickerSel, f];
}

const pickerTotal = $derived(
  (pickerFiles ?? [])
    .filter((f) => pickerSel.includes(f.rfilename))
    .reduce((s, f) => s + (f.size ?? 0), 0),
);

async function downloadPicked(): Promise<void> {
  if (!pickerRepo || pickerSel.length === 0) return;
  try {
    store.info(`models_download_repo → ${pickerRepo}`);
    const fallback = pickerRepo.split('/').pop() ?? pickerRepo;
    await api.modelsDownloadRepo({
      repo: pickerRepo,
      files: pickerSel,
      kind: pickerKind,
      displayName: fallback,
    });
    installed = await api.modelsInstalled();
    store.info(`installed: ${pickerRepo}`);
    closePicker();
  } catch (e) {
    store.error(e, 'models_download_repo');
  }
}

function fmtDt(iso: string): string {
  const d = new Date(iso);
  if (isNaN(d.getTime())) return iso;
  return d.toLocaleString(store.lang === 'ko' ? 'ko-KR' : 'en-US', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

function fmtSize(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${(bytes / 1e6).toFixed(1)} MB`;
  return `${bytes} B`;
}

// catalog cards pre-combined with any in-flight download progress
const cards = $derived(catalog.map((m) => ({ m, dl: modelDownload(m) })));
// keys present in the local manifest, so catalog cards can show "installed"
const installedKeys = $derived(new Set(installed.map((x) => x.key)));
</script>

<div>
  <h2 class="view-title">{t(store.lang, 'models')}</h2>

  <div class="panel-tabs view-tabs">
    <button class="panel-tab {modelsTab === 'catalog' ? 'active' : ''}" onclick={() => (modelsTab = 'catalog')}>
      {t(store.lang, 'catalog')} <span class="dim">({catalog.length})</span>
    </button>
    <button class="panel-tab {modelsTab === 'installed' ? 'active' : ''}" onclick={() => (modelsTab = 'installed')}>
      {t(store.lang, 'installed')} <span class="dim">({installed.length})</span>
    </button>
    <button class="panel-tab {modelsTab === 'search' ? 'active' : ''}" onclick={() => (modelsTab = 'search')}>
      {t(store.lang, 'hf_search')}
    </button>
  </div>

  {#if modelsTab === 'catalog'}
  <div class="card-grid">
    {#each cards as { m, dl } (m.key)}
      <div class="card">
        <div class="row" style="justify-content:space-between">
          <strong>{m.display_name}</strong>
          <span class="row">
            {#if installedKeys.has(m.key)}<Badge text={t(store.lang, 'installed_badge')} tone="ok" />{/if}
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
          <div class="row mt card-foot">
            <button
              class="btn btn-primary btn-sm"
              disabled={!m.runnable || installedKeys.has(m.key)}
              title={!m.runnable ? t(store.lang, 'not_runnable') : installedKeys.has(m.key) ? t(store.lang, 'installed_badge') : undefined}
              onclick={() => void onDownload(m)}
            ><Icon name={installedKeys.has(m.key) ? 'check' : 'download'} size={12} /> {installedKeys.has(m.key) ? t(store.lang, 'installed_badge') : t(store.lang, 'download')}</button>
            <a href="https://huggingface.co/{m.repo}" target="_blank" rel="noreferrer">HF <Icon name="external-link" size={11} /></a>
          </div>
        {/if}
      </div>
    {/each}
  </div>
  {/if}

  {#if modelsTab === 'installed'}
  {#if installed.length === 0}
    <div class="dim">{t(store.lang, 'no_models')}</div>
  {:else}
    <table class="grid-table">
      <thead>
        <tr><th>{t(store.lang, 'name')}</th><th>{t(store.lang, 'kind')}</th><th>{t(store.lang, 'size')}</th><th>{t(store.lang, 'installed_at')}</th><th></th></tr>
      </thead>
      <tbody>
        {#each installed as im (im.key)}
          <tr>
            <td class="mono">
              {im.display_name}
              {#if store.settings?.active_judge_model === im.key || store.settings?.active_ner_model === im.key}
                <Badge text={t(store.lang, 'in_use')} tone="ok" />
              {/if}
            </td>
            <td><Badge text={im.kind === 'ner_onnx' ? 'NER' : 'JUDGE'} tone="accent" /></td>
            <td class="mono">{fmtSize(im.size_bytes)}</td>
            <td class="mono dim">{fmtDt(im.installed_at)}</td>
            <td>
              <span class="row">
                <button class="btn btn-sm" disabled title={t(store.lang, 'ai_not_supported')} onclick={() => void setActive('judge', im.key)}>
                  {t(store.lang, 'set_as_judge')}
                </button>
                <button class="btn btn-sm" disabled title={t(store.lang, 'ai_not_supported')} onclick={() => void setActive('ner', im.key)}>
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
  {/if}

  {#if modelsTab === 'search'}
  <div class="row">
    <input
      class="input"
      style="max-width:360px"
      placeholder={t(store.lang, 'search_ph')}
      bind:value={hubQuery}
      onkeydown={(e) => e.key === 'Enter' && void onSearch()}
    />
    <button class="btn btn-primary" onclick={() => void onSearch()}>{t(store.lang, 'search')}</button>
  </div>
  {#if hubResults}
    {#if hubResults.length === 0}
      <div class="dim mt">—</div>
    {:else}
      <table class="grid-table mt">
        <thead><tr><th>{t(store.lang, 'model_id')}</th><th>{t(store.lang, 'task')}</th><th>{t(store.lang, 'downloads_n')}</th><th>{t(store.lang, 'likes')}</th><th></th></tr></thead>
        <tbody>
          {#each hubResults as hm (hm.id)}
            <tr>
              <td class="mono">
                {hm.id}
                {#if installed.some((x) => x.repo === hm.id)}
                  <Badge text={t(store.lang, 'installed_badge')} tone="ok" />
                {/if}
              </td>
              <td>{hm.pipeline_tag ?? '—'}</td>
              <td class="mono">{hm.downloads.toLocaleString()}</td>
              <td class="mono">{hm.likes}</td>
              <td>
                <button class="btn btn-sm" onclick={() => void openPicker(hm.id)}>
                  <Icon name="folder" size={12} /> {t(store.lang, 'files')}
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  {/if}

  {#if pickerRepo}
    <div class="card mt">
      <div class="row" style="justify-content:space-between">
        <strong class="mono">{pickerRepo}</strong>
        <button class="btn btn-sm" onclick={closePicker} title={t(store.lang, 'close')}>
          <Icon name="close" size={12} />
        </button>
      </div>
      {#if pickerLoading}
        <div class="dim mt">…</div>
      {:else if pickerFiles}
        <div class="mt" style="max-height:240px;overflow:auto">
          {#each [...pickerFiles].sort((a, b) => (a.size ?? 0) - (b.size ?? 0)) as f (f.rfilename)}
            <label class="row" style="gap:6px;cursor:pointer">
              <input
                type="checkbox"
                checked={pickerSel.includes(f.rfilename)}
                onchange={() => toggleFile(f.rfilename)}
              />
              <span class="mono" style="font-size:11px">{f.rfilename}</span>
              <span class="dim mono" style="font-size:11px;margin-left:auto">{fmtSize(f.size ?? 0)}</span>
            </label>
          {/each}
        </div>
        <div class="row mt" style="gap:8px;flex-wrap:wrap">
          <select class="input" bind:value={pickerKind}>
            <option value="ner_onnx">{t(store.lang, 'ner_model')}</option>
            <option value="judge_gguf">{t(store.lang, 'judge_llm')}</option>
          </select>
          <span class="dim">{pickerSel.length} {t(store.lang, 'files_unit')} · {fmtSize(pickerTotal)}</span>
          <button
            class="btn btn-primary btn-sm"
            disabled={pickerSel.length === 0}
            onclick={() => void downloadPicked()}
          >
            <Icon name="download" size={12} /> {t(store.lang, 'download_selected')}
          </button>
        </div>
        {#each Object.entries(store.downloads) as [file, d] (file)}
          <div class="mt">
            <ProgressBar
              value={d.total > 0 ? (d.downloaded / d.total) * 100 : 0}
              label={`${t(store.lang, 'downloading')}: ${d.file} (${fmtSize(d.downloaded)}/${fmtSize(d.total ?? 0)})`}
            />
          </div>
        {/each}
      {/if}
    </div>
  {/if}
  {/if}
</div>