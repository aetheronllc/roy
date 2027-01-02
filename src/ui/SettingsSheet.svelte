<script lang="ts">
  import { onMount } from 'svelte'
  import { api } from '../lib/api'
  import { number } from '../lib/format'
  import { LANGS } from '../lib/i18n'
  import { store, type SettingsTab } from '../lib/store.svelte'
  import type { Settings } from '../lib/types'
  import NetworkSettings from './NetworkSettings.svelte'
  import Sheet from './Sheet.svelte'

  const t = $derived(store.t)
  const s = $derived(store.settings!)
  let magnets = $state<boolean | null>(null)
  let login = $state(false)
  let sure = $state(false)
  onMount(async () => ([magnets, login] = await Promise.all([api.magnetHandler(), api.startsAtLogin()])))

  const tabs: [SettingsTab, string][] = $derived([
    ['downloads', t.tabDownloads], ['speed', t.hSpeed], ['network', t.hNetwork], ['app', t.tabApp],
  ])

  const MB = 1024 * 1024
  const inMB = (b: number) => (b ? number(b / MB, b % MB ? 2 : 0) : '')

  /** Reads "1,5" and "1.5" alike; anything else means 0. */
  function read(e: Event & { currentTarget: HTMLInputElement }): number {
    const n = parseFloat(e.currentTarget.value.replace(/\s/g, '').replace(',', '.'))
    return isFinite(n) && n > 0 ? n : 0
  }

  const clock = (m: number) => `${String(Math.floor(m / 60)).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`
  function minutes(e: Event & { currentTarget: HTMLInputElement }, old: number): number {
    const [h, m] = e.currentTarget.value.split(':').map(Number)
    return h === undefined || m === undefined || isNaN(h + m) ? old : h * 60 + m
  }

  async function folder() {
    const f = await store.run(api.pickFolder(s.folder))
    if (f) store.save({ folder: f })
  }

  async function doneFolder() {
    const f = await store.run(api.pickFolder(s.doneFolder || s.folder))
    if (f) store.save({ doneFolder: f })
  }

  async function takeMagnets() {
    await store.run(api.takeMagnetLinks())
    magnets = await api.magnetHandler()
  }

  async function startAtLogin(on: boolean) {
    await store.run(api.startAtLogin(on))
    login = await api.startsAtLogin()
  }

  async function reset() {
    if (!sure) return void (sure = true)
    // Never quietly goes back from a VPN to the open network.
    const { folder, doneFolder, lang, route, vpn, proxy, proxyUser, proxyPass } = s
    await store.save({ ...store.boot!.defaults, folder, doneFolder, lang, route, vpn, proxy, proxyUser, proxyPass })
    sure = false
  }
</script>

