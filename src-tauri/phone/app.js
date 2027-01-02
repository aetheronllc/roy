// The page Roy shows on a phone. Every request is signed with the key from the QR code. The key
// stays in the part of the address that browsers never send.
'use strict'

const TEXTS = {
  en: {
    add: 'Add', link: 'Magnet link or address', slow: 'Slow mode', empty: 'Nothing here yet.', of: 'of', left: 'left',
    added: 'Added', adding: 'Looking for the files…', away: 'Roy does not answer. Is the computer on, and are both on the same network?',
    key: 'Scan the code in Roy again: Settings, Network.', pause: 'Pause', resume: 'Resume', units: ['B', 'KB', 'MB', 'GB', 'TB'], s: '/s',
    checking: 'Checking files', downloading: 'Downloading', queued: 'In the queue', seeding: 'Seeding', paused: 'Paused', done: 'Done', error: 'Stopped by an error',
    searching: 'Looking for peers', blocked: 'The VPN or proxy is off. Downloads are waiting.', min: 'min', h: 'h', d: 'd',
    errors: {},
  },
  ru: {
    add: 'Добавить', link: 'Magnet-ссылка или адрес', slow: 'Тихий режим', empty: 'Пока пусто.', of: 'из', left: 'ещё',
    added: 'Добавлено', adding: 'Ищем файлы…', away: 'Roy не отвечает. Компьютер включён? Оба в одной сети?',
    key: 'Отсканируйте код в Roy ещё раз: Настройки, Сеть.', pause: 'Пауза', resume: 'Продолжить', units: ['Б', 'КБ', 'МБ', 'ГБ', 'ТБ'], s: '/с',
    checking: 'Проверка файлов', downloading: 'Скачивается', queued: 'В очереди', seeding: 'Раздаётся', paused: 'На паузе', done: 'Готово', error: 'Остановлен из-за ошибки',
    searching: 'Поиск пиров', blocked: 'VPN или прокси не работает. Загрузки ждут.', min: 'мин', h: 'ч', d: 'дн',
    errors: {
      'not a magnet link': 'Это не magnet-ссылка и не адрес в интернете.', 'nobody has this torrent': 'Пока ни у кого нет этого торрента.',
      'the VPN or proxy is off': 'VPN или прокси не работает.', 'error sending request': 'Адрес не отвечает.',
      'error decoding torrent': 'По этому адресу нет торрента.', 'Roy is starting': 'Roy запускается, попробуйте ещё раз.',
    },
  },
  uz: {
    add: 'Qoʻshish', link: 'Magnet havola yoki manzil', slow: 'Sokin rejim', empty: 'Hozircha boʻsh.', of: '/', left: 'yana',
    added: 'Qoʻshildi', adding: 'Fayllar qidirilmoqda…', away: 'Roy javob bermayapti. Kompyuter yoqilganmi? Ikkalasi bir tarmoqdami?',
    key: 'Roy’dagi kodni qayta skanerlang: Sozlamalar, Tarmoq.', pause: 'Pauza', resume: 'Davom ettirish', units: ['B', 'KB', 'MB', 'GB', 'TB'], s: '/s',
    checking: 'Fayllar tekshirilmoqda', downloading: 'Yuklanmoqda', queued: 'Navbatda', seeding: 'Tarqatilmoqda', paused: 'Pauzada', done: 'Tayyor', error: 'Xato sababli toʻxtadi',
    searching: 'Pirlar qidirilmoqda', blocked: 'VPN yoki proksi ishlamayapti. Yuklamalar kutmoqda.', min: 'daq', h: 'soat', d: 'kun',
    errors: {
      'not a magnet link': 'Bu magnet havola ham, internet manzil ham emas.', 'nobody has this torrent': 'Hozircha bu torrent hech kimda yoʻq.',
      'the VPN or proxy is off': 'VPN yoki proksi ishlamayapti.', 'error sending request': 'Manzil javob bermayapti.',
      'error decoding torrent': 'Bu manzilda torrent yoʻq.', 'Roy is starting': 'Roy ishga tushmoqda, yana urinib koʻring.',
    },
  },
}

