<script lang="ts">
  import { onDestroy, untrack } from 'svelte'
  import { api } from '../lib/api'
  import { size } from '../lib/format'
  import { store } from '../lib/store.svelte'
  import type { Preview } from '../lib/types'
  import FileTree from './FileTree.svelte'
  import Icon from './Icon.svelte'
  import Sheet from './Sheet.svelte'

  const t = $derived(store.t)
  const queue = $derived(store.adding ?? [])

  let at = $state(0)
  const source = $derived(queue[at])
  let link = $state('')
  let found = $state.raw<Preview | null>(null)
  let error = $state<string | null>(null)
  let slow = $state(false)
  let busy = $state(false)
  let chosen = $state.raw<Set<number>>(new Set())
  let folder = $state(store.settings?.folder ?? '')

  let free = $state<number | null>(null)
  $effect(() => {
    const to = folder
    api.freeSpace(to).then((n) => to === folder && (free = n), () => (free = null))
  })

  let existing = $state(0)
  $effect(() => {
    const [p, to] = [found, folder]
    existing = 0
    if (p) api.conflicts(p.hash, to).then((n) => p === found && to === folder && (existing = n), () => {})
  })

  /** All but the files that pretend to be something else. Null when that is every file. */
  function sensible(p: Preview): number[] | null {
    const ok = p.files.filter((f) => f.risk !== 'disguised').map((f) => f.id)
    return ok.length === p.files.length ? null : ok
  }
  const disguised = $derived(found?.files.find((f) => f.risk === 'disguised'))
  const programs = $derived(!!found?.files.some((f) => f.risk === 'program'))

  const isMagnet = $derived(!!source && !/\.torrent$/i.test(source) && !/^https?:/i.test(source))
  const title = $derived(found?.name ?? (source ? nameOf(source) : t.add))
  const picked = $derived(
    found?.files.reduce((s, f) => s + (chosen.has(f.id) ? f.size : 0), 0) ?? 0,
  )

  /** Something readable to show before the torrent itself has been read. */
  function nameOf(s: string): string {
    const dn = /^magnet:/i.test(s) && new URLSearchParams(s.slice(s.indexOf('?') + 1)).get('dn')
    return dn || (/^magnet:/i.test(s) || /^[0-9a-f]{40}$/i.test(s) ? t.add : s.split(/[\\/]/).pop()!)
  }

  $effect(() => {
    const s = source
    if (!s) return
    found = null
    error = null
    slow = false
    let live = true
    const timer = setTimeout(() => (slow = true), 20_000)
    api.preview(s).then(
      (p) => {
        if (!live) return void api.forgetPreview(p.hash)
        found = p
        chosen = new Set(sensible(p) ?? p.files.map((f) => f.id))
      },
      (e) => live && (error = untrack(() => store.explain(e))),
    ).finally(() => clearTimeout(timer))
    return () => {
      live = false
      clearTimeout(timer)
      untrack(() => {
        if (found) api.forgetPreview(found.hash)
        else api.cancelPreview(s)
      })
    }
  })

  /** So that Enter does the obvious thing. */
  const focus = (el: HTMLElement) => el.focus({ preventScroll: true })

  const close = () => (store.adding = null)
  const next = () => (at + 1 < queue.length ? at++ : close())

  async function add(paused: boolean) {
    if (!found || busy) return
    busy = true
    const only = chosen.size === found.files.length ? null : [...chosen]
    try {
      const id = await api.add(found.hash, folder, only, paused)
      found = null
      await store.refresh()
      store.selected = new Set([id])
      next()
    } catch (e) {
      error = store.explain(e)
    }
    busy = false
  }

  async function addAll() {
    busy = true
    const rest = queue.slice(at)
    for (const s of rest) {
      try {
        const p = await api.preview(s)
        if (p.existing === null) await api.add(p.hash, folder, sensible(p), false)
        else api.forgetPreview(p.hash)
      } catch (e) {
        store.say(`${nameOf(s)}: ${store.explain(e)}`, true)
      }
    }
    await store.refresh()
    close()
  }

  async function change() {
    const f = await store.run(api.pickFolder(folder))
    if (f) folder = f
  }

  function submit(e: Event) {
    e.preventDefault()
    const lines = link.split(/\s+/).filter(Boolean)
    if (lines.length) store.open(lines)
  }

  onDestroy(() => (store.adding = null))
</script>

