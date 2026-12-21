<script lang="ts">
let { text, tone = 'dim' }: { text: string; tone?: 'dim' | 'accent' | 'ok' | 'warn' | 'error' } =
  $props();
</script>

<span class="badge badge-{tone}">{text}</span>

<style>
</style>