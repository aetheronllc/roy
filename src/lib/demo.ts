// A pretend engine for `npm run dev` in a browser: design work and screenshots
// without a network. Never part of a release build.

import type { Api } from './api'
import type { Feed, Link, Details, FileRow, PeerRow, Snapshot, Settings, State, Torrent } from './types'

const GB = 1024 ** 3
const MB = 1024 ** 2

interface Fake {
  t: Torrent
  cells: Uint8Array
  base: number
  files: FileRow[]
}

const query = new URLSearchParams(location.search)
let seed = 7
const rnd = () => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646
const hex = () => Array.from({ length: 40 }, () => Math.floor(rnd() * 16).toString(16)).join('')
const b64 = (a: Uint8Array) => btoa(String.fromCharCode(...a))

let nextId = 0
function fake(name: string, total: number, done: number, state: State, base = 0, files?: [string, number][]): Fake {
  total = Math.round(total)
  const cells = new Uint8Array(1600)
  // Pieces arrive in clumps, like in a real swarm.
  let n = Math.round(done * 1600)
  while (n > 0) {
    let at = Math.floor(rnd() * 1600)
    for (let run = 1 + Math.floor(rnd() * 26); run > 0 && n > 0 && at < 1600; run--, at++)
      if (!cells[at]) (cells[at] = 254), n--
  }
  const whole = done >= 1
  return {
    cells, base,
    files: (files ?? [[name, 1]]).map(([path, share], id) => ({
      id, path, size: Math.round(total * share), included: true,
      risk: /\.\w+\.exe$/.test(path) ? 'disguised' : /\.exe$/.test(path) ? 'program' : null,
      have: Math.round(total * share * (whole ? 1 : Math.min(1, done * (0.5 + rnd())))),
    })),
    t: {
      id: nextId++, hash: hex(), name, state, error: null, total, have: Math.round(total * done),
      uploaded: whole ? Math.round(total * (0.4 + rnd() * 3)) : Math.round(total * done * 0.12),
      down: 0, up: 0, peers: 0, folder: 'D:\\Загрузки', addedAt: 1798800000 - nextId * 47000,
      finishedAt: whole ? 1798800000 : null, shared: false, moving: null, map: null,
    },
  }
}

const fakes: Fake[] = query.has('empty') ? [] : [
  fake('ubuntu-26.10-desktop-amd64.iso', 6.1 * GB, 0.58, 'downloading', 21 * MB),
  fake('Big Buck Bunny (2008) 4K', 2.4 * GB, 0.27, 'downloading', 12.5 * MB, [
    ['Big Buck Bunny.mkv', 0.97], ['Extras/Making of.mp4', 0.028], ['Extras/Poster.jpg', 0.0015],
    ['Subtitles/English.srt', 0.0003], ['Subtitles/Русский.srt', 0.0002],
  ]),
  fake('Wikipedia, русский раздел, полный архив', 48 * GB, 0.81, 'downloading', 7.2 * MB),
  fake('debian-13.3.0-amd64-DVD-1.iso', 3.9 * GB, 0.44, query.has('queue') ? 'queued' : 'paused'),
  fake('Blender 5.1 demo files', 1.3 * GB, 1, 'seeding'),
  fake('archlinux-2027.01.01-x86_64.iso', 1.4 * GB, 1, 'seeding'),
  fake('LibreOffice 26.8 Win x86-64.msi', 361 * MB, 1, 'done'),
]

const peers: PeerRow[] = [
  'qBittorrent 5.2.1', 'Transmission 4.1', 'µTorrent 3.6', 'Roy 0.1.0', 'Deluge 2.2', 'libtorrent 2.0', 'rqbit 9.1.0',
].map((client, i) => ({ addr: `203.0.113.${14 + i * 23}:${6881 + i * 411}`, client, down: 0, up: 0 }))

const wave = (i: number, s: number) =>
  0.62 + 0.22 * Math.sin(s / 11 + i * 2.1) + 0.11 * Math.sin(s / 4.7 + i * 3) + 0.2 * jitter(i, s)

