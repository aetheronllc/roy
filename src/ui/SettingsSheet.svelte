<script lang="ts">
  import { onMount } from 'svelte'
  import { api } from '../lib/api'
  import { number } from '../lib/format'
  import { LANGS } from '../lib/i18n'
  import { store } from '../lib/store.svelte'
  import type { Settings } from '../lib/types'
  import Sheet from './Sheet.svelte'

  const t = $derived(store.t)
  const s = $derived(store.settings!)
  let magnets = $state<boolean | null>(null)
  onMount(async () => (magnets = await api.magnetHandler()))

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

  async function takeMagnets() {
    await store.run(api.takeMagnetLinks())
    magnets = await api.magnetHandler()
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

{#snippet check(label: string, key: 'keepInTray' | 'notify' | 'upnp' | 'slowAuto' | 'checkUpdates')}
  <label>
    <span>{label}</span>
    <input type="checkbox" checked={s[key]} onchange={(e) => store.save({ [key]: e.currentTarget.checked })} />
  </label>
{/snippet}

<Sheet title={t.settings} wide note="Roy {store.boot?.version}" onclose={() => (store.settingsOpen = false)}>
  <div class="set">
    <span class="grow">
      <span>{t.setFolder}</span>
      <span class="cut soft" title={s.folder}>{s.folder}</span>
    </span>
    <button class="btn" onclick={folder}>{t.change}</button>
  </div>

  <h3>{t.hSpeed}</h3>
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

  <h3>{t.hBehaviour}</h3>
  {@render check(t.setTray, 'keepInTray')}
  {@render check(t.setNotify, 'notify')}
  {@render check(t.setUpdates, 'checkUpdates')}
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
  {#if magnets !== null}
    <div class="set">
      <span>{t.setMagnet}</span>
      {#if magnets}<span class="soft">{t.setMagnetOn}</span>
      {:else}<button class="btn" onclick={takeMagnets}>{t.setMagnetDo}</button>{/if}
    </div>
  {/if}

  <h3>{t.hNetwork}</h3>
  <label>
    <span class="grow">
      <span>{t.setPort}</span>
      {#if store.boot?.port}<span class="soft">{t.setPortHint(String(store.boot.port))}</span>{/if}
    </span>
    <input
      class="field num"
      inputmode="numeric"
      placeholder={t.auto}
      value={s.port || ''}
      onchange={(e) => {
        const p = Math.round(read(e))
        store.save({ port: p <= 65535 ? p : 0 })
        e.currentTarget.value = s.port ? String(s.port) : ''
      }}
    />
  </label>
  {@render check(t.setUpnp, 'upnp')}

  <h3>{t.hLook}</h3>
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
</Sheet>

<style>
  h3 {
    margin: 22px 0 4px;
    font-size: 15px;
    font-weight: 600;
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
</style>
