<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';

  let query = $state('');
  let activeIndex = $state(0);
  let input = $state<HTMLInputElement | null>(null);

  interface PaletteAction {
    id: string;
    label: string;
    hint?: string;
    run: () => void;
  }

  const actions = $derived<PaletteAction[]>([
    { id: 'overview', label: t(store.lang, 'overview'), run: () => store.selectActivity('overview') },
    { id: 'scan', label: t(store.lang, 'scan_configuration'), run: () => store.selectActivity('scan') },
    { id: 'progress', label: t(store.lang, 'scan_progress'), run: () => store.selectActivity('progress') },
    { id: 'results', label: t(store.lang, 'scan_results'), run: () => store.openResults() },
    { id: 'report', label: t(store.lang, 'report'), run: () => store.openReport() },
    { id: 'settings', label: t(store.lang, 'settings'), run: () => store.selectActivity('settings') },
    { id: 'run', label: t(store.lang, 'run'), hint: t(store.lang, 'run_shortcut'), run: () => void store.runFromToolbar() },
    { id: 'stop', label: t(store.lang, 'stop_scan'), run: () => void store.cancelScan() },
    { id: 'history', label: t(store.lang, 'refresh_history'), run: () => void store.refreshRunHistory(0) },
    { id: 'output', label: t(store.lang, 'toggle_output'), run: () => store.toggleOutput() },
  ]);

  const filtered = $derived(actions.filter((action) => action.label.toLowerCase().includes(query.trim().toLowerCase())));

  function isEditable(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    return target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT' || target.isContentEditable;
  }

  function close(): void {
    store.commandPaletteOpen = false;
    query = '';
  }

  function execute(action: PaletteAction): void {
    close();
    action.run();
  }

  function onPaletteKeydown(event: KeyboardEvent): void {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      if (filtered.length === 0) return;
      const delta = event.key === 'ArrowDown' ? 1 : -1;
      activeIndex = (activeIndex + delta + filtered.length) % filtered.length;
      return;
    }
    if (event.key === 'Enter') {
      event.preventDefault();
      const action = filtered[activeIndex];
      if (action) execute(action);
    }
  }

  function onKeydown(event: KeyboardEvent): void {
    const mod = event.metaKey || event.ctrlKey;
    if (mod && event.key.toLowerCase() === 'k') {
      event.preventDefault();
      store.commandPaletteOpen = !store.commandPaletteOpen;
      return;
    }
    if (event.key === 'Escape') {
      if (store.commandPaletteOpen) {
        event.preventDefault();
        close();
      }
      return;
    }
    if (isEditable(event.target)) return;
    if (mod && event.key === 'Enter') {
      event.preventDefault();
      void store.runFromToolbar();
      return;
    }
    if (mod && event.key === ',') {
      event.preventDefault();
      store.selectActivity('settings');
      return;
    }
    if (event.altKey && /^\d$/.test(event.key)) {
      const index = Number(event.key) - 1;
      if (store.tabs[index]) {
        event.preventDefault();
        store.selectTab(store.tabs[index].id);
      }
      return;
    }
    if (event.altKey && (event.key === 'ArrowRight' || event.key === 'ArrowLeft')) {
      if (store.tabs.length === 0) return;
      event.preventDefault();
      const current = Math.max(0, store.tabs.findIndex((tab) => tab.id === store.activeTabId));
      const delta = event.key === 'ArrowRight' ? 1 : -1;
      const next = (current + delta + store.tabs.length) % store.tabs.length;
      store.selectTab(store.tabs[next].id);
    }
  }

  $effect(() => {
    if (!store.commandPaletteOpen) return;
    query = '';
    activeIndex = 0;
    setTimeout(() => input?.focus(), 0);
  });

  onMount(() => window.addEventListener('keydown', onKeydown));
  onDestroy(() => window.removeEventListener('keydown', onKeydown));
</script>

{#if store.commandPaletteOpen}
  <div class="palette-backdrop" role="presentation" onclick={(event) => { if (event.target === event.currentTarget) close(); }}>
    <div class="command-palette" role="dialog" aria-modal="true" aria-label={t(store.lang, 'command_palette')}>
      <div class="palette-input-row"><Icon name="search" size={16} /><input bind:this={input} value={query} class="palette-input" placeholder={t(store.lang, 'command_palette_placeholder')} aria-label={t(store.lang, 'command_palette')} oninput={(event) => { query = event.currentTarget.value; activeIndex = 0; }} onkeydown={onPaletteKeydown} /></div>
      <div class="palette-results">
        {#each filtered as action, index (action.id)}
          <button class="palette-action {index === activeIndex ? 'active' : ''}" onmouseenter={() => { activeIndex = index; }} onclick={() => execute(action)}>
            <span>{action.label}</span>{#if action.hint}<kbd>{action.hint}</kbd>{/if}
          </button>
        {:else}
          <div class="dim palette-empty">{t(store.lang, 'no_commands')}</div>
        {/each}
      </div>
      <div class="palette-footer dim">{t(store.lang, 'palette_footer')}</div>
    </div>
  </div>
{/if}