/** Smooth noise: random heights every few seconds, eased in between. */
function jitter(i: number, s: number) {
  const h = (n: number) => (((Math.sin(n * 127.1 + i * 311.7) * 43758.5) % 1) + 1) % 1
  const at = s / 3.2
  const k = at % 1
  return h(Math.floor(at)) * (1 - k) + h(Math.floor(at) + 1) * k - 0.5
}

function advance(time: number, dt: number) {
  for (const [i, f] of fakes.entries()) {
    const t = f.t
    const k = settings.slow ? 0.12 : 1
    t.down = t.state === 'downloading' ? f.base * wave(i, time) * k : 0
    t.up = t.state === 'downloading' ? t.down * 0.07 : t.state === 'seeding' ? (1.1 + i * 0.35) * MB * wave(i + 3, time) * k : 0
    t.peers = t.state === 'downloading' ? 24 + i * 9 : t.state === 'seeding' ? 3 + i : 0
    if (t.state === 'downloading') {
      const before = Math.floor((t.have / t.total) * 1600)
      t.have = Math.min(t.total, t.have + t.down * dt)
      for (let n = Math.floor((t.have / t.total) * 1600) - before; n > 0; n--) {
        const at = f.cells.indexOf(0, Math.floor(rnd() * 1500))
        f.cells[at < 0 ? f.cells.indexOf(0) : at] = 254
      }
      if (t.have >= t.total) t.state = 'seeding'
    }
    t.uploaded += t.up * dt
    t.map = t.have >= t.total ? null : b64(Uint8Array.from({ length: 240 }, (_, c) => {
      const [a, b] = [Math.floor((c * 1600) / 240), Math.floor(((c + 1) * 1600) / 240)]
      let s = 0
      for (let p = a; p < b; p++) s += f.cells[p]!
      return s / (b - a)
    }))
  }
  for (const [i, p] of peers.entries()) {
    p.down += (i === 2 ? 0 : 3.6 * MB / (i + 1)) * wave(i, time) * dt
    p.up += (i % 2 ? 300 * 1024 : 0) * dt
  }
}

const snap = (): Snapshot => {
  const torrents = fakes.map((f) => ({ ...f.t }))
  return { torrents, down: torrents.reduce((s, t) => s + t.down, 0), up: torrents.reduce((s, t) => s + t.up, 0), slow: settings.slow,
    port: settings.route === 'proxy' ? null : settings.port || 51413, blocked: query.has('blocked') }
}
const find = (id: number) => fakes.find((f) => f.t.id === id)!

let settings: Settings = {
  folder: 'D:\\Загрузки', doneFolder: query.has('done') ? 'E:\\Кино' : '', downLimit: 0, upLimit: 5 * MB, slow: false, slowDown: MB, slowUp: 128 * 1024, slowAuto: query.has('auto'), slowFrom: 540, slowTo: 1080,
  seedRatio: 2, port: 0, upnp: true, maxActive: query.has('queue') ? 2 : 0, stayAwake: false,
  route: (query.get('route') ?? 'direct') as Settings['route'], vpn: query.has('route') ? 'wg0' : '', proxy: '', proxyUser: '', proxyPass: '', keepInTray: true, notify: true, checkUpdates: true,
  theme: (query.get('theme') ?? 'system') as Settings['theme'], lang: query.get('lang') ?? '',
}
let clock = 0
let feeds: Feed[] = query.has('feeds') ? [
  {
    url: 'https://example.org/rss?key=1', title: 'Blender Studio, открытые фильмы', auto: true, must: '1080p', mustNot: 'trailer', once: true, folder: '',
    checkedAt: Date.now() / 1000 - 400, error: null,
    items: [
      { title: 'Singularity S01E03 1080p', link: 'magnet:?xt=urn:btih:0', fits: true, seen: true },
      { title: 'Singularity S01E03 720p', link: 'magnet:?xt=urn:btih:1', fits: false, seen: false },
      { title: 'Singularity S01E04 1080p trailer', link: 'magnet:?xt=urn:btih:2', fits: false, seen: false },
      { title: 'Singularity S01E02 1080p', link: 'magnet:?xt=urn:btih:3', fits: true, seen: true },
    ],
  },
  { url: 'https://example.net/feed', title: 'Linux ISO', auto: false, must: '', mustNot: '', once: true, folder: '', checkedAt: null, error: 'error sending request', items: [] },
] : []
const qr = Array.from({ length: 33 * 33 }, (_, i) => {
  const [x, y] = [i % 33, Math.floor(i / 33)]
  const eye = (a: number, b: number) => { const d = Math.max(Math.abs(x - a), Math.abs(y - b)); return d > 4 ? null : d !== 2 && d !== 4 }
  return eye(3, 3) ?? eye(29, 3) ?? eye(3, 29) ?? Math.sin(x * 12.9 + y * 78.2) * 43758.5 % 1 > 0.1
})
let phone = query.has('phone')
const remote = () => ({ on: phone, links: phone ? ['http://192.168.1.20:51820/#k=0'] : [], code: phone ? qr : [], error: null })
let shared = 0