// ---- signing: SHA-256 by hand, because browsers give theirs only to https pages ----

const K = [], H0 = []
for (let n = 2; K.length < 64; n++) {
  let prime = true
  for (let d = 2; d * d <= n; d++) if (n % d === 0) prime = false
  if (!prime) continue
  const part = (x) => Math.floor((x - Math.floor(x)) * 2 ** 32)
  if (H0.length < 8) H0.push(part(Math.sqrt(n)))
  K.push(part(Math.cbrt(n)))
}

function sha256(bytes) {
  const size = (((bytes.length + 8) >> 6) + 1) * 64
  const m = new Uint8Array(size)
  m.set(bytes)
  m[bytes.length] = 0x80
  const view = new DataView(m.buffer)
  view.setUint32(size - 8, Math.floor((bytes.length * 8) / 2 ** 32))
  view.setUint32(size - 4, (bytes.length * 8) >>> 0)
  const h = [...H0], w = new Uint32Array(64)
  const rot = (x, n) => (x >>> n) | (x << (32 - n))
  for (let at = 0; at < size; at += 64) {
    for (let i = 0; i < 16; i++) w[i] = view.getUint32(at + i * 4)
    for (let i = 16; i < 64; i++) {
      const a = w[i - 15], b = w[i - 2]
      w[i] = w[i - 16] + w[i - 7] + (rot(a, 7) ^ rot(a, 18) ^ (a >>> 3)) + (rot(b, 17) ^ rot(b, 19) ^ (b >>> 10))
    }
    let [a, b, c, d, e, f, g, x] = h
    for (let i = 0; i < 64; i++) {
      const t = (x + (rot(e, 6) ^ rot(e, 11) ^ rot(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + w[i]) | 0
      const u = ((rot(a, 2) ^ rot(a, 13) ^ rot(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) | 0
      x = g; g = f; f = e; e = (d + t) | 0; d = c; c = b; b = a; a = (t + u) | 0
    }
    ;[a, b, c, d, e, f, g, x].forEach((v, i) => (h[i] = (h[i] + v) | 0))
  }
  const out = new Uint8Array(32)
  h.forEach((v, i) => new DataView(out.buffer).setInt32(i * 4, v))
  return out
}

function hmac(key, text) {
  const pad = (x) => Uint8Array.from({ length: 64 }, (_, i) => (key[i] ?? 0) ^ x)
  const join = (a, b) => { const r = new Uint8Array(a.length + b.length); r.set(a); r.set(b, a.length); return r }
  const inner = sha256(join(pad(0x36), new TextEncoder().encode(text)))
  return [...sha256(join(pad(0x5c), inner))].map((b) => b.toString(16).padStart(2, '0')).join('')
}

// Node checks the above against Rust; the rest needs a page.
if (typeof document === 'undefined') globalThis.hmac = hmac
else start()

function start() {
  const $ = (id) => document.getElementById(id)
  const keep = { get: () => { try { return localStorage.getItem('roy') } catch { return null } }, set: (v) => { try { localStorage.setItem('roy', v) } catch {} } }
  const given = new URLSearchParams(location.hash.slice(1)).get('k')
  if (given) keep.set(given)
  const key = Uint8Array.from((given ?? keep.get() ?? '').match(/../g) ?? [], (h) => parseInt(h, 16))

  let t = TEXTS[navigator.language.slice(0, 2)] ?? TEXTS.en
  let session = null, count = 0, hues = {}, noteUntil = 0

  function label() {
    $('link').placeholder = t.link
    $('link').ariaLabel = t.link
    $('go').textContent = t.add
    $('slow').textContent = t.slow
  }

  function note(text, bad, ms = 6000) {
    if (!text && Date.now() < noteUntil) return
    noteUntil = text ? Date.now() + ms : 0
    $('note').hidden = !text
    $('note').textContent = text ?? ''
    $('note').className = bad ? 'bad' : ''
  }

  async function ask(body, again = true) {
    if (!session) {
      session = await (await fetch('hello', { method: 'POST' })).text()
      count = 0
    }
    const text = JSON.stringify(body), n = ++count
    const r = await fetch('api', {
      method: 'POST', body: text,
      headers: { 'x-roy': `${session}.${n}.${hmac(key, `${session}\n${n}\n${text}`)}` },
    })
    if (r.status === 401 && again) {
      session = null
      return ask(body, false)
    }
    if (r.status === 401) throw new Error('key')
    const answer = await r.json()
    if (answer.error) throw new Error(answer.error)
    return answer
  }
  // One after another: the computer expects the numbers in order.
  let line = Promise.resolve()
  const send = (body) => (line = line.catch(() => {}).then(() => ask(body)))

  const explain = (e) => t.errors[Object.keys(t.errors).find((k) => e.includes(k))] ?? e

  const short = (n) => n.toLocaleString(document.documentElement.lang, { maximumFractionDigits: n < 10 ? 2 : n < 100 ? 1 : 0 })
  function parts(b, min = 0) {
    let u = min, n = b / 1024 ** min
    while (n >= 1000 && u < 4) (n /= 1024), u++
    return [u ? short(n) : String(Math.round(n)), t.units[u]]
  }
  const size = (b) => parts(b).join('\u00a0')
  const speed = (b) => { const [n, u] = b < 1024000 ? [String(Math.round(b / 1024)), t.units[1]] : parts(b); return [n, u + t.s] }
  function time(s) {
    const m = Math.max(1, Math.round(s / 60))
    return m < 60 ? `${m} ${t.min}` : m < 2880 ? `${Math.round(m / 60)} ${t.h}` : `${Math.round(m / 1440)} ${t.d}`
  }

  /** The same way the computer picks colours. */
  function paint(hashes) {
    const used = Array(9).fill(0), next = {}
    for (const h of hashes) if (h in hues) used[(next[h] = hues[h])]++
    for (const h of hashes) {
      if (h in next) continue
      const from = parseInt(h.slice(0, 6), 16) % 9
      let best = from
      for (let i = 0; i < 9; i++) if (used[(from + i * 2) % 9] < used[best]) best = (from + i * 2) % 9
      used[(next[h] = best)]++
    }
    hues = next
  }

  const ICONS = { pause: 'M7 5v10M13 5v10', play: 'M7 4.8v10.4l8.4-5.2z', up: 'M10 16V4M5 9l5-5 5 5', check: 'M4.5 10.5l3.7 3.7 7.3-8', alert: 'M10 5v6M10 14.2v.3' }
  function icon(name) {
    const ns = 'http://www.w3.org/2000/svg'
    const s = document.createElementNS(ns, 'svg'), p = document.createElementNS(ns, 'path')
    for (const [k, v] of Object.entries({ width: 22, height: 22, viewBox: '0 0 20 20', fill: name === 'play' ? 'currentColor' : 'none', stroke: 'currentColor', 'stroke-width': 1.7, 'stroke-linecap': 'round', 'stroke-linejoin': 'round' })) s.setAttribute(k, v)
    p.setAttribute('d', ICONS[name])
    s.append(p)
    return s
  }

  function ribbon(c, item) {
    const w = (c.width = Math.round(c.clientWidth * devicePixelRatio)), h = (c.height = Math.round(10 * devicePixelRatio))
    const g = c.getContext('2d'), css = getComputedStyle(c)
    g.fillStyle = css.getPropertyValue('--track')
    g.fillRect(0, 0, w, h)
    g.fillStyle = css.getPropertyValue('--hue')
    if (!item.map) return g.fillRect(0, 0, item.total ? (w * item.have) / item.total : 0, h)
    const cells = Uint8Array.from(atob(item.map), (x) => x.charCodeAt(0))
    cells.forEach((v, i) => {
      if (v === 255 || !v) return
      const a = Math.floor((i * w) / cells.length)
      g.globalAlpha = v / 254
      g.fillRect(a, 0, Math.ceil(((i + 1) * w) / cells.length) - a, h)
    })
  }

  const rows = new Map()
  function row(item) {
    let r = rows.get(item.id)
    if (!r) {
      const make = (tag, cls) => Object.assign(document.createElement(tag), { className: cls })
      r = { li: make('li', ''), act: make('button', ''), name: make('div', 'name'), map: make('canvas', ''), a: make('span', ''), b: make('span', '') }
      const facts = make('div', 'facts'), body = make('div', '')
      facts.append(r.a, r.b)
      body.append(r.name, r.map, facts)
      r.li.append(r.act, body)
      rows.set(item.id, r)
    }
    const on = ['downloading', 'queued', 'seeding', 'checking'].includes(item.state)
    const look = item.state === 'seeding' ? 'up' : item.state === 'done' ? 'check' : item.state === 'error' ? 'alert' : on ? 'pause' : 'play'
    r.li.style.setProperty('--hue', `var(--h${hues[item.hash]})`)
    if (r.look !== look) r.act.replaceChildren(icon((r.look = look)))
    r.act.ariaLabel = `${on ? t.pause : t.resume}: ${item.name}`
    r.act.onclick = () => act({ do: on ? 'pause' : 'resume', id: item.id })
    r.name.textContent = item.name
    const whole = item.have >= item.total
    r.a.textContent = whole ? size(item.total) : `${size(item.have)} ${t.of} ${size(item.total)}`
    const moving = item.state === 'downloading' && item.down > 1023
    r.b.textContent = moving ? `${speed(item.down).join('\u00a0')}, ${t.left} ${time((item.total - item.have) / item.down)}`
      : item.state === 'seeding' && item.up > 1023 ? `↑ ${speed(item.up).join('\u00a0')}`
      : item.state === 'downloading' && !item.peers ? t.searching : t[item.state]
    return r
  }

  function show(s) {
    t = TEXTS[s.lang] ?? t
    document.documentElement.lang = s.lang || navigator.language
    label()
    const [n, u] = speed(s.down)
    $('down').textContent = n
    $('unit').textContent = u
    $('up').textContent = `↑ ${speed(s.up).join('\u00a0')}`
    $('slow').setAttribute('aria-pressed', s.slow)
    paint(s.torrents.map((x) => x.hash))
    const list = s.torrents.map((x) => [row(x), x])
    for (const id of rows.keys()) if (!s.torrents.some((x) => x.id === id)) rows.delete(id)
    const lis = list.map(([r]) => r.li)
    if (!lis.length) lis.push(Object.assign(document.createElement('li'), { className: 'empty', textContent: t.empty }))
    const now = [...$('list').children]
    if (now.length !== lis.length || now.some((x, i) => x !== lis[i])) $('list').replaceChildren(...lis)
    for (const [r, x] of list) ribbon(r.map, x)
    if (s.note) note(s.note.added ? `${t.added}: ${s.note.added}` : explain(s.note.failed), !s.note.added)
    else if (s.blocked) note(t.blocked, true, 0)
    else note(null)
  }

  let timer
  async function refresh() {
    clearTimeout(timer)
    try {
      show(await send({ do: 'list' }))
    } catch (e) {
      note(e.message === 'key' ? t.key : t.away, true, 0)
    }
    timer = setTimeout(refresh, document.hidden ? 15000 : 1200)
  }
  async function act(body) {
    try {
      await send(body)
    } catch (e) {
      note(e.message === 'key' ? t.key : e instanceof TypeError ? t.away : explain(e.message), true)
    }
    refresh()
  }

  $('slow').onclick = () => act({ do: 'slow', on: $('slow').getAttribute('aria-pressed') !== 'true' })
  $('add').onsubmit = (e) => {
    e.preventDefault()
    const link = $('link').value.trim()
    if (!link) return
    $('link').value = ''
    $('link').blur()
    note(t.adding, false, 20000)
    act({ do: 'add', link })
  }
  document.addEventListener('visibilitychange', () => document.hidden || refresh())
  label()
  if (key.length) refresh()
  else note(t.key, true, 0)
}
