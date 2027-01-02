// What works differently in a package from the Microsoft Store. Needs the test build with the
// debug port (see windows.mjs), installed and started by scripts/store-try.ps1.

import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'

if (!process.env.CI) throw new Error('not on your own computer')
const { chromium } = await import('playwright-core')
mkdirSync('smoke', { recursive: true })
const run = (s) => execFileSync('powershell', ['-NoProfile', '-Command', s], { encoding: 'utf8' }).trim()

let page
for (let i = 0; i < 60 && !page; i++) {
  const b = await chromium.connectOverCDP('http://127.0.0.1:9222').catch(() => null)
  page = b?.contexts()[0]?.pages().find((p) => p.url().includes('tauri.localhost'))
  if (!page) await sleep(1000)
}
assert.ok(page, 'the window did not answer')
const invoke = (cmd, args = {}) => page.evaluate(([c, a]) => window.__TAURI_INTERNALS__.invoke(c, a), [cmd, args])

const steps = {
  'knows that it is from the Store': async () => {
    assert.equal((await invoke('boot')).store, true)
    assert.equal(await invoke('magnet_handler'), null)
  },
  'does not offer updates of its own': async () => {
    await page.locator('.tools button').nth(3).click()
    await page.locator('dialog nav button').nth(3).click()
    await page.screenshot({ path: 'smoke/store-settings.png' })
    assert.equal(await page.locator('dialog .rows label').count(), 4)
    await page.keyboard.press('Escape')
  },
  'starts at login, and stops doing so': async () => {
    assert.equal(await invoke('starts_at_login'), false)
    await invoke('start_at_login', { on: true })
    assert.equal(await invoke('starts_at_login'), true)
    await invoke('start_at_login', { on: false })
    assert.equal(await invoke('starts_at_login'), false)
  },
  'remembers settings': async () => {
    const { settings } = await invoke('boot')
    await invoke('set_settings', { settings: { ...settings, seedRatio: 3 } })
    assert.equal((await invoke('boot')).settings.seedRatio, 3)
    // In the package's own folder, so that removing Roy removes it too.
    const family = run("(Get-AppxPackage *Roy*).PackageFamilyName")
    const own = join(process.env.LOCALAPPDATA, 'Packages', family, 'LocalCache')
    console.log('      ', readdirSync(own).join(', '))
    assert.ok(existsSync(join(own, 'Roaming', 'uz.aetheron.roy', 'settings.json')))
  },
  'opens magnet links from outside': async () => {
    run("Start-Process 'magnet:?xt=urn:btih:0123456789012345678901234567890123456789&dn=From+outside'")
    await page.getByText('From outside').waitFor({ timeout: 30_000 })
    await page.screenshot({ path: 'smoke/store-magnet.png' })
  },
}
let failed = 0
for (const [name, step] of Object.entries(steps)) {
  try {
    await step()
    console.log('ok   ', name)
  } catch (e) {
    failed++
    console.log('FAIL ', name, '\n', e)
    await page.screenshot({ path: `smoke/store-failed-${failed}.png` }).catch(() => {})
  }
}
process.exit(failed ? 1 : 0)
