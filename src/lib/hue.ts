/** Every torrent keeps one colour for life. Colour in Roy never means anything else. */
export const HUES = 9

const KEY = 'roy.hues'
let known: Record<string, number> = {}
try {
  known = JSON.parse(localStorage.getItem(KEY) ?? '{}')
} catch {
  /* private mode or damaged: start over */
}

/** Gives new torrents the colour least used in the list, so neighbours differ. */
export function assignHues(hashes: string[]): Record<string, number> {
  if (hashes.every((h) => h in known)) return known
  const next: Record<string, number> = {}
  const used = new Array<number>(HUES).fill(0)
  for (const h of hashes) {
    const k = known[h]
    if (k !== undefined) {
      next[h] = k
      used[k]!++
    }
  }
  for (const h of hashes) {
    if (h in next) continue
    const start = parseInt(h.slice(0, 6), 16) % HUES
    let best = start
    for (let i = 0; i < HUES; i++) {
      const c = (start + i * 2) % HUES
      if (used[c]! < used[best]!) best = c
    }
    next[h] = best
    used[best]!++
  }
  known = next
  try {
    localStorage.setItem(KEY, JSON.stringify(known))
  } catch {
    /* fine, colours last until restart */
  }
  return known
}
