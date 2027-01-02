<script module lang="ts">
  const paths = {
    plus: 'M10 4v12M4 10h12',
    pause: 'M7 5v10M13 5v10',
    play: 'M7 4.8v10.4l8.4-5.2z',
    close: 'M5 5l10 10M15 5L5 15',
    gear: 'M3 6h7M14 6h3M3 14h3M10 14h7M12 4v4M8 12v4',
    folder: 'M3 15.5v-11h5l1.6 2H17v9z',
    link: 'M8.5 11.5l3-3M9 6l1.6-1.6a3.4 3.4 0 0 1 4.9 4.9L14 11M11 14l-1.6 1.6a3.4 3.4 0 0 1-4.9-4.9L6 9',
    bin: 'M4 6h12M8 6V4h4v2M5.5 6l.7 10h7.6l.7-10',
    search: 'M9 14A5 5 0 1 0 9 4a5 5 0 0 0 0 10zM13 13l4 4',
    down: 'M10 4v12M5 11l5 5 5-5',
    up: 'M10 16V4M5 9l5-5 5 5',
    share: 'M10 12V3.5M6.5 6.5L10 3l3.5 3.5M6 9.5H4.5V17h11V9.5H14',
    chevron: 'M8 5l5 5-5 5',
    moon: 'M16 11.6A6.6 6.6 0 1 1 8.4 4a5.3 5.3 0 0 0 7.6 7.6z',
    alert: 'M10 5v6M10 14.2v.3',
    feed: 'M5 15v.01M4.5 10a5.5 5.5 0 0 1 5.5 5.5M4.5 5A10.5 10.5 0 0 1 15 15.5',
    shield: 'M10 3l6 2.2v4.3c0 3.6-2.4 6.3-6 7.5-3.6-1.2-6-3.9-6-7.5V5.2z',
    check: 'M4.5 10.5l3.7 3.7 7.3-8',
  }
  export type IconName = keyof typeof paths
</script>

<script lang="ts">
  let { name, size = 20, fill = false }: { name: IconName; size?: number; fill?: boolean } = $props()
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 20 20"
  fill={fill ? 'currentColor' : 'none'}
  stroke="currentColor"
  stroke-width="1.7"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  <path d={paths[name]} />
</svg>
