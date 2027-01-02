import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { open } from '@tauri-apps/plugin-dialog'
import type { Boot, Candidate, Details, Feed, FeedRules, Labels, Link, Preview, Remote, Settings, Snapshot } from './types'

const tauri = {
  boot: () => invoke<Boot>('boot'),
  snapshot: () => invoke<Snapshot>('snapshot'),
  details: (id: number) => invoke<Details>('details', { id }),
  takeOpened: () => invoke<string[]>('take_opened'),
  preview: (source: string) => invoke<Preview>('preview', { source }),
  cancelPreview: (source: string) => invoke<void>('cancel_preview', { source }),
  forgetPreview: (hash: string) => invoke<void>('forget_preview', { hash }),
  conflicts: (hash: string, folder: string) => invoke<number>('conflicts', { hash, folder }),
  add: (hash: string, folder: string, onlyFiles: number[] | null, paused: boolean) =>
    invoke<number>('add', { hash, folder, onlyFiles, paused }),
  freeSpace: (folder: string) => invoke<number | null>('free_space', { folder }),
  share: (path: string) => invoke<number>('share', { path }),
  shareProgress: () => invoke<[number, number]>('share_progress'),
  cancelShare: () => invoke<void>('cancel_share'),
  newVersion: () => invoke<string | null>('new_version'),
  openReleasePage: () => invoke<void>('open_release_page'),
  setPaused: (id: number, paused: boolean) => invoke<void>('set_paused', { id, paused }),
  startNow: (id: number) => invoke<void>('start_now', { id }),
  setAllPaused: (paused: boolean) => invoke<void>('set_all_paused', { paused }),
  remove: (id: number, deleteFiles: boolean) => invoke<void>('remove', { id, deleteFiles }),
  selectFiles: (id: number, files: number[]) => invoke<void>('select_files', { id, files }),
  setSettings: (settings: Settings) => invoke<void>('set_settings', { settings }),
  setLimits: (id: number, down: number, up: number) => invoke<void>('set_limits', { id, down, up }),
  setTrackers: (id: number, trackers: string[]) => invoke<void>('set_trackers', { id, trackers }),
  recheck: (id: number) => invoke<void>('recheck', { id }),
  moveTo: (id: number, folder: string) => invoke<void>('move_to', { id, folder }),
  cancelMove: (id: number) => invoke<void>('cancel_move', { id }),
  lookForOthers: (folder: string | null) => invoke<Candidate[]>('look_for_others', { folder }),
  import: (key: number) => invoke<number>('import', { key }),
  feeds: () => invoke<Feed[]>('feeds'),
  addFeed: (url: string) => invoke<void>('add_feed', { url }),
  changeFeed: (url: string, change: FeedRules) => invoke<void>('change_feed', { url, change }),
  removeFeed: (url: string) => invoke<void>('remove_feed', { url }),
  checkFeeds: () => invoke<void>('check_feeds'),
  remote: () => invoke<Remote>('remote'),
  setRemote: (on: boolean) => invoke<Remote>('set_remote', { on }),
  renewRemote: () => invoke<Remote>('renew_remote'),
  links: () => invoke<Link[]>('links'),
  checkProxy: (settings: Settings) => invoke<void>('check_proxy', { settings }),
  startsAtLogin: () => invoke<boolean>('starts_at_login'),
  startAtLogin: (on: boolean) => invoke<void>('start_at_login', { on }),
  setSlow: (on: boolean) => invoke<void>('set_slow', { on }),
  reveal: (id: number) => invoke<void>('reveal', { id }),
  copyText: (text: string) => invoke<void>('copy_text', { text }),
  openFile: (id: number, file: number) => invoke<void>('open_file', { id, file }),
  streamUrl: (id: number, file: number) => invoke<string>('stream_url', { id, file }),
  setLabels: (labels: Labels) => invoke<void>('set_labels', { labels }),
  magnetHandler: () => invoke<boolean | null>('magnet_handler'),
  takeMagnetLinks: () => invoke<void>('take_magnet_links'),
  ready: () => invoke<void>('ready'),

  setTheme: (t: 'light' | 'dark' | null) => getCurrentWindow().setTheme(t),
  onTick: (f: (s: Snapshot) => void) => listen<Snapshot>('tick', (e) => f(e.payload)),
  onOpened: (f: () => void) => listen('opened', f),
  onFeeds: (f: () => void) => listen('feeds', f),
  onTrouble: (f: (name: string, error: string) => void) =>
    listen<[string, string]>('trouble', (e) => f(...e.payload)),
  onUpdate: (f: () => void) => listen('update', f),
  /** Files dragged from the desktop: hover state, then paths. */
  onDrag: (hover: (paths: string[] | null) => void, drop: (paths: string[]) => void) =>
    getCurrentWebview().onDragDropEvent(({ payload: p }) => {
      if (p.type === 'enter') hover(p.paths)
      else if (p.type === 'leave') hover(null)
      else if (p.type === 'drop') {
        hover(null)
        drop(p.paths)
      }
    }),
  pickTorrents: async () =>
    (await open({ multiple: true, filters: [{ name: 'Torrent', extensions: ['torrent'] }] })) ?? [],
  pickFile: () => open({}),
  pickFolder: (start?: string) => open({ directory: true, defaultPath: start }),
}

export type Api = typeof tauri

// `npm run dev` in a plain browser gets a pretend engine; release builds drop it.
export const api: Api =
  import.meta.env.DEV && !('__TAURI_INTERNALS__' in window)
    ? (await import('./demo')).demo
    : tauri
