// Drives the built app like a person would, with a swarm on localhost:
//
//     (cd src-tauri && cargo build --release --example local_swarm)
//     npx tauri build --no-bundle      (last: cargo leaves a development build in its place)
//     npm run e2e
//
// Linux only: needs tauri-driver, WebKitWebDriver and xdotool. macOS has no driver for its web
// view, and on GitHub's Windows machines the one for WebView2 does not connect.

import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { after, before, test } from 'node:test'
import { setTimeout as sleep } from 'node:timers/promises'
import { KEYS, Roy, startDriver } from './driver.mjs'

const bin = (p) => resolve(`src-tauri/target/release/${p}`)
const MB = 1024 * 1024

const home = mkdtempSync(join(tmpdir(), 'roy-e2e-'))
const downloads = join(home, 'Downloads')
const data = join(home, 'data', 'uz.aetheron.roy')
const swarmDir = join(home, 'swarm')
const env = {
  HOME: home, XDG_DATA_HOME: join(home, 'data'), XDG_CONFIG_HOME: join(home, 'config'), XDG_CACHE_HOME: join(home, 'cache'),
}
const sha = (p) => createHash('sha256').update(readFileSync(p)).digest('hex')

let driver, swarm, web, webUrl, magnet, roy
const outside = [] // requests that only an injected script would make

function setSettings(s) {
  mkdirSync(data, { recursive: true })
  writeFileSync(join(data, 'settings.json'), JSON.stringify({ folder: downloads, lang: 'en', upnp: false, ...s }))
}
const settings = () => JSON.parse(readFileSync(join(data, 'settings.json')))

/** A torrent nobody seeds, with any names we like. */
function torrent(name, files) {
  const s = (v) => `${Buffer.byteLength(v)}:${v}`
  const list = files.map((f) => `d6:lengthi100e4:pathl${f.split('/').map(s).join('')}ee`).join('')
  const pieces = 'h'.repeat(20 * Math.ceil((files.length * 100) / 16384))
  return Buffer.from(`d4:infod5:filesl${list}e4:name${s(name)}12:piece lengthi16384e6:pieces${s(pieces)}ee`)
}

/** Collects errors in the page, which otherwise pass without a trace. */
const watchErrors = () =>
  roy.js(() => {
    window.broken = []
    addEventListener('error', (e) => window.broken.push(e.message))
    addEventListener('unhandledrejection', (e) => window.broken.push(String(e.reason)))
  })

async function addLink(link) {
  await roy.click('Add torrent')
  await roy.type('#src', link)
  await roy.click('Continue')
}

before(async () => {
  rmSync(data, { recursive: true, force: true })
  mkdirSync(downloads, { recursive: true })
  swarm = spawn(bin('examples/local_swarm'), [swarmDir, '120'])
  magnet = await new Promise((ok) => swarm.stdout.once('data', (d) => ok(String(d).trim())))
  const routes = {
    '/demo.torrent': () => readFileSync(join(swarmDir, 'demo.torrent')),
    '/xss.torrent': () =>
      torrent('<img src=x onerror="window.pwned=1">', [
        `<script>window.pwned=1<${'\u2215'}script>.txt`,
        `<svg onload=window.pwned=1>.mkv`,
      ]),
    '/page.html': () => Buffer.from('<html>hello</html>'),
  }
  web = createServer((q, r) => {
    if (!routes[q.url]) outside.push(q.url)
    r.writeHead(routes[q.url] ? 200 : 404, { 'access-control-allow-origin': '*' })
    r.end(routes[q.url]?.())
  })
  await new Promise((ok) => web.listen(0, '127.0.0.1', ok))
  webUrl = `http://127.0.0.1:${web.address().port}`
  driver = await startDriver(env)
})

after(async () => {
  await roy?.quit().catch(() => {})
  driver?.kill()
  swarm?.kill()
  web?.close()
  await sleep(500)
  rmSync(home, { recursive: true, force: true, maxRetries: 5 })
})

