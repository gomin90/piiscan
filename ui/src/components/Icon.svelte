<script lang="ts">
  // Monochrome 16x16 line-icon set, VS Code codicon-flavoured.
  // Inline SVG only (spec: no external icon libraries). fill=none + stroke
  // unless the path is marked solid.
  let { name, size = 16, class: cls = '', sw = 1.3 }: { name: string; size?: number; class?: string; sw?: number } = $props();

  interface P {
    d: string;
    solid?: boolean;
  }

  const icons: Record<string, P[]> = {
    'chevron-down': [{ d: 'M4 6l4 4 4-4' }],
    'chevron-up': [{ d: 'M4 10l4-4 4 4' }],
    'chevron-right': [{ d: 'M6 4l4 4-4 4' }],
    plus: [{ d: 'M8 3v10M3 8h10' }],
    pencil: [{ d: 'M10.5 2.5l3 3L5 14H2v-3l8.5-8.5z' }],
    gear: [
      { d: 'M8 5.2a2.8 2.8 0 1 0 0 5.6 2.8 2.8 0 0 0 0-5.6z' },
      { d: 'M8 1.8v1.6M8 12.6v1.6M1.8 8h1.6M12.6 8h1.6M3.6 3.6l1.1 1.1M11.3 11.3l1.1 1.1M12.4 3.6l-1.1 1.1M4.7 11.3l-1.1 1.1' },
    ],
    close: [{ d: 'M4 4l8 8M12 4l-8 8' }],
    search: [{ d: 'M7 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM10.2 10.2L14 14' }],
    database: [
      { d: 'M8 2.2c-3 0-5.5 1-5.5 2.2S5 6.6 8 6.6s5.5-1 5.5-2.2S11 2.2 8 2.2z' },
      { d: 'M2.5 4.4v7.2c0 1.2 2.5 2.2 5.5 2.2s5.5-1 5.5-2.2V4.4' },
      { d: 'M2.5 8c0 1.2 2.5 2.2 5.5 2.2s5.5-1 5.5-2.2' },
    ],
    folder: [{ d: 'M2.5 13.5v-9h4L8 6.5h5.5v7z' }],
    table: [
      { d: 'M2.5 3.5h11v9h-11z' },
      { d: 'M2.5 6.5h11M6.5 6.5v6' },
    ],
    eye: [
      { d: 'M2 8s2.4-4 6-4 6 4 6 4-2.4 4-6 4-6-4-6-4z' },
      { d: 'M8 6.4a1.6 1.6 0 1 0 0 3.2 1.6 1.6 0 0 0 0-3.2z' },
    ],
    chip: [
      { d: 'M5 5h6v6H5z' },
      { d: 'M6.5 2.5V5M9.5 2.5V5M6.5 11v2.5M9.5 11v2.5M2.5 6.5H5M2.5 9.5H5M11 6.5h2.5M11 9.5h2.5' },
    ],
    sliders: [
      { d: 'M2.5 5h11M2.5 8h11M2.5 11h11' },
      { d: 'M6 5a.9.9 0 1 0 0 .1M10 8a.9.9 0 1 0 0 .1M5 11a.9.9 0 1 0 0 .1', solid: true },
    ],
    chart: [
      { d: 'M2.5 13.5h11' },
      { d: 'M5 13.5V8M8 13.5V3.5M11 13.5V6' },
    ],
    play: [{ d: 'M5.5 3.5l7 4.5-7 4.5z', solid: true }],
    stop: [{ d: 'M4.5 4.5h7v7h-7z', solid: true }],
    download: [{ d: 'M8 2.5v7.5M5 7l3 3 3-3M3 13.5h10' }],
    'external-link': [{ d: 'M6.5 3.5H3.5v9h9v-3' }, { d: 'M9.5 2.5h4v4M13.5 2.5l-6 6' }],
    trash: [{ d: 'M3.5 4.5h9M6 4.5v-1.5h4v1.5M4.5 4.5l.6 9h5.8l.6-9' }],
    bolt: [{ d: 'M9.5 1.5L4 9h3.5l-1 5.5L12 7H8.5z', solid: true }],
    check: [{ d: 'M3.5 8.5l3 3 6-7' }],
    warning: [{ d: 'M8 2.5l6 11H2z' }, { d: 'M8 6.5v3.5M8 11.8v.2' }],
    info: [{ d: 'M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11z' }, { d: 'M8 7v4M8 4.7v.2' }],
    refresh: [{ d: 'M13.5 8a5.5 5.5 0 1 1-1.6-3.9' }, { d: 'M13.5 2.5v3h-3' }],
    collapse: [{ d: 'M2.5 3.5h11M4.5 8h7M6.5 12.5h3' }],
    key: [
      { d: 'M5.5 3a2.8 2.8 0 1 0 0 5.6 2.8 2.8 0 0 0 0-5.6z' },
      { d: 'M7.6 7.6L13 13M10.5 10.5l2-2' },
    ],
    shield: [
      { d: 'M8 1.8l5.5 2v4.1c0 3.4-2.3 5.9-5.5 6.9-3.2-1-5.5-3.5-5.5-6.9V3.8z' },
      { d: 'M5.5 8h5' },
    ],
  };

  const paths = $derived(icons[name] ?? []);
</script>

<svg
  class="icon {cls}"
  width={size}
  height={size}
  viewBox="0 0 16 16"
  fill="none"
  stroke="currentColor"
  stroke-width={sw}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#each paths as p}
    <path d={p.d} fill={p.solid ? 'currentColor' : 'none'} stroke={p.solid ? 'none' : 'currentColor'} />
  {/each}
</svg>

<style>
  .icon {
    flex: none;
    display: inline-block;
    vertical-align: middle;
  }
</style>