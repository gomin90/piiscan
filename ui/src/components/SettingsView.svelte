<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import type { Settings } from '../lib/types';

let draft = $state<Settings | null>(null);

// seed the editable draft from the last loaded settings
$effect(() => {
  const s = store.settings;
  if (s && !draft) draft = { ...s };
});

const dirty = $derived(
  draft !== null && store.settings !== null && JSON.stringify(draft) !== JSON.stringify(store.settings),
);

/** null-safe field setter (narrowing does not survive inline handlers) */
function set<K extends keyof Settings>(key: K, value: Settings[K]): void {
  if (draft) draft = { ...draft, [key]: value };
}

async function onSave(): Promise<void> {
  if (!draft) return;
  await store.saveSettings(draft);
}

function num(v: string): number {
  const n = Number(v);
  return Number.isFinite(n) ? n : 0;
}
</script>

<div>
  <h2 style="margin-top:0">{t(store.lang, 'settings')}</h2>

  {#if !draft}
    <div class="dim">…</div>
  {:else}
    <div class="row" style="max-width:640px">
      <label class="field" style="flex:1">{t(store.lang, 'language')}
        <select class="input" onchange={(e) => set('language', e.currentTarget.value === 'en' ? 'en' : 'ko')}>
          <option value="ko" selected={draft.language === 'ko'}>한국어</option>
          <option value="en" selected={draft.language === 'en'}>English</option>
        </select>
      </label>
    </div>

    <div class="section-title">{t(store.lang, 'scan_options')}</div>
    <div class="card" style="max-width:640px">
      <label class="field">{t(store.lang, 'batch_size')}
        <input class="input" type="number" min="1" value={draft.scan_batch_size}
          oninput={(e) => set('scan_batch_size', num(e.currentTarget.value))} />
      </label>
      <label class="field">{t(store.lang, 'max_rows')}
        <input class="input" type="number" min="0" value={draft.scan_max_rows}
          oninput={(e) => set('scan_max_rows', num(e.currentTarget.value))} />
      </label>
      <label class="field">{t(store.lang, 'sample_rate')}
        <input class="input" type="number" min="0" max="1" step="0.1" value={draft.scan_sample_rate}
          oninput={(e) => set('scan_sample_rate', num(e.currentTarget.value))} />
      </label>
    </div>

    <div class="section-title">{t(store.lang, 'retention')}</div>
    <div class="card" style="max-width:640px">
      <label class="field">{t(store.lang, 'keep_detail_hits')}
        <input class="input" type="number" min="0" value={draft.keep_detail_hits}
          oninput={(e) => set('keep_detail_hits', num(e.currentTarget.value))} />
      </label>
      <label class="field">{t(store.lang, 'keep_detail_samples')}
        <input class="input" type="number" min="0" value={draft.keep_detail_samples}
          oninput={(e) => set('keep_detail_samples', num(e.currentTarget.value))} />
      </label>
    </div>

    <div class="section-title">{t(store.lang, 'ai_options')}</div>
    <div class="card" style="max-width:640px">
      <label class="inline">
        <input type="checkbox" checked={draft.ai_enabled} onchange={(e) => set('ai_enabled', e.currentTarget.checked)} /> {t(store.lang, 'enabled')}
      </label>
      <label class="field">{t(store.lang, 'ai_review_mode')}
        <select class="input" onchange={(e) => set('ai_review_mode', e.currentTarget.value as Settings['ai_review_mode'])}>
          <option value="selective" selected={draft.ai_review_mode === 'selective'}>{t(store.lang, 'review_selective')}</option>
          <option value="all" selected={draft.ai_review_mode === 'all'}>{t(store.lang, 'review_all')}</option>
          <option value="none" selected={draft.ai_review_mode === 'none'}>{t(store.lang, 'review_none')}</option>
        </select>
      </label>
      <label class="field">{t(store.lang, 'ai_max_reviews')}
        <input class="input" type="number" min="0" value={draft.ai_max_reviews_per_run}
          oninput={(e) => set('ai_max_reviews_per_run', num(e.currentTarget.value))} />
      </label>
      <label class="field">{t(store.lang, 'ai_cell_batch')}
        <input class="input" type="number" min="1" value={draft.ai_cell_batch_size}
          oninput={(e) => set('ai_cell_batch_size', num(e.currentTarget.value))} />
      </label>
      <label class="field">{t(store.lang, 'active_judge')}
        <input class="input" value={draft.active_judge_model ?? ''} oninput={(e) => set('active_judge_model', e.currentTarget.value)} />
      </label>
      <label class="field">{t(store.lang, 'active_ner')}
        <input class="input" value={draft.active_ner_model ?? ''} oninput={(e) => set('active_ner_model', e.currentTarget.value)} />
      </label>
    </div>

    <div class="row mt">
      <button class="btn btn-primary" disabled={!dirty} onclick={() => void onSave()}>
        {t(store.lang, 'save')}
      </button>
      <button class="btn" onclick={() => store.settings && (draft = { ...store.settings })}>
        {t(store.lang, 'cancel')}
      </button>
    </div>

    <div class="section-title">{t(store.lang, 'ai_status')}</div>
    <div class="card" style="max-width:640px">
      {#if store.aiStatus}
        <div class="row">
          <span class="badge badge-{store.aiStatus.enabled ? 'ok' : 'dim'}">
            {store.aiStatus.enabled ? t(store.lang, 'enabled') : t(store.lang, 'disabled')}
          </span>
          <span class="mono dim">judge: {store.aiStatus.judge_backend}{store.aiStatus.judge_model ? ` / ${store.aiStatus.judge_model}` : ''}</span>
          <span class="mono dim">ner: {store.aiStatus.ner_backend}{store.aiStatus.ner_model ? ` / ${store.aiStatus.ner_model}` : ''}</span>
        </div>
        {#each store.aiStatus.notes as note}
          <div class="dim mt">• {note}</div>
        {/each}
      {:else}
        <div class="dim">…</div>
      {/if}
      <button class="btn btn-sm mt" onclick={() => void store.refreshAiStatus()}>
        {t(store.lang, 'refresh')}
      </button>
    </div>
  {/if}
</div>