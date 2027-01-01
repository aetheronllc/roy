// The few WebDriver calls the tests need, without a dependency.

import { spawn } from 'node:child_process'
import { setTimeout as sleep } from 'node:timers/promises'

const BASE = 'http://127.0.0.1:4444'
const ELEMENT = 'element-6066-11e4-a52e-4f735466cecf'

async function call(method, path, body) {
  const signal = AbortSignal.timeout(path === '/session' ? 120_000 : 40_000)
  const r = await fetch(BASE + path, { method, body: body && JSON.stringify(body), signal })
  const { value } = await r.json()
  if (value?.error) throw new Error(`${value.error}: ${value.message}`)
  return value
}

export async function startDriver(env) {
  const p = spawn('tauri-driver', [], { env: { ...process.env, ...env }, stdio: 'ignore' })
  for (let i = 0; i < 50; i++) {
    if (await fetch(`${BASE}/status`).then(() => true, () => false)) return p
    await sleep(100)
  }
  throw new Error('tauri-driver did not start')
}

export class Roy {
  static async launch(application, args = []) {
    const s = await call('POST', '/session', {
      capabilities: { alwaysMatch: { browserName: 'wry', 'tauri:options': { application, args } } },
    })
    const roy = new Roy()
    roy.path = `/session/${s.sessionId}`
    await roy.until('the window', () => document.querySelector('.head, .middle'))
    return roy
  }

  quit = () => call('DELETE', this.path)
  /** Runs in the page. Pass values as arguments, closures do not travel. */
  js = (fn, ...args) =>
    call('POST', `${this.path}/execute/sync`, { script: `return (${fn}).apply(null, arguments)`, args })
  jsAsync = (fn, ...args) =>
    call('POST', `${this.path}/execute/async`, {
      script: `const done = arguments[arguments.length - 1];
        Promise.resolve((${fn}).apply(null, [...arguments].slice(0, -1))).then(done, e => done({ thrown: String(e) }))`,
      args,
    })

  async until(what, fn, ...args) {
    for (const end = Date.now() + 30_000; Date.now() < end; await sleep(100)) {
      const v = await this.js(fn, ...args).catch(() => null)
      if (v) return v
    }
    await this.shot(`failed-${Date.now()}`).catch(() => {})
    throw new Error(`waited for ${what}; the page says:\n${await this.text()}`)
  }

  text = () => this.js(() => document.body.innerText)
  sees = (s) => this.until(`"${s}"`, (s) => document.body.innerText.includes(s), s)
  gone = (s) => this.until(`"${s}" to go`, (s) => !document.body.innerText.includes(s), s)

  /** A real click on something visible, found by its text, label or CSS. */
  async click(target) {
    const el = await this.until(`something to click: ${target}`, (t) => {
      const all = [...document.querySelectorAll('button, [role=option], [role=menuitem], input, select')]
      const open = document.querySelector('dialog[open], [role=menu]')
      const pool = open ? all.filter((e) => open.contains(e)) : all
      const name = (e) => (e.ariaLabel || e.innerText || '').trim()
      return (
        pool.find((e) => name(e) === t && !e.disabled) ??
        pool.find((e) => name(e).startsWith(t) && !e.disabled) ??
        (/^[.#[]/.test(t) ? (open ?? document).querySelector(t) : null)
      )
    }, target)
    await call('POST', `${this.path}/element/${el[ELEMENT]}/click`, {})
  }

  async rightClick(css) {
    const el = await this.until(css, (c) => document.querySelector(c), css)
    const origin = { [ELEMENT]: el[ELEMENT] }
    const actions = [
      { type: 'pointerMove', origin, x: 0, y: 0 },
      { type: 'pointerDown', button: 2 },
      { type: 'pointerUp', button: 2 },
    ]
    await call('POST', `${this.path}/actions`, { actions: [{ type: 'pointer', id: 'm', actions }] })
    await this.until('the menu', () => document.querySelector('[role=menu]'))
  }

  async type(css, text) {
    const el = await this.until(css, (c) => document.querySelector(c), css)
    await call('POST', `${this.path}/element/${el[ELEMENT]}/clear`, {})
    await call('POST', `${this.path}/element/${el[ELEMENT]}/value`, { text })
  }

  async key(value) {
    const actions = [{ type: 'keyDown', value }, { type: 'keyUp', value }]
    await call('POST', `${this.path}/actions`, { actions: [{ type: 'key', id: 'k', actions }] })
  }

  async shot(name) {
    const { writeFile, mkdir } = await import('node:fs/promises')
    await mkdir('e2e/shots', { recursive: true })
    await writeFile(`e2e/shots/${name}.png`, Buffer.from(await call('GET', `${this.path}/screenshot`), 'base64'))
  }
}

export const KEYS = { enter: '\uE007', esc: '\uE00C', del: '\uE017', down: '\uE015' }
