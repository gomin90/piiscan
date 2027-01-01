<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';
</script>

<section class="side-section reports-section">
  <div class="sec-head"><span class="sec-title">{t(store.lang, 'saved_reports')}</span></div>
  <div class="sec-body compact-list">
    {#if store.savedReports.length === 0}
      <div class="dim">{t(store.lang, 'no_saved_reports')}</div>
    {:else}
      {#each store.savedReports.slice(0, 8) as report (`${report.runId}:${report.format}:${report.path}`)}
        <div class="list-row report-row">
          <button class="report-open" onclick={() => store.openReportForRun(report.runId)} title={report.path}>
            <Icon name="download" size={13} />
            <span><strong>{report.format}</strong><small>{report.runId}</small></span>
          </button>
          <button class="icon-btn danger" title={t(store.lang, 'remove')} aria-label={t(store.lang, 'remove')} onclick={() => store.removeSavedReport(report)}><Icon name="close" size={12} /></button>
        </div>
      {/each}
    {/if}
  </div>
</section>
