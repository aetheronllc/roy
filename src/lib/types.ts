// Mirrors the structs in src-tauri/src/engine.rs and settings.rs.

export type State = 'checking' | 'downloading' | 'queued' | 'seeding' | 'paused' | 'done' | 'error'

export interface Torrent {
  id: number
  hash: string
  name: string
  state: State
  error: string | null
  have: number
  total: number
  uploaded: number
  down: number
  up: number
  peers: number
  folder: string
  addedAt: number
  finishedAt: number | null
  /** The user's own files: Roy only reads them. */
  shared: boolean
  /** On the way to another folder: how much is done, 0 to 1. */
  moving: number | null
  /** Base64, one byte per cell: 0..254 share of pieces we have, 255 not wanted. */
  map: string | null
}

export interface Snapshot {
  torrents: Torrent[]
  down: number
  up: number
  slow: boolean
  /** Where peers connect to. Null while nobody can. */
  port: number | null
  /** The chosen VPN or proxy is missing, so nothing goes out. */
  blocked: boolean
}

export interface FileRow {
  id: number
  path: string
  size: number
  have: number
  included: boolean
  /** A program, or one that pretends to be something else. */
  risk: 'program' | 'disguised' | null
}

export interface PeerRow {
  addr: string
  client: string | null
  down: number
  up: number
}

export interface Details {
  id: number
  files: FileRow[]
  peers: PeerRow[]
  map: string
  pieceCount: number
  pieceSize: number
  magnet: string
  trackers: string[]
  /** Of this torrent alone. 0: none. */
  downLimit: number
  upLimit: number
}

export interface Preview {
  hash: string
  name: string
  total: number
  files: FileRow[]
  existing: number | null
}

export interface Settings {
  folder: string
  /** Finished downloads go here. Empty: they stay. */
  doneFolder: string
  downLimit: number
  upLimit: number
  slow: boolean
  slowDown: number
  slowUp: number
  slowAuto: boolean
  /** Minutes since midnight. */
  slowFrom: number
  slowTo: number
  seedRatio: number
  port: number
  upnp: boolean
  /** 0: no limit. */
  maxActive: number
  stayAwake: boolean
  route: 'direct' | 'vpn' | 'proxy'
  vpn: string
  proxy: string
  proxyUser: string
  proxyPass: string
  keepInTray: boolean
  notify: boolean
  checkUpdates: boolean
  theme: 'system' | 'light' | 'dark'
  lang: string
}

export interface Boot {
  settings: Settings
  defaults: Settings
  version: string
  /** From the Microsoft Store, which updates it. */
  store: boolean
  os: string
}

/** A torrent of another client. */
export interface Candidate {
  key: number
  client: string
  name: string
  size: number
  folder: string
  shape: 'ready' | 'fresh' | 'missing' | 'known' | 'broken'
  paused: boolean
}

export interface FeedRules {
  auto: boolean
  must: string
  mustNot: string
  once: boolean
  folder: string
}
export interface Feed extends FeedRules {
  url: string
  title: string
  items: { title: string; link: string; fits: boolean; seen: boolean }[]
  checkedAt: number | null
  error: string | null
}

export interface Remote {
  on: boolean
  links: string[]
  /** The first link as a QR code, row by row. */
  code: boolean[]
  error: string | null
}

/** A network interface that is up. */
export interface Link {
  name: string
  v4: string | null
  /** By its name, a VPN. */
  vpn: boolean
}

export interface Labels {
  show: string
  pauseAll: string
  resumeAll: string
  quit: string
  finished: string
}
