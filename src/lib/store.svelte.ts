import { api } from './api'
import { assignHues } from './hue'
import { dicts, pickLang, type Lang } from './i18n'
import type { Boot, Settings, Snapshot, Torrent } from './types'

export type SettingsTab = 'downloads' | 'speed' | 'network' | 'app'
export type Filter = 'all' | 'active' | 'seeding' | 'stopped'

/** One half-second of the river at the top: speed per torrent. */
export interface Sample {
  at: number
  down: Map<number, number>
  up: Map<number, number>
}
export const WINDOW_MS = 90_000

class Store {
  boot = $state.raw<Boot | null>(null)
  fatal = $state<string | null>(null)
  settings = $state.raw<Settings | null>(null)
  torrents = $state.raw<Torrent[]>([])
  down = $state(0)
  up = $state(0)
  hues = $state.raw<Record<string, number>>({})
  etas = $state.raw<Map<number, number>>(new Map())
  selected = $state.raw<Set<number>>(new Set())
  filter = $state<Filter>('all')
  query = $state('')
  /** Sources waiting in the "add" sheet. Null: closed; empty: asking for a link. */
  adding = $state.raw<string[] | null>(null)
  removing = $state.raw<number[] | null>(null)
  feedsOpen = $state(false)
  /** The sheet that takes over torrents of other clients. */
  importing = $state(false)
  /** The open tab of the settings. Null: closed. */
  settingsTab = $state<SettingsTab | null>(null)
  port = $state<number | null>(null)
  blocked = $state(false)
  /** The "share" sheet. Null: closed; empty: asking what to share. */
  sharing = $state<string | null>(null)
  newVersion = $state<string | null>(null)
  toast = $state.raw<{ text: string; bad: boolean } | null>(null)
  systemDark = $state(matchMedia('(prefers-color-scheme: dark)').matches)

  private saving = 0
  private lastSave: Promise<boolean> = Promise.resolve(true)
  /** What to go back to when a save fails. */
  private accepted: Settings | null = null

  /** Not reactive: the river redraws itself every frame anyway. */
  samples: Sample[] = []

  lang = $derived<Lang>(pickLang(this.settings?.lang ?? ''))
  t = $derived(dicts[this.lang])
  dark = $derived(
    this.settings?.theme === 'dark' || (this.settings?.theme !== 'light' && this.systemDark),
  )
  counts = $derived.by(() => {
    const c = { all: this.torrents.length, active: 0, seeding: 0, stopped: 0 }
    for (const t of this.torrents) c[bucket(t)]++
    return c
  })
  shown = $derived.by(() => {
    const q = this.query.trim().toLocaleLowerCase()
    return this.torrents.filter(
      (t) =>
        (this.filter === 'all' || bucket(t) === this.filter) &&
        (!q || t.name.toLocaleLowerCase().includes(q)),
    )
  })
  /** The torrent in the side panel, when exactly one is selected. */
  current = $derived(
    this.selected.size === 1 ? this.torrents.find((t) => this.selected.has(t.id)) : undefined,
  )

  take(s: Snapshot) {
    const now = performance.now()
    this.hues = assignHues(s.torrents.map((t) => t.hash))
    const etas = new Map<number, number>()
    for (const t of s.torrents) {
      if (t.state !== 'downloading' || t.down < 1024) continue
      const fresh = (t.total - t.have) / t.down
      const old = this.etas.get(t.id)
      // Ease towards the new estimate, or the number jumps about.
      etas.set(t.id, old === undefined ? fresh : old + (fresh - old) * 0.15)
    }
    this.etas = etas
    this.torrents = s.torrents
    // The clock may have switched slow mode. While a change of ours is on its way, ours wins.
    if (this.settings && !this.saving && this.settings.slow !== s.slow)
      this.settings = { ...this.settings, slow: s.slow }
    this.port = s.port
    this.blocked = s.blocked
    this.down = s.down
    this.up = s.up
    const pick = (k: 'down' | 'up') =>
      new Map(s.torrents.filter((t) => t[k] > 0).map((t) => [t.id, t[k]]))
    this.samples.push({ at: now, down: pick('down'), up: pick('up') })
    while (this.samples[1] && this.samples[1].at < now - WINDOW_MS - 2000) this.samples.shift()
    if ([...this.selected].some((id) => !s.torrents.some((t) => t.id === id)))
      this.selected = new Set([...this.selected].filter((id) => s.torrents.some((t) => t.id === id)))
  }

