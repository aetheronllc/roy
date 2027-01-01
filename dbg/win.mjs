import { chromium } from 'playwright-core'
import { spawn, execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, writeFileSync, readdirSync, openSync, readFileSync } from 'node:fs'
import { setTimeout as sleep } from 'node:timers/promises'
const ps = (c) => { try { return execFileSync('powershell', ['-NoProfile', '-Command', c], { encoding: 'utf8' }).trim() } catch (e) { return 'PS ERR ' + e.message.slice(0, 300) } }
const windows = () => ps("(New-Object -ComObject Shell.Application).Windows() | % { $_.LocationURL }")
const data = process.env.APPDATA + '\\uz.aetheron.roy', dl = 'D:\\Загрузки Roy'
mkdirSync(data, { recursive: true }); mkdirSync(dl, { recursive: true })
writeFileSync(data + '\\settings.json', JSON.stringify({ folder: dl, lang: 'en', upnp: false }))
mkdirSync('D:\\swarm', { recursive: true })
const swarm = spawn('src-tauri\\target\\release\\examples\\local_swarm.exe', ['D:\\swarm', '60'])
const magnet = await new Promise((ok) => swarm.stdout.once('data', (d) => ok(String(d).trim())))
const log = openSync('app.log', 'w')
const app = spawn('src-tauri\\target\\release\\roy.exe', [], { stdio: ['ignore', log, log],
  env: { ...process.env, RUST_LOG: 'info,roy_lib=debug,librqbit::session=debug', WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9222' } })
let ok = false
for (let i = 0; i < 40 && !ok; i++) { await sleep(1000); ok = await fetch('http://127.0.0.1:9222/json/version').then((r) => r.json()).catch(() => null) }
console.log('CDP', JSON.stringify(ok))
if (!ok) { console.log(readFileSync('app.log', 'utf8')); console.log(ps("Get-CimInstance Win32_Process -Filter \"name='msedgewebview2.exe'\" | select -First 1 -Expand CommandLine")); process.exit(1) }
const b = await chromium.connectOverCDP('http://127.0.0.1:9222')
const p = b.contexts()[0].pages()[0]
p.on('console', (m) => console.log('console', m.text())); p.on('pageerror', (e) => console.log('pageerror', e))
p.setDefaultTimeout(15000)
const toast = async (n) => console.log(n, '| toast:', await p.locator('.toast').allInnerTexts(), '| rows:', await p.locator('[data-id] .name').allInnerTexts(), '| state:', await p.locator('[data-id] .state').allInnerTexts(), '| dialog:', await p.locator('dialog h2').allInnerTexts())
async function add(file) {
  await p.getByRole('button', { name: 'Add torrent' }).click()
  await p.fill('#src', file ?? magnet); await p.getByRole('button', { name: 'Continue' }).click()
  await p.getByRole('button', { name: /^Download \d/ }).click()
  await p.waitForFunction(() => document.querySelector('[data-id] .state')?.innerText === 'Seeding')
}
async function step(n, f) { try { await f() } catch (e) { console.log(n, 'FAILED', String(e).slice(0, 400)) } await sleep(1500); await toast(n) }
await step('add', () => add())
console.log('windows before', windows())
await step('open folder', async () => { await p.getByRole('button', { name: 'Open folder' }).click(); await sleep(4000) })
console.log('windows after', windows())
await p.screenshot({ path: 'smoke/w1.png' })
await step('remove: dialog', () => p.getByRole('button', { name: 'Remove', exact: true }).click())
await p.screenshot({ path: 'smoke/w2.png' })
await step('remove: with files', () => p.getByRole('button', { name: 'Delete files too' }).click())
await sleep(3000); await toast('after 3s')
console.log('on disk', existsSync(dl + '\\Demo'), readdirSync(dl, { recursive: true }))
await step('add again', () => add())
await step('context menu', () => p.locator('[data-id]').click({ button: 'right' }))
await p.screenshot({ path: 'smoke/w3.png' })
await step('menu open folder', async () => { await p.getByRole('menuitem', { name: 'Open folder' }).click(); await sleep(4000) })
console.log('windows', windows())
await step('dblclick', async () => { await p.locator('[data-id] .name').dblclick(); await sleep(3000) })
await step('Delete key', () => p.keyboard.press('Delete'))
await step('keep files', () => p.getByRole('button', { name: 'Remove, keep files' }).click())
console.log('on disk', readdirSync(dl, { recursive: true }))
// own files
mkdirSync('D:\\Мои файлы\\sub', { recursive: true }); writeFileSync('D:\\Мои файлы\\sub\\a.txt', 'x'.repeat(200000))
await step('share', async () => { await p.evaluate((d) => window.__TAURI_INTERNALS__.invoke('share', { path: d }), 'D:\\Мои файлы'); await sleep(1500); await p.locator('[data-id]').first().click() })
await step('share: open folder', async () => { await p.getByRole('button', { name: 'Open folder' }).click(); await sleep(4000) })
console.log('windows', windows())
await step('share: remove', async () => { await p.getByRole('button', { name: 'Remove', exact: true }).click(); await p.locator('dialog footer .main').click() })
console.log('originals', existsSync('D:\\Мои файлы\\sub\\a.txt'))
console.log('--- app.log'); console.log(readFileSync('app.log', 'utf8').replace(/\x1b\[[0-9;]*m/g, '').split('\n').filter((l) => !/marking piece/.test(l)).slice(-60).join('\n'))
app.kill(); swarm.kill(); process.exit(0)
