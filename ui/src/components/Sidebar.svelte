<script lang="ts">
  import ConnectionView from './ConnectionView.svelte';
  import ExplorerTree from './ExplorerTree.svelte';
  import ScanHistoryPanel from './ScanHistoryPanel.svelte';
  import SavedReportsPanel from './SavedReportsPanel.svelte';
</script>

<aside class="sidebar workbench-sidebar">
  <ConnectionView />
  <ExplorerTree />
  <ScanHistoryPanel />
  <SavedReportsPanel />
</aside>
