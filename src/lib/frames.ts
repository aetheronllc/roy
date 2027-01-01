/** One animation loop for the whole window. It runs only while somebody needs it. */
type Draw = (now: number) => boolean | void

const active = new Set<Draw>()
let running = false

function loop(now: number) {
  for (const d of active) if (d(now) !== true) active.delete(d)
  running = active.size > 0
  if (running) requestAnimationFrame(loop)
}

/** Calls `d` every frame until it stops returning true. */
export function animate(d: Draw) {
  active.add(d)
  if (!running) {
    running = true
    requestAnimationFrame(loop)
  }
}

export function stop(d: Draw) {
  active.delete(d)
}

const motion = matchMedia('(prefers-reduced-motion: reduce)')
export const calm = () => motion.matches

/** Sizes a canvas to its box in device pixels and returns a context in CSS pixels. */
export function fit(c: HTMLCanvasElement) {
  const r = devicePixelRatio || 1
  const w = c.clientWidth
  const h = c.clientHeight
  if (c.width !== Math.round(w * r) || c.height !== Math.round(h * r)) {
    c.width = Math.round(w * r)
    c.height = Math.round(h * r)
  }
  const g = c.getContext('2d')!
  g.setTransform(r, 0, 0, r, 0, 0)
  g.clearRect(0, 0, w, h)
  return { g, w, h }
}

export function decode(map: string): Uint8Array {
  const s = atob(map)
  const a = new Uint8Array(s.length)
  for (let i = 0; i < s.length; i++) a[i] = s.charCodeAt(i)
  return a
}

/** Remembers which cells just filled up, so they can light for a moment. */
export class Glow {
  static readonly MS = 900
  private prev: Uint8Array = new Uint8Array()
  private lit = new Map<number, number>()

  update(next: Uint8Array, now: number) {
    if (next.length === this.prev.length && !calm()) {
      for (let i = 0; i < next.length; i++) if (next[i]! > this.prev[i]!) this.lit.set(i, now)
    } else this.lit.clear()
    this.prev = next
  }

  /** 1 right after the cell changed, fading to 0. */
  at(i: number, now: number): number {
    const t = this.lit.get(i)
    if (t === undefined) return 0
    const k = 1 - (now - t) / Glow.MS
    if (k > 0) return Math.min(1, k)
    this.lit.delete(i)
    return 0
  }

  get busy() {
    return this.lit.size > 0
  }
}
