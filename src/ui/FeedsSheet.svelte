<!-- Subscriptions: new episodes download themselves. -->
<script lang="ts">
  import { onMount } from 'svelte'
  import { api } from '../lib/api'
  import { duration } from '../lib/format'
  import { store } from '../lib/store.svelte'
  import type { Feed, FeedRules } from '../lib/types'
  import Icon from './Icon.svelte'
  import Sheet from './Sheet.svelte'

  const t = $derived(store.t)
  let list = $state.raw<Feed[] | null>(null)
  let url = $state('')
  let open = $state<string | null>(null)
  let busy = $state(false)
  let error = $state('')
  let sure = $state<string | null>(null)

  const load = async () => (list = await api.feeds())
  onMount(() => {
    load()
    const off = api.onFeeds(load)
    return () => off.then((f) => f())
  })

  async function add(e: Event) {
    e.preventDefault()
    const to = url.trim()
    if (!to) return
    busy = true
    error = ''
    try {
      await api.addFeed(to)
      url = ''
      await load()
      open = list?.at(-1)?.url ?? null
    } catch (e) {
      error = store.explain(e)
    }
    busy = false
  }

  async function change(f: Feed, patch: Partial<FeedRules>) {
    const { auto, must, mustNot, once, folder } = { ...f, ...patch }
    await store.run(api.changeFeed(f.url, { auto, must, mustNot, once, folder }))
    await load()
  }

  async function check() {
    busy = true
    await store.run(api.checkFeeds())
    await load()
    busy = false
  }

  async function remove(f: Feed) {
    if (sure !== f.url) return void (sure = f.url)
    await store.run(api.removeFeed(f.url))
    await load()
  }

  async function folder(f: Feed) {
    const to = await store.run(api.pickFolder(f.folder || store.settings?.folder))
    if (to) change(f, { folder: to })
  }

  function take(link: string) {
    store.feedsOpen = false
    store.open([link])
  }

  const about = (f: Feed) =>
    f.error ? store.explain(f.error) : f.checkedAt ? t.feedChecked(duration(Date.now() / 1000 - f.checkedAt) ?? '') : t.feedNotYet
</script>

<Sheet title={t.feeds} wide onclose={() => (store.feedsOpen = false)}>
  <form onsubmit={add}>
    <!-- svelte-ignore a11y_autofocus -->
    <input class="field" autofocus autocomplete="off" spellcheck="false" placeholder="https://…" aria-label={t.feedUrl} bind:value={url} />
    <button class="btn main" disabled={busy || !url.trim()}>{t.feedAdd}</button>
  </form>
  {#if error}<p class="bad">{error}</p>{/if}

  {#if list && !list.length}
    <p class="intro">{t.feedIntro}</p>
  {/if}
  {#each list ?? [] as f (f.url)}
    <section>
      <div class="head">
        <button class="name" aria-expanded={open === f.url} onclick={() => (open = open === f.url ? null : f.url)}>
          <span class={['chev', { on: open === f.url }]}><Icon name="chevron" size={16} /></span>
          <span class="grow">
            <span class="cut" title={f.url}>{f.title}</span>
            <span class={['soft cut', { bad: f.error }]}>{about(f)}</span>
          </span>
        </button>
        <label class="auto">{t.feedAuto}<input type="checkbox" checked={f.auto} onchange={(e) => change(f, { auto: e.currentTarget.checked })} /></label>
      </div>
      {#if open === f.url}
        <div class="body">
          <label><span>{t.feedMust}</span><input class="field" placeholder={t.feedAny} value={f.must} onchange={(e) => change(f, { must: e.currentTarget.value })} /></label>
          <label><span>{t.feedMustNot}</span><input class="field" placeholder={t.feedNothing} value={f.mustNot} onchange={(e) => change(f, { mustNot: e.currentTarget.value })} /></label>
          <label><span>{t.feedOnce}</span><input type="checkbox" checked={f.once} onchange={(e) => change(f, { once: e.currentTarget.checked })} /></label>
          <div class="set">
            <span class="grow"><span>{t.iFolder}</span><span class="soft cut" title={f.folder}>{f.folder || t.feedUsual}</span></span>
            {#if f.folder}<button class="btn" onclick={() => change(f, { folder: '' })}>{t.turnOff}</button>{/if}
            <button class="btn" onclick={() => folder(f)}>{t.change}</button>
          </div>
          {#if f.items.length}
            <ul>
              {#each f.items.slice(0, 50) as i (i.link)}
                <li>
                  <button class={['cut link', { off: !i.fits }]} title={i.title} onclick={() => take(i.link)}>{i.title}</button>
                  {#if i.seen}<span role="img" aria-label={t.feedSeen} title={t.feedSeen}><Icon name="check" size={16} /></span>{/if}
                </li>
              {/each}
            </ul>
          {/if}
          <button class="link bad" onblur={() => (sure = null)} onclick={() => remove(f)}>{sure === f.url ? t.feedSure : t.feedRemove}</button>
        </div>
      {/if}
    </section>
  {/each}

  {#snippet foot()}
    <span class="soft every">{t.feedEvery}</span>
    <button class="btn" disabled={busy || !list?.length} onclick={check}>{busy ? t.feedChecking : t.feedCheck}</button>
  {/snippet}
</Sheet>

<style>
  form {
    display: flex;
    gap: 10px;
  }
  form .field {
    flex: 1;
    min-width: 0;
  }
  .intro {
    margin-top: 16px;
    color: var(--muted);
  }
  section {
    margin-top: 14px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 16px;
  }
  .name {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 0;
  }
  .grow {
    display: grid;
    min-width: 0;
    flex: 1;
  }
  .chev {
    color: var(--muted);
    transition: transform 0.15s;
  }
  .chev.on {
    transform: rotate(90deg);
  }
  .auto {
    white-space: nowrap;
    color: var(--muted);
  }
  .body {
    padding: 4px 0 8px 24px;
  }
  .body label,
  .auto,
  .set {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 44px;
  }
  .body .field {
    width: 260px;
  }
  ul {
    max-height: 190px;
    margin: 8px 0 10px;
    overflow-y: auto;
  }
  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 5px 10px 5px 0;
    font-size: 13.5px;
  }
  .off,
  .soft {
    color: var(--muted);
  }
  .soft {
    font-size: 13px;
  }
  .every {
    margin-right: auto;
    align-self: center;
  }
  .bad {
    color: var(--danger);
  }
</style>
