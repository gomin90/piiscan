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
  <h2 class="view-title">{t(store.lang, 'settings')}</h2>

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
      <p class="dim" style="margin:0 0 10px">{t(store.lang, 'ai_status_hint')}</p>
      {#if store.aiStatus}
        <div class="row" style="flex-wrap:wrap;gap:8px">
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