export const demo: Api = {
  boot: async () => ({ settings, defaults: settings, version: '0.4.0', store: false, os: 'windows' }),
  snapshot: async () => snap(),
  details: async (id): Promise<Details> => {
    const f = find(id)
    return {
      id, files: f.files.map((x) => ({ ...x })), peers: f.t.peers ? peers.map((p) => ({ ...p })) : [],
      map: b64(f.cells), pieceCount: Math.ceil(f.t.total / (4 * MB)), pieceSize: 4 * MB,
      magnet: `magnet:?xt=urn:btih:${f.t.hash}`,
      trackers: ['https://torrent.ubuntu.com/announce', 'udp://tracker.opentrackr.org:1337/announce'],
      downLimit: 0, upLimit: 2 * MB,
    }
  },
  takeOpened: async () => (query.has('add') ? [query.get('add')!] : []),
  preview: async (source) => {
    await new Promise((r) => setTimeout(r, query.has('wait') ? 1e9 : 400))
    if (!/magnet:|\.torrent/i.test(source)) throw 'not a magnet link, web link or .torrent file'
    const f = fake('Sintel (2010) 4K', 5.2 * GB, 0, 'paused', 9 * MB, [
      ['Sintel.mkv', 0.94], ['Sintel — director’s commentary.mkv', 0.052], ['Art/Concept 01.png', 0.003],
      ['Art/Concept 02.png', 0.003], ['Subtitles/English.srt', 0.0001], ['Subtitles/Oʻzbekcha.srt', 0.0001], ['Subtitles/Русский.srt', 0.0001],
    ])
    if (query.has('risky')) f.files.push(
      { id: 7, path: 'Sintel.mkv.exe', size: 3 * MB, have: 0, included: true, risk: 'disguised' },
      { id: 8, path: 'Codec/setup.exe', size: 9 * MB, have: 0, included: true, risk: 'program' },
    )
    return { hash: f.t.hash, name: f.t.name, total: f.t.total, files: f.files, existing: null }
  },
  cancelPreview: async () => {},
  forgetPreview: async () => {},
  conflicts: async () => (query.has('conflicts') ? 2 : 0),
  add: async (_h, _f, _o, paused) => {
    const f = fake('Sintel (2010) 4K', 5.2 * GB, 0, paused ? 'paused' : 'downloading', 9 * MB, [['Sintel.mkv', 1]])
    fakes.unshift(f)
    return f.t.id
  },
  freeSpace: async () => (query.has('full') ? 3.1 : 212) * GB,
  share: async (path) => {
    for (shared = 0; shared < 1; shared += 0.04) await new Promise((r) => setTimeout(r, query.has('wait') && shared > 0.6 ? 1e9 : 60))
    const f = fake(path.split(/[\\/]/).pop()!, 3.4 * GB, 1, 'seeding')
    f.t.shared = true
    f.t.uploaded = 0
    fakes.unshift(f)
    return f.t.id
  },
  shareProgress: async () => [shared * 3.4 * GB, 3.4 * GB],
  cancelShare: async () => {},
  newVersion: async () => '0.5.0',
  openReleasePage: async () => {},
  setPaused: async (id, paused) => {
    const t = find(id).t
    const whole = t.have >= t.total
    t.state = paused ? (whole ? 'done' : 'paused') : whole ? 'seeding' : 'downloading'
  },
  startNow: async (id) => void (find(id).t.state = 'downloading'),
  setAllPaused: async () => {},
  setLimits: async () => {},
  setTrackers: async () => {},
  recheck: async (id) => void (find(id).t.state = 'checking'),
  moveTo: async (id) => void (find(id).t.moving = 0.37),
  cancelMove: async (id) => void (find(id).t.moving = null),
  lookForOthers: async () => query.has('others') ? [
    { key: 0, client: 'qBittorrent', name: 'Большой Бак 4K', size: 2.4 * GB, folder: 'D:\\Кино\\Большой Бак 4K', shape: 'ready', paused: false },
    { key: 1, client: 'qBittorrent', name: 'debian-13.3.0-amd64-DVD-1.iso', size: 3.9 * GB, folder: 'D:\\Загрузки', shape: 'known', paused: false },
    { key: 2, client: 'qBittorrent', name: 'Старый архив', size: 48 * GB, folder: 'F:\\Архив', shape: 'missing', paused: true },
    { key: 3, client: 'µTorrent', name: 'Лекции по физике', size: 11.2 * GB, folder: 'D:\\Учёба\\Лекции по физике', shape: 'ready', paused: true },
    { key: 4, client: 'µTorrent', name: 'Tears of Steel', size: 6 * GB, folder: 'D:\\Кино', shape: 'fresh', paused: false },
  ] : [],
  import: async () => (await new Promise((r) => setTimeout(r, 300)), 0),
  feeds: async () => feeds.map((f) => ({ ...f })),
  addFeed: async (url) => { await new Promise((r) => setTimeout(r, 400)); feeds.push({ url, title: new URL(url).host, auto: false, must: '', mustNot: '', once: true, folder: '', checkedAt: Date.now() / 1000, error: null, items: [] }) },
  changeFeed: async (url, c) => void (feeds = feeds.map((f) => (f.url === url ? { ...f, ...c } : f))),
  removeFeed: async (url) => void (feeds = feeds.filter((f) => f.url !== url)),
  checkFeeds: async () => {},
  remote: async () => remote(),
  setRemote: async (on) => ((phone = on), remote()),
  renewRemote: async () => remote(),
  links: async () => {
    const all: Link[] = [
      { name: 'AmneziaVPN', v4: '10.8.1.4', vpn: true },
      { name: 'Ethernet', v4: '192.168.1.20', vpn: false },
      { name: 'Wi-Fi', v4: '192.168.1.31', vpn: false },
    ]
    return query.has('blocked') ? all.slice(1) : all
  },
  checkProxy: async () => {
    await new Promise((r) => setTimeout(r, 500))
    throw 'the proxy does not answer'
  },
  startsAtLogin: async () => false,
  startAtLogin: async () => {},
  remove: async (id) => void fakes.splice(fakes.findIndex((f) => f.t.id === id), 1),
  selectFiles: async (id, files) => find(id).files.forEach((f) => (f.included = files.includes(f.id))),
  setSettings: async (s) => void (settings = s),
  setSlow: async (on) => void (settings = { ...settings, slow: on }),
  reveal: async () => {},
  copyText: async (text) => navigator.clipboard.writeText(text),
  openFile: async () => {},
  streamUrl: async () => 'http://127.0.0.1:50000/demo',
  setLabels: async () => {},
  magnetHandler: async () => false,
  takeMagnetLinks: async () => {},
  ready: async () => {},
  setTheme: async () => {},
  onTick: async (f) => {
    const { store } = await import('./store.svelte')
    // Start with a full river instead of an empty one.
    for (; clock < 92; clock += 0.5) {
      advance(clock, 0)
      f(snap())
      store.samples.at(-1)!.at = performance.now() - (92 - clock) * 1000
    }
    const timer = setInterval(() => {
      advance((clock += 0.5), 0.5)
      f(snap())
    }, 500)
    return () => clearInterval(timer)
  },
  onOpened: async () => () => {},
  onFeeds: async () => () => {},
  onTrouble: async () => () => {},
  onUpdate: async (f) => {
    if (query.has('news')) setTimeout(f, 300)
    return () => {}
  },
  onDrag: async (hover) => {
    addEventListener('dragenter', () => hover(['film.torrent']))
    return () => {}
  },
  pickTorrents: async () => ['Sintel.torrent'],
  pickFile: async () => 'E:\\Видео\\Свадьба.mp4',
  pickFolder: async () => 'E:\\Отпуск 2026',
}
