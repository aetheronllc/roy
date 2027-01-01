<!-- The same pieces as the ribbon, large enough to watch one by one. -->
<script lang="ts">
  import { onMount } from 'svelte'
  import { animate, decode, fit, Glow, stop } from '../lib/frames'
  import { store } from '../lib/store.svelte'

  let { map, color }: { map: string; color: string } = $props()

  let canvas: HTMLCanvasElement
  let width = $state(0)
  const glow = new Glow()
  const cells = $derived(decode(map))

  /** Biggest square cell that keeps the whole map under MAX pixels high. */
  const MAX = 176
  const grid = $derived.by(() => {
    const n = cells.length
    if (!width || !n) return { step: 8, cols: 1, height: 0 }
    for (let step = 22; ; step--) {
      const cols = Math.floor((width + 1) / step)
      const rows = Math.ceil(n / cols)
      if (rows * step <= MAX || step === 4) return { step, cols, height: rows * step }
    }
  })

  function draw(now: number): boolean {
    const { g } = fit(canvas)
    const css = getComputedStyle(canvas)
    const [hue, track, ink] = [css.color, css.getPropertyValue('--track'), css.getPropertyValue('--ink')]
    const { step, cols } = grid
    const gap = step > 10 ? 2 : 1
    const box = step - gap
    for (let i = 0; i < cells.length; i++) {
      const v = cells[i]!
      const x = (i % cols) * step
      const y = Math.floor(i / cols) * step
      g.globalAlpha = v === 255 ? 0.35 : 1
      g.fillStyle = track
      g.fillRect(x, y, box, box)
      if (v > 0 && v < 255) {
        g.globalAlpha = 0.25 + 0.75 * (v / 254)
        g.fillStyle = hue
        g.fillRect(x, y, box, box)
      }
      const k = glow.at(i, now)
      if (k > 0) {
        g.globalAlpha = k * 0.85
        g.fillStyle = ink
        g.fillRect(x, y, box, box)
      }
    }
    g.globalAlpha = 1
    return glow.busy
  }

  $effect(() => {
    void color
    void store.dark
    void grid
    glow.update(cells, performance.now())
    animate(draw)
  })
  onMount(() => () => stop(draw))
</script>

<div bind:clientWidth={width}>
  <canvas bind:this={canvas} style:color style:height="{grid.height}px" aria-hidden="true"></canvas>
</div>

<style>
  canvas {
    display: block;
    width: 100%;
  }
</style>