<Sheet {title} wide={!!source} note={queue.length > 1 ? t.queue(at + 1, queue.length) : ''} onclose={close}>
  {#if !source}
    <form id="link" onsubmit={submit}>
      <label for="src">{t.linkLabel}</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input id="src" class="field" autofocus autocomplete="off" spellcheck="false" placeholder={t.linkHint} bind:value={link} />
    </form>
  {:else if error}
    <p class="error">{error}</p>
  {:else if !found}
    <div class="wait">
      <div class="search" aria-hidden="true">{#each { length: 24 } as _, i}<i style:animation-delay="{(i * 137) % 1400}ms"></i>{/each}</div>
      <p aria-live="polite">{slow && isMagnet ? t.askingLong : isMagnet ? t.asking : t.reading}</p>
    </div>
  {:else if found.existing !== null}
    <p>{t.exists}</p>
  {:else}
    <div class="to">
      <Icon name="folder" />
      <div class="path">
        <div class="hint num">{t.saveTo}{#if free !== null}<span>{t.free(size(free))}</span>{/if}</div>
        <div class="cut" title={folder}>{folder}</div>
      </div>
      <button class="btn" onclick={change}>{t.change}</button>
    </div>
    {#if free !== null && picked > free}<p class="warn" role="status">{t.noSpace(size(picked), size(free))}</p>{/if}
    {#if existing}<p class="warn" role="status">{t.conflict(existing)}</p>{/if}
    {#if disguised}<p class="warn" role="status">{t.riskDisguised(disguised.path.split('/').pop()!)}</p>
    {:else if programs}<p class="note" role="status">{t.riskProgram}</p>{/if}
    <div class="bar">
      <span>{t.files(found.files.length)}</span>
      {#if found.files.length > 1}
        <button
          class="link"
          onclick={() => (chosen = new Set(chosen.size ? [] : found!.files.map((f) => f.id)))}
        >{chosen.size ? t.selectNone : t.selectAll}</button>
      {/if}
    </div>
    <div class="tree"><FileTree files={found.files} {chosen} onchange={(c) => (chosen = c)} /></div>
  {/if}

  {#snippet foot()}
    {#if !source}
      <button class="btn" onclick={() => store.pickFiles()}>{t.orFile}</button>
      <button class="btn main" form="link" disabled={!link.trim()}>{t.next}</button>
    {:else if error}
      <button class="btn main" {@attach focus} onclick={next}>{t.close}</button>
    {:else if !found}
      <button class="btn" onclick={next}>{t.cancel}</button>
    {:else if found.existing !== null}
      <button
        class="btn main"
        {@attach focus}
        onclick={() => {
          store.filter = 'all'
          store.query = ''
          store.selected = new Set([found!.existing!])
          next()
        }}>{t.showIt}</button>
    {:else}
      {#if queue.length - at > 1}
        <button class="btn" disabled={busy} onclick={addAll}>{t.addAll}</button>
      {/if}
      <button class="btn" disabled={busy || !chosen.size} onclick={() => add(true)}>{t.addPaused}</button>
      <button class="btn main num" {@attach focus} disabled={busy || !chosen.size} onclick={() => add(false)}>
        {chosen.size ? t.download(size(picked)) : t.noFiles}
      </button>
    {/if}
  {/snippet}
</Sheet>

<style>
  form {
    display: grid;
    gap: 8px;
  }
  .error {
    color: var(--danger);
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  .wait {
    display: grid;
    gap: 14px;
    padding: 6px 0 10px;
  }
  .search {
    display: grid;
    grid-template-columns: repeat(24, 1fr);
    gap: 2px;
  }
  .search i {
    height: 12px;
    border-radius: 2px;
    background: var(--ink);
    opacity: 0.1;
    animation: ask 1.4s infinite;
  }
  @keyframes ask {
    0%,
    60%,
    100% {
      opacity: 0.1;
    }
    25% {
      opacity: 0.55;
    }
  }
  .to {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 12px 12px 16px;
    border-radius: 8px;
    background: var(--hover);
  }
  .warn {
    margin-top: 12px;
    color: var(--danger);
  }
  .note {
    margin-top: 12px;
  }
  .path {
    flex: 1;
    min-width: 0;
  }
  .hint span {
    margin-left: 14px;
  }
  .hint {
    font-size: 13px;
    color: var(--muted);
  }
  .bar {
    display: flex;
    justify-content: space-between;
    margin: 18px 0 6px;
    color: var(--muted);
  }
  .tree {
    max-height: 300px;
    overflow-y: auto;
    margin-right: -12px;
    padding-right: 12px;
  }
</style>