test('starts empty and explains what to do', async () => {
  setSettings({ downLimit: 20 * MB })
  roy = await Roy.launch(bin('roy'))
  await roy.sees('Drop a torrent here')
  await watchErrors()
})

test('refuses nonsense with a clear message', async () => {
  await addLink('hello')
  await roy.sees('not a magnet link, web link or .torrent file')
  await roy.click('Close')
  await addLink(`${webUrl}/page.html`)
  await roy.sees('error decoding torrent')
  await roy.key(KEYS.esc)
  await roy.until('the sheet to close', () => !document.querySelector('dialog'))
})

test('names with HTML in them stay text', async () => {
  await addLink(`${webUrl}/xss.torrent`)
  await roy.sees('<img src=x onerror=')
  await roy.click('Add paused')
  await roy.until('the row', () => document.querySelector('[data-id] .name')?.textContent.startsWith('<img src=x'))
  await roy.sees('<svg onload=')
  await sleep(500)
  assert.equal(await roy.js(() => window.pwned ?? null), null)
  assert.equal(await roy.js(() => document.querySelectorAll('.row img, aside img, aside script').length), 0)
  await roy.click('Remove')
  await roy.click('Delete files too')
  await roy.sees('Drop a torrent here')
  assert.deepEqual(outside, [])
})

test('the page is locked down', async () => {
  const r = await roy.jsAsync(async (url) => {
    const out = {}
    try { out.eval = new Function('return 1')() } catch { out.eval = 'blocked' }
    out.fetch = await fetch(url + '/leak').then(() => 'sent', () => 'blocked')
    out.image = await new Promise((ok) => {
      const i = new Image()
      i.onload = () => ok('sent')
      i.onerror = () => ok('blocked')
      i.src = url + '/leak.png'
    })
    const ipc = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args).then(() => 'allowed', () => 'denied')
    out.openUrl = await ipc('plugin:opener|open_url', { url: 'https://example.com' })
    out.openPath = await ipc('plugin:opener|open_path', { path: '/etc/passwd' })
    out.save = await ipc('plugin:dialog|save', { options: {} })
    out.newWindow = await ipc('plugin:webview|create_webview_window', { options: { label: 'x', url: 'https://example.com' } })
    return out
  }, webUrl)
  assert.deepEqual(r, {
    eval: 'blocked', fetch: 'blocked', image: 'blocked',
    openUrl: 'denied', openPath: 'denied', save: 'denied', newWindow: 'denied',
  })
  const before = await roy.js(() => location.href)
  await roy.js((u) => void (location.href = u), `${webUrl}/page.html`)
  await sleep(1000)
  assert.equal(await roy.js(() => location.href), before)
  assert.deepEqual(outside, [])
})

test('magnet link: pick files, download, pause, resume, finish', async () => {
  await addLink(magnet)
  await roy.sees('Film.mkv')
  await roy.click('Notes.txt') // leave this one out
  await roy.click('Download 120')
  await roy.until('progress', () => /\d\sMB\/s/.test(document.querySelector('[data-id] .big')?.innerText ?? ''))
  await roy.shot('downloading')

  await roy.click('Pause: Demo')
  await roy.sees('Paused')
  const have = () => roy.js(() => document.querySelector('[data-id] .facts').innerText)
  await sleep(700)
  const a = await have()
  await sleep(1200)
  assert.equal(await have(), a, 'nothing arrives while paused')

  await roy.click('Resume: Demo')
  await roy.until('the end', () => document.querySelector('[data-id] .state')?.innerText === 'Seeding')
  assert.equal(sha(join(downloads, 'Demo/Film.mkv')), sha(join(swarmDir, 'Demo/Film.mkv')))
})

test('the left out file can be added later', async () => {
  await roy.click('Notes.txt')
  await roy.until('it to arrive', () => !document.querySelector('aside input[aria-label="Notes.txt"]')?.disabled)
  for (let i = 0; i < 50 && !existsSync(join(downloads, 'Demo/Extras/Notes.txt')); i++) await sleep(100)
  await sleep(1000)
  assert.equal(readFileSync(join(downloads, 'Demo/Extras/Notes.txt'), 'utf8'), 'Hello from the swarm\n')
})

