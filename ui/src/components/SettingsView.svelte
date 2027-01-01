<script lang="ts">
import { store } from '../lib/store.svelte';
import { t } from '../lib/i18n';
import type { Settings } from '../lib/types';
import UpdateCheck from './UpdateCheck.svelte';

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

function nonNegativeInt(v: string): number {
  const n = Number(v);
  return Number.isFinite(n) ? Math.max(0, Math.trunc(n)) : 0;
}

function setBackend(value: string): void {
  set(
    'llm_backend',
    value === 'jevai'
      ? 'jevai'
      : value === 'byo'
        ? 'byo'
        : value === 'anthropic'
          ? 'anthropic'
          : value === 'alibaba'
            ? 'alibaba'
            : 'none',
  );
}

function apiPlaceholder(backend: string): string {
  if (backend === 'jevai') return 'https://api.typesafe.ai';
  if (backend === 'anthropic') return 'https://api.anthropic.com';
  if (backend === 'alibaba') {
    return 'https://workspace-id.region.maas.aliyuncs.com/compatible-mode/v1';
  }
  return 'http://127.0.0.1:8000/v1';
}

function modelPlaceholder(backend: string): string {
  if (backend === 'jevai') return 'jev-latest';
  if (backend === 'anthropic') return 'claude-sonnet-4-6';
  if (backend === 'alibaba') return 'qwen3.8-max';
  return 'model-id';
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

    <div class="section-title">{t(store.lang, 'appearance')}</div>
    <div class="card" style="max-width:640px">
      <label class="field">{t(store.lang, 'theme')}
        <select class="input" value={draft.theme ?? 'dark'}
          onchange={(e) => set('theme', e.currentTarget.value === 'light' ? 'light' : 'dark')}>
          <option value="dark">{t(store.lang, 'theme_dark')}</option>
          <option value="light">{t(store.lang, 'theme_light')}</option>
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
          oninput={(e) => set('keep_detail_hits', nonNegativeInt(e.currentTarget.value))} />
      </label>
      <label class="field">{t(store.lang, 'keep_detail_samples')}
        <input class="input" type="number" min="0" value={draft.keep_detail_samples}
          oninput={(e) => set('keep_detail_samples', nonNegativeInt(e.currentTarget.value))} />
      </label>
      <label class="field">{t(store.lang, 'sidecar_retention_days')}
        <input class="input" type="number" min="0" value={draft.sidecar_retention_days}
          oninput={(e) => set('sidecar_retention_days', nonNegativeInt(e.currentTarget.value))} />
      </label>
      <label class="field">{t(store.lang, 'sidecar_max_runs')}
        <input class="input" type="number" min="0" value={draft.sidecar_max_runs}
          oninput={(e) => set('sidecar_max_runs', nonNegativeInt(e.currentTarget.value))} />
      </label>
      <label class="field">{t(store.lang, 'sidecar_max_bytes')}
        <input class="input" type="number" min="0" value={draft.sidecar_max_bytes}
          oninput={(e) => set('sidecar_max_bytes', nonNegativeInt(e.currentTarget.value))} />
      </label>
      <p class="dim">{t(store.lang, 'sidecar_retention_hint')}</p>
    </div>

    <div class="section-title">{t(store.lang, 'external_llm')}</div>
    <div class="card" style="max-width:640px">
      <label class="field">{t(store.lang, 'llm_backend')}
        <select class="input" value={draft.llm_backend ?? 'none'}
          onchange={(e) => setBackend(e.currentTarget.value)}>
          <option value="none">{t(store.lang, 'llm_backend_none')}</option>
          <option value="jevai">{t(store.lang, 'llm_backend_jevai')}</option>
          <option value="byo">{t(store.lang, 'llm_backend_byo')}</option>
          <option value="anthropic">{t(store.lang, 'llm_backend_anthropic')}</option>
          <option value="alibaba">{t(store.lang, 'llm_backend_alibaba')}</option>
        </select>
      </label>
      <label class="field">{t(store.lang, 'llm_base_url')}
        <input class="input" type="text" value={draft.llm_base_url ?? ''}
          placeholder={apiPlaceholder(draft.llm_backend ?? 'none')}
          oninput={(e) => set('llm_base_url', e.currentTarget.value)} />
      </label>
      <label class="field">{t(store.lang, 'llm_model')}
        <input class="input" type="text" value={draft.llm_model ?? ''}
          placeholder={modelPlaceholder(draft.llm_backend ?? 'none')}
          oninput={(e) => set('llm_model', e.currentTarget.value)} />
      </label>
      {#if draft.llm_backend === 'jevai'}
        <p class="dim">{t(store.lang, 'jev_api_hint')}</p>
      {:else if draft.llm_backend === 'byo'}
        <p class="dim">{t(store.lang, 'byo_api_hint')}</p>
      {:else if draft.llm_backend === 'anthropic'}
        <p class="dim">{t(store.lang, 'anthropic_api_hint')}</p>
      {:else if draft.llm_backend === 'alibaba'}
        <p class="dim">{t(store.lang, 'alibaba_api_hint')}</p>
      {/if}
      <p class="dim">{t(store.lang, 'llm_api_key_hint')}</p>
      <p class="dim">{t(store.lang, 'llm_privacy_hint')}</p>
    </div>

    <div class="section-title">{t(store.lang, 'provider_connections')}</div>
    <div class="card" style="max-width:640px">
      <p class="dim">{t(store.lang, 'provider_scope_hint')}</p>
      <div class="dim mt">
        <a href="https://docs.aws.amazon.com/bedrock/latest/userguide/evaluation-judge.html" target="_blank" rel="noreferrer">AWS Bedrock Evaluations</a>
        · <a href="https://llama.meta.com/llama/docs/model-cards-and-prompt-formats/llama-guard-4/" target="_blank" rel="noreferrer">Meta Llama Guard 4</a>
        · <a href="https://www.alibabacloud.com/help/en/model-studio/model-evaluation-overview.html" target="_blank" rel="noreferrer">Alibaba Model Evaluation</a>
      </div>
      <div class="dim mt">
        <a href="https://docs.mistral.ai/studio/safety-moderation/quickstarts.html" target="_blank" rel="noreferrer">Mistral Moderation 2603</a>
        · <a href="https://learn.microsoft.com/en-us/azure/ai-services/content-safety/overview" target="_blank" rel="noreferrer">Azure AI Content Safety</a>
        · <a href="https://www.alibabacloud.com/help/en/model-studio/model-list-text-generation.html" target="_blank" rel="noreferrer">Qwen3Guard 확인</a>
      </div>
    </div>

    <div class="section-title">{t(store.lang, 'update_settings')}</div>
    <div class="card" style="max-width:640px">
      <UpdateCheck />
    </div>

    <div class="row mt">
      <button class="btn btn-primary" disabled={!dirty} onclick={() => void onSave()}>
        {t(store.lang, 'save')}
      </button>
      <button class="btn" onclick={() => store.settings && (draft = { ...store.settings })}>
        {t(store.lang, 'cancel')}
      </button>
    </div>

  {/if}
</div>