  hue(t: Torrent | undefined): string {
    return `var(--hue-${t ? (this.hues[t.hash] ?? 0) : 0})`
  }

  say(text: string, bad = false) {
    const toast = { text, bad }
    this.toast = toast
    setTimeout(() => this.toast === toast && (this.toast = null), bad ? 7000 : 3000)
  }

  explain(e: unknown): string {
    const s = String(e)
    // The engine adds context around its messages, so look for the known part.
    const known = Object.keys(this.t.errors).find((k) => s.includes(k))
    return known ? this.t.errors[known]! : s
  }

  /** Runs an action and tells the user when it fails. */
  async run<T>(p: Promise<T>): Promise<T | undefined> {
    try {
      return await p
    } catch (e) {
      this.say(`${this.t.failed}: ${this.explain(e)}`, true)
    }
  }

  /**
   * One at a time and in order: while the engine starts anew, saves wait for it, and an older
   * one must not land on top of a newer.
   */
  save(patch: Partial<Settings>): Promise<boolean> {
    if (!this.settings) return Promise.resolve(false)
    this.accepted ??= this.settings
    const next = (this.settings = { ...this.settings, ...patch })
    this.saving++
    return (this.lastSave = this.lastSave.then(async () => {
      try {
        if (Object.keys(patch).some((k) => k !== 'slow')) await api.setSettings(next)
        if (patch.slow !== undefined) await api.setSlow(patch.slow)
        this.accepted = next
        return true
      } catch (e) {
        this.settings = this.accepted
        this.say(`${this.t.failed}: ${this.explain(e)}`, true)
        return false
      } finally {
        if (!--this.saving) this.accepted = null
      }
    }))
  }

  open(sources: string[]) {
    if (sources.length) this.adding = [...(this.adding ?? []), ...sources]
  }

  /** Torrents are added, anything else is shared. */
  drop(paths: string[]) {
    const torrents = paths.filter(isTorrent)
    const rest = paths.filter((p) => !isTorrent(p))
    if (torrents.length) this.open(torrents)
    else if (rest.length === 1) this.sharing = rest[0]!
    else this.say(this.t.shareOne, true)
  }

  async move(ids: number[]) {
    const from = this.torrents.find((t) => t.id === ids[0])?.folder
    const to = await this.run(api.pickFolder(from))
    if (!to) return
    for (const id of ids) await this.run(api.moveTo(id, to))
    await this.refresh()
  }

  async pickFiles() {
    const files = await this.run(api.pickTorrents())
    if (files) this.open(files)
  }

  async toggle(list: Torrent[]) {
    // Mixed selection: if anything runs, the button stops everything.
    const paused = list.some(running)
    await Promise.all(
      list.filter((t) => running(t) === paused).map((t) => this.run(api.setPaused(t.id, paused))),
    )
    await this.refresh()
  }

  async refresh() {
    const s = await this.run(api.snapshot())
    if (s) this.take(s)
  }

  async copyMagnet(id: number) {
    const d = await this.run(api.details(id))
    if (d) await this.copy(d.magnet, this.t.copied)
  }

  async copy(text: string, done: string) {
    await api.copyText(text).then(
      () => this.say(done),
      (e) => this.say(`${this.t.failed}: ${e}`, true),
    )
  }
}

export const isTorrent = (path: string) => /\.torrent$/i.test(path)

export const running = (t: Torrent) =>
  ['downloading', 'queued', 'seeding', 'checking'].includes(t.state)

export const finished = (t: Torrent) => t.state === 'seeding' || t.state === 'done'

function bucket(t: Torrent): Exclude<Filter, 'all'> {
  if (t.state === 'seeding') return 'seeding'
  return running(t) ? 'active' : 'stopped'
}

export const store = new Store()