test('the same torrent is not added twice', async () => {
  await addLink(`${webUrl}/demo.torrent`)
  await roy.sees('already in the list')
  await roy.key(KEYS.enter)
  await roy.until('the sheet to close', () => !document.querySelector('dialog'))
  assert.equal(await roy.js(() => document.querySelectorAll('[data-id]').length), 1)
})

/** Types a path into the system's own folder dialog. */
async function pickInDialog(path) {
  const x = (...a) => execFileSync('xdotool', a, { encoding: 'utf8' }).trim()
  const open = () => {
    try {
      return x('search', '--onlyvisible', '--name', 'Select|Open|Choose').split('\n').pop()
    } catch {
      return '' // xdotool fails when it finds nothing
    }
  }
  for (let i = 0; i < 50 && !open(); i++) await sleep(100)
  // The dialog is still loading when it appears and may swallow keys, so look and try again.
  for (let i = 0; i < 6 && open(); i++) {
    x('windowactivate', '--sync', open())
    await sleep(600)
    x('key', 'ctrl+a')
    x('type', '--delay', '20', path)
    await sleep(400)
    x('key', 'Delete') // what the dialog has completed on its own
    x('key', 'Return')
    await sleep(800)
  }
  assert.equal(open(), '', 'the dialog is closed')
}

test('sharing a folder gives a link and never deletes the originals', async () => {
  const mine = join(home, 'Holiday')
  mkdirSync(join(mine, 'video'), { recursive: true })
  writeFileSync(join(mine, 'video', 'sea.mp4'), 'x'.repeat(300_000))
  await roy.click('Share files')
  await roy.click('Folder')
  await pickInDialog(mine)
  await roy.sees('Ready to share')
  const link = await roy.js(() => document.querySelector('.link-box').value)
  assert.match(link, /^magnet:\?xt=urn:btih:[0-9a-f]{40}&dn=Holiday/)
  await roy.shot('shared')
  await roy.key(KEYS.esc)
  await roy.sees('your files')
  await roy.click('Remove')
  await roy.sees('Your files stay where they are')
  assert.ok(!(await roy.text()).includes('Delete files too'))
  await roy.js(() => [...document.querySelectorAll('dialog footer button')].pop().click())
  await roy.gone('your files')
  assert.equal(readFileSync(join(mine, 'video', 'sea.mp4'), 'utf8').length, 300_000)
})

test('free space is shown before a download', async () => {
  await addLink(`${webUrl}/xss.torrent`)
  await roy.until('free space', () => /\d\s[GT]B free/.test(document.querySelector('dialog .hint')?.innerText ?? ''))
  await roy.key(KEYS.esc)
  await roy.until('the sheet to close', () => !document.querySelector('dialog'))
})

test('slow mode follows the clock', async () => {
  await roy.click('Settings')
  const set = (label, v) =>
    roy.js((label, v) => {
      const i = document.querySelector(`dialog input[aria-label="${label}"]`)
      i.value = v
      i.dispatchEvent(new Event('change', { bubbles: true }))
    }, label, v)
  const clock = (add) => new Date(Date.now() + add * 60_000).toTimeString().slice(0, 5)
  await roy.js(() => [...document.querySelectorAll('dialog label')].find((l) => l.innerText.includes('on a schedule')).querySelector('input').click())
  await roy.until('the hours', () => document.querySelector('dialog input[type=time]'))
  await set('Hours 1', clock(-60))
  await sleep(300)
  await set('Hours 2', clock(60))
  await roy.key(KEYS.esc)
  await roy.until('slow mode', () => document.querySelector('.slow').getAttribute('aria-pressed') === 'true')
  await roy.click('Settings')
  await roy.js(() => [...document.querySelectorAll('dialog label')].find((l) => l.innerText.includes('on a schedule')).querySelector('input').click())
  await roy.key(KEYS.esc)
  await roy.until('full speed', () => document.querySelector('.slow').getAttribute('aria-pressed') === 'false')
})

