<script lang="ts">
  import { onMount } from 'svelte'
  import { api } from './lib/api'
  import { speedParts } from './lib/format'
  import { isTorrent, running, store, type Filter } from './lib/store.svelte'
  import type { Torrent } from './lib/types'
  import FeedsSheet from './ui/FeedsSheet.svelte'
  import ImportSheet from './ui/ImportSheet.svelte'
  import AddSheet from './ui/AddSheet.svelte'
  import Icon from './ui/Icon.svelte'
  import Menu from './ui/Menu.svelte'
  import Panel from './ui/Panel.svelte'
  import PieceArrow from './ui/PieceArrow.svelte'
  import RemoveSheet from './ui/RemoveSheet.svelte'
  import River from './ui/River.svelte'
  import Row from './ui/Row.svelte'
  import SettingsSheet from './ui/SettingsSheet.svelte'
  import ShareSheet from './ui/ShareSheet.svelte'

  const t = $derived(store.t)
  const mac = /Mac/.test(navigator.platform)
  let dragged = $state.raw<string[] | null>(null)
  const dragging = $derived(!!dragged)
  const dropText = $derived(dragged?.length && !dragged.some(isTorrent) ? t.dropShare : t.dropTitle)
  let menu = $state.raw<{ x: number; y: number; ids: Set<number> } | null>(null)
  // As they are now, not as they were when the menu opened.
  const menuItems = $derived(store.torrents.filter((x) => menu?.ids.has(x.id)))
  let searchBox = $state<HTMLInputElement>()
  let list = $state<HTMLElement>()
  let anchor: number | null = null

  const modal = $derived(!!store.adding || !!store.removing || !!store.settingsTab || store.feedsOpen || store.importing || store.sharing !== null)
  const filters: Filter[] = ['all', 'active', 'seeding', 'stopped']
  const down = $derived(speedParts(store.down))
  const up = $derived(speedParts(store.up))
  const blocked = $derived(
    store.settings?.route === 'vpn' ? t.blockedVpn(store.settings.vpn) : t.blockedProxy,
  )
  const picked = $derived(store.torrents.filter((x) => store.selected.has(x.id)))

  onMount(() => {
    const dark = matchMedia('(prefers-color-scheme: dark)')
    dark.addEventListener('change', () => (store.systemDark = dark.matches))
    start()
  })

  async function start() {
    const opened = async () => store.open(await api.takeOpened())
    try {
      store.boot = await api.boot()
      store.settings = store.boot.settings
      store.take(await api.snapshot())
      await Promise.all([
        api.onTick((s) => store.take(s)),
        api.onOpened(opened),
        api.onTrouble((name, error) => store.say(`${name}: ${store.explain(error)}`, true)),
        api.onUpdate(async () => (store.newVersion = await api.newVersion())),
        api.onDrag((paths) => (dragged = modal ? null : paths), (paths) => !modal && store.drop(paths)),
      ])
      await opened()
    } catch (e) {
      store.fatal = String(e)
    }
    await document.fonts.ready
    api.ready()
  }

  $effect(() => {
    document.documentElement.classList.toggle('dark', store.dark)
    document.documentElement.lang = store.lang
  })
  $effect(() => {
    const th = store.settings?.theme
    if (th) api.setTheme(th === 'system' ? null : th)
  })
  $effect(() => {
    if (store.boot)
      api.setLabels({
        show: t.tShow, pauseAll: t.pauseAll, resumeAll: t.resumeAll, quit: t.tQuit, finished: t.tFinished,
      })
  })

  function select(e: MouseEvent, id: number) {
    const ids = store.shown.map((x) => x.id)
    if (e.shiftKey && anchor !== null && ids.includes(anchor)) {
      const [a, b] = [ids.indexOf(anchor), ids.indexOf(id)].sort((p, q) => p - q)
      store.selected = new Set(ids.slice(a, b! + 1))
      return
    }
    anchor = id
    if (e.ctrlKey || e.metaKey) {
      const next = new Set(store.selected)
      if (!next.delete(id)) next.add(id)
      store.selected = next
    } else store.selected = new Set([id])
  }

  function context(e: MouseEvent, item: Torrent) {
    e.preventDefault()
    if (!store.selected.has(item.id)) store.selected = new Set([item.id])
    menu = { x: e.clientX, y: e.clientY, ids: store.selected }
  }

  function step(by: number) {
    const ids = store.shown.map((x) => x.id)
    if (!ids.length) return
    const at = ids.findIndex((i) => store.selected.has(i))
    const id = ids[at < 0 ? 0 : Math.max(0, Math.min(ids.length - 1, at + by))]!
    anchor = id
    store.selected = new Set([id])
    list?.querySelector(`[data-id="${id}"]`)?.scrollIntoView({ block: 'nearest' })
  }

  function keys(e: KeyboardEvent) {
    const typing = e.target instanceof HTMLInputElement && e.target.type !== 'checkbox'
    const onButton = e.target instanceof HTMLButtonElement
    const cmd = mac ? e.metaKey : e.ctrlKey
    // By position, so shortcuts work with a Cyrillic layout too.
    if (cmd && e.code === 'KeyF') {
      if (!modal) searchBox?.focus()
    } else if (cmd && e.code === 'KeyO') {
      if (!modal) store.pickFiles()
    } else if (cmd && e.code === 'KeyN') {
      if (!modal) store.adding = []
    } else if (cmd && e.code === 'Comma') {
      if (!modal) store.settingsTab = 'downloads'
    } else if (modal || menu || cmd) return
    else if (e.key === 'Escape') {
      if (typing) {
        store.query = ''
        searchBox?.blur()
      } else store.selected = new Set()
    } else if (typing) return
    else if (e.key === 'ArrowDown') step(1)
    else if (e.key === 'ArrowUp') step(-1)
    else if (e.key === ' ' && !onButton && picked.length) store.toggle(picked)
    else if ((e.key === 'Delete' || (mac && e.key === 'Backspace')) && picked.length)
      store.removing = picked.map((x) => x.id)
    else return
    e.preventDefault()
  }

  function selectAll(e: KeyboardEvent) {
    if (!(mac ? e.metaKey : e.ctrlKey) || e.code !== 'KeyA' || modal || e.target instanceof HTMLInputElement) return
    e.preventDefault()
    store.selected = new Set(store.shown.map((x) => x.id))
  }

  function paste(e: ClipboardEvent) {
    if (modal) return
    const text = e.clipboardData?.getData('text') ?? ''
    const links = text.split(/\s+/).filter((l) => /^magnet:\?/i.test(l) || /^https?:\/\/\S+/i.test(l) || /^[0-9a-f]{40}$/i.test(l))
    if (!links.length) return
    e.preventDefault()
    store.open(links)
  }
