<!-- A torrent's pieces in order, squeezed into one line. New ones light up as they land. -->
<script lang="ts">
  import { onMount } from 'svelte'
  import { animate, decode, fit, Glow, stop } from '../lib/frames'
  import { store } from '../lib/store.svelte'

  let { map, color, dim = false }: { map: string; color: string; dim?: boolean } = $props()

  let canvas: HTMLCanvasElement
  const glow = new Glow()
  let cells: Uint8Array = new Uint8Array()

  function draw(now: number): boolean {
    const { g, w, h } = fit(canvas)
    const css = getComputedStyle(canvas)
    const [hue, track, ink] = [css.color, css.getPropertyValue('--track'), css.getPropertyValue('--ink')]
    const n = cells.length
    if (!n) return false
    // Whole device pixels, or seams show between neighbours.
    const r = devicePixelRatio || 1
    const edge = (i: number) => Math.round((i / n) * w * r) / r
    for (let i = 0; i < n; i++) {
      const v = cells[i]!
      const x = edge(i)
      const cw = edge(i + 1) - x
      g.globalAlpha = v === 255 ? 0.35 : 1
      g.fillStyle = track
      g.fillRect(x, v === 255 ? h / 2 - 1 : 0, cw, v === 255 ? 2 : h)
      if (v > 0 && v < 255) {
        g.globalAlpha = (0.25 + 0.75 * (v / 254)) * (dim ? 0.45 : 1)
        g.fillStyle = hue
        g.fillRect(x, 0, cw, h)
      }
      const k = glow.at(i, now)
      if (k > 0) {
        g.globalAlpha = k * 0.85
        g.fillStyle = ink
        g.fillRect(x, 0, cw, h)
      }
    }
    g.globalAlpha = 1
    return glow.busy
  }

  $effect(() => {
    cells = decode(map)
    void dim
    void color
    void store.dark
    glow.update(cells, performance.now())
    // Wait a frame so theme variables have settled.
    animate(draw)
  })

  onMount(() => {
    const o = new ResizeObserver(() => animate(draw))
    o.observe(canvas)
    return () => {
      o.disconnect()
      stop(draw)
    }
  })
</script>

<canvas bind:this={canvas} style:color aria-hidden="true"></canvas>

<style>
  canvas {
    display: block;
    width: 100%;
    height: 12px;
    border-radius: 3px;
  }
</style>