{#snippet limit(label: string, key: 'downLimit' | 'upLimit' | 'slowDown' | 'slowUp')}
  <label>
    <span>{label}</span>
    <span class="unit">
      <input
        class="field num"
        inputmode="decimal"
        placeholder={t.noLimit}
        value={inMB(s[key])}
        onchange={(e) => {
          store.save({ [key]: Math.min(4e9, Math.round(read(e) * MB)) } as Partial<Settings>)
          e.currentTarget.value = inMB(s[key])
        }}
      />
      {t.units[2]}{t.perSec}
    </span>
  </label>
{/snippet}

{#snippet check(label: string, key: 'keepInTray' | 'notify' | 'slowAuto' | 'checkUpdates' | 'stayAwake')}
  <label>
    <span>{label}</span>
    <input type="checkbox" checked={s[key]} onchange={(e) => store.save({ [key]: e.currentTarget.checked })} />
  </label>
{/snippet}

<Sheet title={t.settings} wide note="Roy {store.boot?.version}" onclose={() => (store.settingsTab = null)}>
  <nav>
    {#each tabs as [id, name]}
      <button aria-pressed={store.settingsTab === id} onclick={() => (store.settingsTab = id)}>{name}</button>
    {/each}
  </nav>

  <div class="rows">
    {#if store.settingsTab === 'downloads'}
      <div class="set">
        <span class="grow">
          <span>{t.setFolder}</span>
          <span class="cut soft" title={s.folder}>{s.folder}</span>
        </span>
        <button class="btn" onclick={folder}>{t.change}</button>
      </div>
      <div class="set">
        <span class="grow">
          <span>{t.setDone}</span>
          <span class="cut soft" title={s.doneFolder}>{s.doneFolder || t.setDoneOff}</span>
        </span>
        <span class="unit">
          {#if s.doneFolder}<button class="btn" onclick={() => store.save({ doneFolder: '' })}>{t.turnOff}</button>{/if}
          <button class="btn" onclick={doneFolder}>{s.doneFolder ? t.change : t.choose}</button>
        </span>
      </div>
      <label>
        <span>{t.setMaxActive}</span>
        <input
          class="field num"
          inputmode="numeric"
          placeholder={t.allAtOnce}
          value={s.maxActive || ''}
          onchange={(e) => {
            store.save({ maxActive: Math.min(1000, Math.round(read(e))) })
            e.currentTarget.value = s.maxActive ? String(s.maxActive) : ''
          }}
        />
      </label>
      <label>
        <span>{t.setRatio}</span>
        <input
          class="field num"
          inputmode="decimal"
          placeholder={t.never}
          value={s.seedRatio ? number(s.seedRatio, s.seedRatio % 1 ? 2 : 0) : ''}
          onchange={(e) => {
            store.save({ seedRatio: read(e) })
            e.currentTarget.value = s.seedRatio ? number(s.seedRatio, s.seedRatio % 1 ? 2 : 0) : ''
          }}
        />
      </label>
      {@render check(t.setNotify, 'notify')}
      {@render check(t.setAwake, 'stayAwake')}
      <div class="set">
        <span>{t.importRow}</span>
        <button
          class="btn"
          onclick={() => {
            store.settingsTab = null
            store.importing = true
          }}>{t.importDo}</button>
      </div>
      {#if magnets !== null}
        <div class="set">
          <span>{t.setMagnet}</span>
          {#if magnets}<span class="soft">{t.setMagnetOn}</span>
          {:else}<button class="btn" onclick={takeMagnets}>{t.setMagnetDo}</button>{/if}
        </div>
      {/if}
    {:else if store.settingsTab === 'speed'}
      {@render limit(t.setDown, 'downLimit')}
      {@render limit(t.setUp, 'upLimit')}
      {@render limit(t.setSlowDown, 'slowDown')}
      {@render limit(t.setSlowUp, 'slowUp')}
      {@render check(t.setSlowAuto, 'slowAuto')}
      {#if s.slowAuto}
        <div class="set">
          <span>{t.setSlowHours}</span>
          <span class="unit">
            <input class="field num" type="time" aria-label="{t.setSlowHours} 1" value={clock(s.slowFrom)} onchange={(e) => store.save({ slowFrom: minutes(e, s.slowFrom) })} />
            –
            <input class="field num" type="time" aria-label="{t.setSlowHours} 2" value={clock(s.slowTo)} onchange={(e) => store.save({ slowTo: minutes(e, s.slowTo) })} />
          </span>
        </div>
      {/if}
    {:else if store.settingsTab === 'network'}
      <NetworkSettings />
    {:else}
      <label>
        <span>{t.setTheme}</span>
        <select class="field" value={s.theme} onchange={(e) => store.save({ theme: e.currentTarget.value as Settings['theme'] })}>
          <option value="system">{t.themeSystem}</option>
          <option value="light">{t.themeLight}</option>
          <option value="dark">{t.themeDark}</option>
        </select>
      </label>
      <label>
        <span>{t.setLang}</span>
        <select class="field" value={store.lang} onchange={(e) => store.save({ lang: e.currentTarget.value })}>
          {#each Object.entries(LANGS) as [code, name]}<option value={code}>{name}</option>{/each}
        </select>
      </label>
      <label>
        <span class="grow">
          <span>{t.setLogin}</span>
          <span class="soft">{t.setLoginHint}</span>
        </span>
        <input type="checkbox" checked={login} onchange={(e) => startAtLogin(e.currentTarget.checked)} />
      </label>
      {@render check(t.setTray, 'keepInTray')}
      {#if !store.boot?.store}{@render check(t.setUpdates, 'checkUpdates')}{/if}
      <div class="set">
        <span class="grow">
          <span>{t.reset}</span>
          <span class="soft">{t.resetHint}</span>
        </span>
        <button class={['btn', { bad: sure }]} onclick={reset} onblur={() => (sure = false)}>{sure ? t.resetSure : t.resetDo}</button>
      </div>
    {/if}
  </div>
</Sheet>

<style>
  nav {
    display: flex;
    gap: 4px;
    margin: 0 -10px 10px;
  }
  nav button {
    padding: 6px 12px;
    border-radius: 8px;
    color: var(--muted);
  }
  nav button:hover {
    color: var(--ink);
  }
  nav button[aria-pressed='true'] {
    color: var(--ink);
    background: var(--pick);
    font-weight: 540;
  }
  /* The window keeps its size from tab to tab. */
  .rows {
    min-height: 372px;
  }
  label,
  .set {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    min-height: 46px;
  }
  .grow {
    display: grid;
    min-width: 0;
  }
  .soft {
    color: var(--muted);
    font-size: 13px;
  }
  .unit {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--muted);
  }
  .field {
    width: 168px;
    color: var(--ink);
  }
  .unit .field {
    width: 124px;
  }
  .unit .btn {
    color: var(--ink);
  }
</style>