</script>

<svelte:window
  onkeydown={(e) => {
    selectAll(e)
    keys(e)
  }}
  onpaste={paste}
  oncontextmenu={(e) => !(e.target instanceof HTMLInputElement) && e.preventDefault()}
/>

{#if store.fatal}
  <main class="middle">
    <h1>{t.fatal}</h1>
    <p class="soft">{store.fatal}</p>
  </main>
{:else if store.boot}
  <header class={['head', { mac, bare: !store.torrents.length }]}>
    {#if store.torrents.length}<River />{/if}
    <div class="drag" data-tauri-drag-region></div>
    {#if store.torrents.length}
      <div class="speeds">
        <div class="down"><Icon name="down" size={34} /><b>{down[0]}</b><span>{down[1]}</span></div>
        <div class="up"><Icon name="up" size={18} />{up[0]} {up[1]}</div>
      </div>
    {/if}
    <div class="tools">
      {#if store.newVersion}
        <button class="btn news" onclick={() => store.run(api.openReleasePage())}>{t.update(store.newVersion)}</button>
      {/if}
      <button
        class={['icon slow', { on: store.settings?.slow }]}
       
        aria-pressed={store.settings?.slow}
        aria-label={t.slow}
        title={store.settings?.slow ? t.slowOn : t.slow}
        onclick={() => store.save({ slow: !store.settings?.slow })}
      >
        <Icon name="moon" />{#if store.settings?.slow}<span>{t.slow}</span>{/if}
      </button>
      {#if store.settings && store.settings.route !== 'direct'}
        {const via = $derived(store.settings.route === 'vpn' ? `${t.wayVpn}: ${store.settings.vpn}` : t.wayProxy)}
        <button
          class={['icon', { off: store.blocked }]}
          aria-label={store.blocked ? blocked : via}
          title={store.blocked ? blocked : via}
          onclick={() => (store.settingsTab = 'network')}
        >
          <Icon name="shield" />
        </button>
      {/if}
      <button class="icon" aria-label={t.feeds} title={t.feeds} onclick={() => (store.feedsOpen = true)}>
        <Icon name="feed" />
      </button>
      <button class="icon" aria-label={t.share} title={t.share} onclick={() => (store.sharing = '')}>
        <Icon name="share" />
      </button>
      <button class="icon" aria-label={t.settings} title={t.settings} onclick={() => (store.settingsTab = 'downloads')}>
        <Icon name="gear" />
      </button>
      <button class="btn main" onclick={() => (store.adding = [])}><Icon name="plus" size={18} />{t.add}</button>
    </div>
  </header>

  {#if store.blocked}
    <div class="blocked" role="status">
      <Icon name="shield" />
      <span>{blocked}</span>
      <button class="link" onclick={() => (store.settingsTab = 'network')}>{t.netSettings}</button>
    </div>
  {/if}

  {#if store.torrents.length === 0}
    <main class="middle">
      <PieceArrow together={dragging} />
      <h1>{dragging ? dropText : t.emptyTitle}</h1>
      <p class="soft">{t.emptyText(mac ? '⌘V' : 'Ctrl+V')}</p>
      <button class="btn" onclick={() => store.pickFiles()}>{t.emptyPick}</button>
      <button class="link" onclick={() => (store.importing = true)}>{t.importLink}</button>
    </main>
  {:else}
    <div class="split">
      <main>
        <nav>
          {#each filters as f}
            <button class="tab" aria-pressed={store.filter === f} onclick={() => (store.filter = f)}>
              {t[f]} <span class="num">{store.counts[f]}</span>
            </button>
          {/each}
          <label class="find">
            <Icon name="search" size={17} />
            <input bind:this={searchBox} bind:value={store.query} placeholder={t.search} aria-label={t.search} spellcheck="false" />
          </label>
        </nav>
        {#if picked.length > 1}
          <div class="many">
            <span>{t.selected(picked.length)}</span>
            <button class="btn" onclick={() => store.toggle(picked)}>{picked.some(running) ? t.pause : t.resume}</button>
            <button class="btn bad" onclick={() => (store.removing = picked.map((x) => x.id))}>{t.remove}</button>
          </div>
        {/if}
        <div class="list" bind:this={list} role="listbox" aria-multiselectable="true" aria-label={t[store.filter]} tabindex="0">
          {#each store.shown as item (item.id)}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <div
              role="option"
              tabindex="-1"
              aria-selected={store.selected.has(item.id)}
              data-id={item.id}
              onclick={(e) => select(e, item.id)}
              ondblclick={() => store.run(api.reveal(item.id))}
              oncontextmenu={(e) => context(e, item)}
            >
              <Row {item} />
            </div>
          {:else}
            <div class="none">
              <p>{store.query ? t.nothing : t.nothingIn}</p>
              <button
                class="link"
                onclick={() => {
                  store.query = ''
                  store.filter = 'all'
                }}>{t.showAll}</button>
            </div>
          {/each}
        </div>
      </main>
      {#if store.current}<Panel item={store.current} />{/if}
    </div>
    {#if dragging}
      <div class="drop">
        <PieceArrow together size={200} />
        <h1>{dropText}</h1>
      </div>
    {/if}
  {/if}

  {#if store.adding}<AddSheet />{/if}
  {#if store.removing}<RemoveSheet />{/if}
  {#if store.settingsTab}<SettingsSheet />{/if}
  {#if store.sharing !== null}<ShareSheet />{/if}
  {#if store.importing}<ImportSheet />{/if}
  {#if store.feedsOpen}<FeedsSheet />{/if}
  {#if menu && menuItems.length}<Menu x={menu.x} y={menu.y} items={menuItems} onclose={() => (menu = null)} />{/if}
{/if}

{#if store.toast}
  <div class={['toast', { bad: store.toast.bad }]} role="status" popover="manual" {@attach (el) => (el as HTMLElement).showPopover?.()}>
    {store.toast.text}
  </div>
{/if}

<style>
  :global(#app) {
    display: flex;
    flex-direction: column;
  }
  .head {
    position: relative;
    flex: none;
    height: 204px;
    background: var(--river);
  }
  .head.bare {
    height: 64px;
    background: none;
  }
  .drag {
    position: absolute;
    inset: 0 0 auto;
    height: 52px;
  }
  .speeds {
    position: absolute;
    left: 24px;
    bottom: 18px;
    pointer-events: none;
  }
  .down {
    display: flex;
    align-items: baseline;
    gap: 6px;
    font-family: var(--num);
  }
  .down :global(svg) {
    align-self: center;
    margin-left: -6px;
  }
  .down b {
    font-size: 92px;
    font-weight: 700;
    line-height: 0.84;
    letter-spacing: -0.01em;
  }
  .down span {
    font-size: 27px;
    font-weight: 500;
  }
  .up {
    display: flex;
    align-items: center;
    gap: 5px;
    margin-top: 12px;
    font: 500 21px/1 var(--num);
    color: var(--muted);
  }
  .tools {
    position: absolute;
    top: 14px;
    right: 20px;
    display: flex;
    gap: 6px;
  }
  .tools .btn {
    margin-left: 6px;
  }
  .tools .news {
    margin: 0 6px 0 0;
  }
  .slow.on {
    display: flex;
    gap: 8px;
    width: auto;
    padding: 0 14px;
    background: var(--pick);
    font-weight: 540;
  }
  .icon.off {
    color: var(--danger);
  }
  .blocked {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 24px;
    color: var(--danger);
    background: color-mix(in srgb, var(--danger) 9%, transparent);
  }
  .blocked span {
    flex: 1;
    min-width: 0;
  }
  .split {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .split main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  nav {
    display: flex;
    align-items: center;
    gap: 22px;
    padding: 14px 24px 10px;
  }
  .tab {
    color: var(--muted);
    white-space: nowrap;
  }
  .tab:hover {
    color: var(--ink);
  }
  .tab[aria-pressed='true'] {
    color: var(--ink);
    font-weight: 600;
  }
  .tab span {
    font-weight: 400;
    color: var(--muted);
  }
  .find {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 0 1 210px;
    min-width: 60px;
    margin-left: auto;
    color: var(--muted);
    border-bottom: 1px solid transparent;
  }
  .find:focus-within {
    border-color: var(--ink);
  }
  .find input {
    width: 100%;
    min-width: 0;
    height: 30px;
    border: 0;
    outline: 0;
    background: none;
    color: var(--ink);
  }
  .find input::placeholder {
    color: var(--muted);
    opacity: 1;
  }
  .many {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 4px 24px 10px;
  }
  .many span {
    margin-right: auto;
  }
  .list {
    flex: 1;
    overflow-y: auto;
    padding-bottom: 16px;
  }
  .list:focus-visible {
    outline-offset: -2px;
  }
  .none {
    display: grid;
    justify-items: start;
    gap: 8px;
    padding: 28px 24px;
  }
  .middle {
    flex: 1;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 10px;
    padding: 0 24px 64px;
    text-align: center;
  }
  h1 {
    font-size: 30px;
    font-weight: 620;
    line-height: 1.2;
    letter-spacing: -0.01em;
  }
  .soft {
    color: var(--muted);
    max-width: 52ch;
    text-wrap: balance;
  }
  .middle .btn {
    margin-top: 12px;
  }
  .drop {
    position: fixed;
    inset: 0;
    z-index: 6;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 8px;
    background: color-mix(in srgb, var(--page) 92%, transparent);
  }
  .toast {
    position: fixed;
    inset: auto auto 24px 50%;
    transform: translateX(-50%);
    margin: 0;
    border: 0;
    max-width: min(560px, calc(100vw - 48px));
    padding: 11px 18px;
    border-radius: 8px;
    background: var(--ink);
    color: var(--page);
    overflow-wrap: anywhere;
  }
  .toast.bad {
    background: var(--danger);
  }
  @media (max-width: 760px) {
    nav {
      gap: 16px;
    }
  }
</style>