test('the right-click menu does what it says', async () => {
  const menu = () => roy.rightClick('[data-id]')
  const state = (s) => roy.until(s, (s) => document.querySelector('[data-id] .state').innerText === s, s)
  await menu()
  await roy.shot('menu')
  await roy.click('Stop seeding')
  await state('Done')
  await menu()
  await roy.click('Seed')
  await state('Seeding')
  await menu()
  await roy.click('Copy magnet link')
  await roy.sees('Magnet link copied')
  await menu()
  await roy.click('Open folder')
  await roy.until('the menu to close', () => !document.querySelector('[role=menu]'))
  await menu()
  await roy.click('Remove')
  await roy.sees('Remove “Demo”?')
  await roy.key(KEYS.esc)
  await roy.until('the sheet to close', () => !document.querySelector('dialog'))
  assert.deepEqual(await roy.js(() => window.broken ?? []), [], 'no script errors')
})

test('filters, search and keyboard', async () => {
  await roy.click('Downloading')
  await roy.sees('Nothing here right now')
  await roy.click('Show all')
  await roy.type('.find input', 'zzz')
  await roy.sees('Nothing matches')
  await roy.type('.find input', 'dem')
  await roy.until('the match', () => document.querySelectorAll('[data-id]').length === 1)
  await roy.key(KEYS.esc)
  await roy.key(KEYS.esc)
  await roy.until('no panel', () => !document.querySelector('aside'))
  await roy.key(KEYS.down)
  await roy.until('the panel', () => document.querySelector('aside'))
  await roy.js(() => document.activeElement?.blur())
  await roy.key(' ')
  await roy.until('stopped', () => document.querySelector('[data-id] .state').innerText === 'Done')
  await roy.key(' ')
  await roy.until('seeding', () => document.querySelector('[data-id] .state').innerText === 'Seeding')
})

test('settings apply at once and are saved', async () => {
  await roy.click('Slow mode')
  await roy.click('Settings')
  const choose = (label, v) =>
    roy.js((label, v) => {
      const s = [...document.querySelectorAll('dialog label')].find((l) => l.innerText.includes(label)).querySelector('select')
      s.value = v
      s.dispatchEvent(new Event('change', { bubbles: true }))
    }, label, v)
  await choose('Theme', 'dark')
  await roy.until('dark', () => document.documentElement.classList.contains('dark'))
  await choose('Language', 'ru')
  await roy.sees('Настройки')
  await roy.click('Закрыть')
  await roy.sees('Тихий режим')
  const s = settings()
  assert.deepEqual([s.slow, s.theme, s.lang, s.folder], [true, 'dark', 'ru', downloads])
})

test('a restart brings everything back', async () => {
  await roy.quit()
  await sleep(1000)
  roy = await Roy.launch(bin('roy'))
  await roy.sees('Раздаётся')
  assert.ok(await roy.js(() => document.documentElement.classList.contains('dark')))
  assert.equal(await roy.js(() => document.querySelectorAll('[data-id]').length), 1)
  await roy.shot('restarted')
})

test('removing keeps the files unless told otherwise', async () => {
  await roy.click('[data-id]')
  await roy.key(KEYS.del)
  await roy.click('Удалить, файлы оставить')
  await roy.sees('Перетащите сюда торрент')
  assert.ok(existsSync(join(downloads, 'Demo/Film.mkv')))
})

test('a .torrent from the command line; files on disk are noticed and reused', async () => {
  await roy.quit()
  await sleep(1000)
  setSettings({ downLimit: MB }) // at 1 MB/s, 120 MB again would take two minutes
  roy = await Roy.launch(bin('roy'), [join(swarmDir, 'demo.torrent')])
  await roy.sees('already in this folder')
  await roy.click('Download 120')
  await roy.until('seeding', () => document.querySelector('[data-id] .state')?.innerText === 'Seeding')
  await roy.click('Remove')
  await roy.click('Delete files too')
  await roy.sees('Drop a torrent here')
  assert.ok(!existsSync(join(downloads, 'Demo')))
  assert.ok(existsSync(downloads))
})
