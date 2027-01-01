// Presses the buttons of the real app on Windows, for GitHub's machines only: it writes to the
// real AppData. WebView2 ignores tauri-driver there, so this goes through the debug port of a
// build made just for the test:
//
//     node e2e/windows.mjs config > port.json
//     npx tauri build --no-bundle --config port.json
//     node e2e/windows.mjs

import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { existsSync, mkdirSync, openSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'

if (process.argv[2] === 'config') {
  const { app } = JSON.parse(readFileSync('src-tauri/tauri.conf.json'))
  app.windows[0].additionalBrowserArgs =
    '--remote-debugging-port=9222 --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection'
  console.log(JSON.stringify({ app: { windows: app.windows } }))
  process.exit()
}
if (!process.env.CI) throw new Error('not on your own computer')

const { chromium } = await import('playwright-core')
const root = join(process.env.RUNNER_TEMP, 'Проверка Roy')
const downloads = join(root, 'Загрузки')
const data = join(process.env.APPDATA, 'uz.aetheron.roy')
for (const d of [downloads, data, 'smoke']) mkdirSync(d, { recursive: true })
writeFileSync(join(data, 'settings.json'), JSON.stringify({ folder: downloads, lang: 'en', upnp: false }))

const release = (name) => join('src-tauri', 'target', 'release', name)
const swarm = spawn(release('examples/local_swarm.exe'), [join(root, 'swarm'), '60'])
const magnet = await new Promise((ok) => swarm.stdout.once('data', (d) => ok(String(d).trim())))
const log = openSync('smoke/windows.log', 'w')
const app = spawn(release('roy.exe'), [], { stdio: ['ignore', log, log] })

let page
const errors = []
/** Folders open in Explorer. */
const explorer = () =>
  decodeURI(execFileSync('powershell', ['-NoProfile', '-Command',
    '(New-Object -ComObject Shell.Application).Windows() | ForEach-Object { $_.LocationURL }'], { encoding: 'utf8' }))
const closeExplorer = () =>
  execFileSync('powershell', ['-NoProfile', '-Command',
    '(New-Object -ComObject Shell.Application).Windows() | ForEach-Object { $_.Quit() }'])
async function opens(folder) {
  for (let i = 0; i < 20; i++) {
    if (explorer().includes(folder)) return closeExplorer()
    await sleep(500)
  }
  assert.fail(`Explorer did not open ${folder}, it shows: ${explorer() || 'nothing'}`)
}
const button = (name) => page.getByRole('button', { name, exact: true }).click()
const menu = async (name) => {
  await page.locator('[data-id]').first().click({ button: 'right' })
  await page.getByRole('menuitem', { name, exact: true }).click()
}
const empty = () => page.getByText('Drop a torrent here').waitFor()
async function download() {
  await button('Add torrent')
  await page.fill('#src', magnet)
  await button('Continue')
  await page.getByRole('button', { name: /^Download \d/ }).click()
  await page.waitForFunction(() => document.querySelector('[data-id] .state')?.innerText === 'Seeding')
}

const steps = {
  'side panel: open folder': async () => {
    await download()
    await button('Open folder')
    await opens('Загрузки/Demo')
  },
  'menu: open folder': async () => {
    await menu('Open folder')
    await opens('Загрузки/Demo')
  },
  'menu: copy the link': async () => {
    await menu('Copy magnet link')
    await page.getByText('Magnet link copied').waitFor()
    const copied = execFileSync('powershell', ['-NoProfile', '-Command', 'Get-Clipboard'], { encoding: 'utf8' })
    assert.match(copied, /^magnet:\?xt=urn:btih:[0-9a-f]{40}/)
  },
  'menu: pause and seed': async () => {
    await menu('Stop seeding')
    await page.locator('.state', { hasText: 'Done' }).waitFor()
    await menu('Seed')
    await page.locator('.state', { hasText: 'Seeding' }).waitFor()
  },
  'menu: remove, keep files': async () => {
    await menu('Remove')
    await button('Remove, keep files')
    await empty()
    assert.ok(existsSync(join(downloads, 'Demo', 'Film.mkv')))
  },
  'menu: remove with files': async () => {
    await download()
    await menu('Remove')
    await button('Delete files too')
    await empty()
    assert.ok(!existsSync(join(downloads, 'Demo')))
    assert.ok(existsSync(downloads))
  },
  'own files: open folder, remove, originals stay': async () => {
    const mine = join(root, 'Мои файлы')
    mkdirSync(mine)
    writeFileSync(join(mine, 'a.txt'), 'a'.repeat(200_000))
    writeFileSync(join(mine, 'b.txt'), 'b'.repeat(200_000))
    await page.evaluate((path) => window.__TAURI_INTERNALS__.invoke('share', { path }), mine)
    await page.locator('[data-id]').first().waitFor()
    await menu('Open folder')
    await opens('Мои файлы')
    await menu('Remove')
    await page.locator('dialog footer .main').click()
    await empty()
    assert.ok(existsSync(join(mine, 'a.txt')) && existsSync(join(mine, 'b.txt')))
  },
}

let failed = 0
try {
  for (let i = 0; i < 60 && !page; i++) {
    await sleep(1000)
    const browser = await chromium.connectOverCDP('http://127.0.0.1:9222').catch(() => null)
    page = browser?.contexts()[0]?.pages()[0]
  }
  assert.ok(page, 'no debug port: was the app built with the config above?')
  page.setDefaultTimeout(20_000)
  page.on('pageerror', (e) => errors.push(String(e)))
  for (const [name, step] of Object.entries(steps)) {
    await step()
    console.log('ok   ', name)
  }
  assert.deepEqual(errors, [], 'no script errors')
} catch (e) {
  failed = 1
  console.log('FAIL ', e)
  await page?.screenshot({ path: 'smoke/windows-failed.png' }).catch(() => {})
  console.log('script errors:', errors, '\n', readFileSync('smoke/windows.log', 'utf8'))
}
app.kill()
swarm.kill()
process.exit(failed)
