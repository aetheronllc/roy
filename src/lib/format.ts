import { store } from './store.svelte'

const locale = () => ({ en: 'en-GB', ru: 'ru', uz: 'ru' })[store.lang]

/** Three significant digits, so numbers keep their width as they change. */
function short(n: number): string {
  const digits = n < 10 ? 2 : n < 100 ? 1 : 0
  return n.toLocaleString(locale(), { maximumFractionDigits: digits })
}

export function parts(bytes: number, minUnit = 0): [string, string] {
  let u = minUnit
  let n = bytes / 1024 ** minUnit
  while (n >= 1000 && u < store.t.units.length - 1) {
    n /= 1024
    u++
  }
  return [u === 0 ? String(Math.round(n)) : short(n), store.t.units[u]!]
}

export const size = (b: number) => parts(b).join('\u00a0')

/** Speeds start at KB: nobody needs to watch single bytes. */
export function speed(b: number): string {
  const [n, u] = speedParts(b)
  return `${n}\u00a0${u}`
}
export function speedParts(b: number): [string, string] {
  if (b < 1024 * 1000) return [String(Math.round(b / 1024)), store.t.units[1]! + store.t.perSec]
  const [n, u] = parts(b)
  return [n, u + store.t.perSec]
}

export const number = (n: number, digits = 0) =>
  n.toLocaleString(locale(), { maximumFractionDigits: digits, minimumFractionDigits: digits })

/** Rounds down, so 100% always means finished. */
export const percent = (have: number, total: number) =>
  total ? `${Math.floor((have / total) * 100)}%` : '0%'

export function duration(s: number): string | null {
  const t = store.t
  if (!isFinite(s) || s > 86400 * 99) return null
  if (s < 60) return t.sec(Math.max(1, Math.round(s)))
  const m = Math.round(s / 60)
  if (m < 60) return t.min(m)
  if (m < 24 * 60) return t.hour(Math.floor(m / 60), m % 60)
  return t.day(Math.round(m / 1440))
}

export const date = (unix: number) =>
  unix
    ? new Date(unix * 1000).toLocaleString(locale(), { dateStyle: 'medium', timeStyle: 'short' })
    : ''
