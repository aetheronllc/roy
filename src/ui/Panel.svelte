<script lang="ts">
  import { api } from '../lib/api'
  import { date, number, size, speed } from '../lib/format'
  import { running, store } from '../lib/store.svelte'
  import type { Details, FileRow, Torrent } from '../lib/types'
  import FileTree from './FileTree.svelte'
  import Icon from './Icon.svelte'
  import More from './More.svelte'
  import PieceMap from './PieceMap.svelte'

  let { item }: { item: Torrent } = $props()
  const t = $derived(store.t)
  let info = $state.raw<Details | null>(null)
  let tab = $state<'files' | 'peers' | 'more'>('files')
  let speeds = $state.raw<Map<string, [number, number]>>(new Map())
  /** Checkbox state while the engine is still applying it. */
  let pending = $state.raw<Set<number> | null>(null)
  const id = $derived(item.id)
  const chosen = $derived(pending ?? new Set(info?.files.filter((f) => f.included).map((f) => f.id)))

  $effect(() => {
    const now = id
    let live = true
    let last: { at: number; peers: Details['peers'] } | null = null
    info = null
    pending = null
    async function poll() {
      try {
        const d = await api.details(now)
        if (!live) return
        const at = performance.now()
        if (last) {
          const dt = (at - last.at) / 1000
          const before = new Map(last.peers.map((p) => [p.addr, p]))
          speeds = new Map(
            d.peers.map((p) => {
              const b = before.get(p.addr)
              const old = speeds.get(p.addr)
              const ease = (v: number, o = v) => o + (v - o) * 0.35
              return [p.addr, [
                ease(Math.max(0, p.down - (b?.down ?? p.down)) / dt, old?.[0]),
                ease(Math.max(0, p.up - (b?.up ?? p.up)) / dt, old?.[1]),
              ]]
            }),
          )
        }
        last = { at, peers: d.peers }
        info = d
      } catch {
        /* removed while we were asking; the panel is about to close */
      }
      if (live) timer = setTimeout(poll, document.hidden ? 4000 : 700)
    }
    let timer: ReturnType<typeof setTimeout>
    poll()
    return () => {
      live = false
      clearTimeout(timer)
    }
  })

  async function choose(next: Set<number>) {
    if (!next.size) return store.say(t.noFiles, true)
    pending = next
    await store.run(api.selectFiles(id, [...next]))
    const d = await store.run(api.details(id))
    if (d && d.id === id) info = d
    pending = null
  }

  async function link(f: FileRow) {
    const url = await store.run(api.streamUrl(id, f.id))
    if (url) store.copy(url, t.streamCopied)
  }
</script>

<aside style:--hue={store.hue(item)}>
  <header>
    <h2>{item.name}</h2>
    <button class="icon" aria-label={t.close} title={t.close} onclick={() => (store.selected = new Set())}>
      <Icon name="close" />
    </button>
  </header>

  <div class="acts">
    <button class="btn" onclick={() => store.run(api.reveal(id))}><Icon name="folder" size={18} />{t.openFolder}</button>
    <button class="icon" title={t.copyMagnet} aria-label={t.copyMagnet} onclick={() => info && store.copy(info.magnet, t.copied)}><Icon name="link" /></button>
    <button class="icon" title={t.remove} aria-label={t.remove} onclick={() => (store.removing = [id])}><Icon name="bin" /></button>
  </div>

  {#if info?.map}
    <div class="map">
      <PieceMap map={info.map} color="var(--hue)" />
      <p class="soft num">{t.pieces(number(info.pieceCount), size(info.pieceSize))}</p>
    </div>
  {/if}

  <dl class="num">
    <dt>{t.iFolder}</dt><dd class="cut" title={item.folder}>{item.folder}</dd>
    <dt>{t.iSent}</dt><dd>{size(item.uploaded)}, {t.ratio(number(item.uploaded / Math.max(1, item.total), 2))}</dd>
    {#if item.addedAt}<dt>{t.iAdded}</dt><dd>{date(item.addedAt)}</dd>{/if}
  </dl>

  <div class="tabs" role="tablist">
    <button role="tab" aria-selected={tab === 'files'} onclick={() => (tab = 'files')}>{t.tabFiles} <span class="num">{info?.files.length ?? ''}</span></button>
    <button role="tab" aria-selected={tab === 'peers'} onclick={() => (tab = 'peers')}>{t.tabPeers} <span class="num">{item.peers || ''}</span></button>
    <button role="tab" aria-selected={tab === 'more'} onclick={() => (tab = 'more')}>{t.tabMore}</button>
  </div>

  {#if info && tab === 'files'}
    <FileTree
      files={info.files}
      {chosen}
      onchange={choose}
      onopen={(f) => store.run(api.openFile(id, f.id))}
      onlink={link}
    />
  {:else if info && tab === 'more'}
    {#key id}<More {item} {info} />{/key}
  {:else if info}
    {#if info.peers.length}
      <ul class="num">
        {#each info.peers as p (p.addr)}
          {const v = $derived(speeds.get(p.addr))}
          <li>
            <span class="who"><span class="cut">{p.client || p.addr}</span>{#if p.client}<span class="soft cut">{p.addr}</span>{/if}</span>
            <span class="flow">
              {#if v && v[0] > 1023}<span>↓ {speed(v[0])}</span>{/if}
              {#if v && v[1] > 1023}<span class="soft">↑ {speed(v[1])}</span>{/if}
            </span>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="soft">{running(item) ? t.noPeers : t.noPeersPaused}</p>
    {/if}
  {/if}
</aside>

<style>
  aside {
    width: 368px;
    flex: none;
    padding: 20px 20px 24px 24px;
    border-left: 1px solid var(--line);
    overflow-y: auto;
  }
  header {
    display: flex;
    align-items: flex-start;
    gap: 8px;
  }
  h2 {
    flex: 1;
    min-width: 0;
    padding-top: 6px;
    font-size: 17px;
    font-weight: 600;
    line-height: 1.35;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  .acts {
    display: flex;
    gap: 4px;
    margin: 14px 0 20px;
  }
  .acts .btn {
    margin-right: auto;
  }
  .map {
    display: grid;
    gap: 8px;
    margin-bottom: 18px;
  }
  .soft {
    color: var(--muted);
    font-size: 13px;
  }
  dl {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    gap: 5px 16px;
    font-size: 13px;
  }
  dt {
    color: var(--muted);
  }
  dd {
    user-select: text;
    -webkit-user-select: text;
  }
  .tabs {
    display: flex;
    gap: 20px;
    margin: 22px 0 8px;
    border-bottom: 1px solid var(--line);
  }
  .tabs button {
    padding: 0 0 9px;
    color: var(--muted);
    border-bottom: 2px solid transparent;
    margin-bottom: -1px;
  }
  .tabs [aria-selected='true'] {
    color: var(--ink);
    font-weight: 540;
    border-color: var(--hue);
  }
  .tabs span {
    color: var(--muted);
    font-weight: 400;
  }
  li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 7px 0;
    font-size: 13.5px;
  }
  .who {
    display: grid;
    min-width: 0;
  }
  .flow {
    display: grid;
    justify-items: end;
    align-content: start;
    white-space: nowrap;
  }
  .tabs + p {
    padding-top: 8px;
  }
  @media (max-width: 860px) {
    aside {
      position: absolute;
      inset: 0 0 0 auto;
      background: var(--page);
      box-shadow: -16px 0 40px rgb(6 14 20 / 0.22);
    }
  }
</style>
