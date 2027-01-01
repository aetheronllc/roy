<!--
  The last minute and a half of traffic. Each torrent is one band in its own colour:
  downloads stack above the waterline, uploads hang below it. Newest on the right.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { speed } from '../lib/format'
  import { animate, calm, fit, stop } from '../lib/frames'
  import { store, WINDOW_MS, type Sample } from '../lib/store.svelte'

  let canvas = $state.raw() as HTMLCanvasElement
  let tip = $state.raw<{ x: number; name: string; text: string } | null>(null)
  let pointer: { x: number; y: number } | null = null
  let hovered: number | null = null
  let top = 1 // eased scale for downloads, bytes/s
  let low = 1 // and uploads
  let lastDraw = 0
  let colors: string[] = []
  let colorsFor: boolean | null = null

  const ROOF = 64 // the buttons live above this line
  const DELAY = 700 // draw slightly in the past, so new samples arrive off-screen

  function palette() {
    if (colorsFor !== store.dark) {
      const css = getComputedStyle(document.documentElement)
      colors = Array.from({ length: 9 }, (_, i) => css.getPropertyValue(`--hue-${i}`).trim())
      colorsFor = store.dark
    }
    return colors
  }

  const sum = (m: Map<number, number>) => {
    let s = 0
    for (const v of m.values()) s += v
    return s
  }

  /**
   * The top of the scale. A lone spike, usual when a download starts, may run off it:
   * better than squashing everything else for a minute and a half.
   */
  function scaleFor(s: Sample[], key: 'down' | 'up') {
    const all = s.map((p) => sum(p[key])).filter((v) => v > 0).sort((a, b) => a - b)
    const typical = all[Math.floor((all.length - 1) * 0.9)] ?? 0
    return Math.max(64 * 1024, Math.min(all.at(-1) ?? 0, typical * 1.25))
  }

  function draw(now: number): boolean {
    // 30 frames a second is smooth at this scroll speed and costs half as much.
    if (now - lastDraw < 30) return true
    lastDraw = now
    const { g, w, h } = fit(canvas)
    const s = store.samples
    if (w === 0 || s.length < 2) return true

    const line = Math.round(h * 0.74)
    const maxDown = scaleFor(s, 'down')
    const maxUp = scaleFor(s, 'up')
    const ease = calm() || top === 1 ? 1 : 0.08
    top += (maxDown - top) * ease
    low += (maxUp - low) * ease

    const x = (at: number) => w - ((now - DELAY - at) / WINDOW_MS) * w
    const byId = new Map(store.torrents.map((t) => [t.id, t]))
    const ids = [...byId.keys()].filter((id) => s.some((p) => p.down.has(id) || p.up.has(id))).sort((a, b) => a - b)
    const pal = palette()
    hovered = null

    const band = (key: 'down' | 'up', scale: (v: number) => number, alpha: number) => {
      const base = new Float64Array(s.length)
      for (const id of ids) {
        const lower = s.map((p, i) => ({ x: x(p.at), y: scale(base[i]!) }))
        s.forEach((p: Sample, i) => (base[i]! += p[key].get(id) ?? 0))
        const upper = s.map((p, i) => ({ x: x(p.at), y: scale(base[i]!) }))
        g.beginPath()
        g.moveTo(upper[0]!.x, upper[0]!.y)
        curve(g, upper)
        g.lineTo(lower.at(-1)!.x, lower.at(-1)!.y)
        curve(g, lower.reverse())
        g.closePath()
        if (pointer && hovered === null) {
          const r = devicePixelRatio || 1
          if (g.isPointInPath(pointer.x * r, pointer.y * r)) hovered = id
        }
        g.globalAlpha = alpha
        g.fillStyle = pal[store.hues[byId.get(id)!.hash] ?? 0]!
        g.fill()
      }
      g.globalAlpha = 1
    }
    band('down', (v) => line - 1 - Math.min(1.06, v / top) * (line - ROOF), 1)
    band('up', (v) => line + 1 + Math.min(1, v / low) * (h - line - 8), 0.5)

    const t = hovered === null ? undefined : byId.get(hovered)
    const text = t ? `↓ ${speed(t.down)}   ↑ ${speed(t.up)}` : ''
    if (t && pointer) {
      if (tip?.name !== t.name || tip.text !== text || tip.x !== pointer.x)
        tip = { x: pointer.x, name: t.name, text }
    } else if (tip) tip = null
    return true
  }

  /** Smooth line through points that are already spaced in time. */
  function curve(g: CanvasRenderingContext2D, p: { x: number; y: number }[]) {
    for (let i = 1; i < p.length; i++) {
      const a = p[i - 1]!
      const b = p[i]!
      const m = (a.x + b.x) / 2
      g.bezierCurveTo(m, a.y, m, b.y, b.x, b.y)
    }
  }

  onMount(() => {
    animate(draw)
    const wake = () => !document.hidden && animate(draw)
    document.addEventListener('visibilitychange', wake)
    return () => {
      stop(draw)
      document.removeEventListener('visibilitychange', wake)
    }
  })
</script>

<div class="river">
  <canvas
    bind:this={canvas}
    aria-hidden="true"
    onpointermove={(e) => (pointer = { x: e.offsetX, y: e.offsetY })}
    onpointerleave={() => (pointer = null)}
    onclick={() => hovered !== null && (store.selected = new Set([hovered]))}
  ></canvas>
  {#if tip}
    <div class={['tip', { flip: canvas && tip.x > canvas.clientWidth - 200 }]} style:left="{tip.x}px">
      <div class="cut">{tip.name}</div>
      <div class="num">{tip.text}</div>
    </div>
  {/if}
</div>

<style>
  .river,
  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  canvas {
    /* Older traffic fades out behind the numbers. */
    mask-image: linear-gradient(90deg, transparent 190px, #000 440px);
    -webkit-mask-image: linear-gradient(90deg, transparent 190px, #000 440px);
  }
  .tip {
    position: absolute;
    top: 56px;
    margin-left: 14px;
    max-width: 260px;
    padding: 7px 11px;
    border-radius: 6px;
    background: var(--ink);
    color: var(--page);
    font-size: 13px;
    white-space: pre;
    pointer-events: none;
  }
  .flip {
    transform: translateX(calc(-100% - 28px));
  }
</style>
