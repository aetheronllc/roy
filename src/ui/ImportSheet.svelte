<!-- Takes over torrents from qBittorrent and µTorrent. -->
<script lang="ts">
  import { onMount } from 'svelte'
  import { api } from '../lib/api'
  import { size } from '../lib/format'
  import { store } from '../lib/store.svelte'
  import type { Candidate } from '../lib/types'
  import Sheet from './Sheet.svelte'

  const t = $derived(store.t)
  let list = $state.raw<Candidate[] | null>(null)
  let chosen = $state.raw<Set<number>>(new Set())
  let error = $state('')
  /** How many are through. Null: not started. */
  let at = $state<number | null>(null)
  const can = (c: Candidate) => c.shape === 'ready' || c.shape === 'fresh' || c.shape === 'missing'
  const names = $derived([...new Set(list?.map((c) => c.client))].join(', '))

  async function look(folder: string | null) {
    error = ''
    try {
      list = await api.lookForOthers(folder)
      // What would have to be downloaded again is for the user to decide.
      chosen = new Set(list.filter((c) => can(c) && c.shape !== 'missing').map((c) => c.key))
    } catch (e) {
      list = []
      error = store.explain(e)
    }
  }
  onMount(() => look(null))

  async function pick() {
    const f = await store.run(api.pickFolder())
    if (f) look(f)
  }

  function tick(key: number, on: boolean) {
    const next = new Set(chosen)
    on ? next.add(key) : next.delete(key)
    chosen = next
  }

  let stop = false
  async function go() {
    const keys = list!.filter((c) => chosen.has(c.key)).map((c) => c.key)
    let done = 0
    at = 0
    for (const key of keys) {
      if (stop) break
      if ((await store.run(api.import(key))) !== undefined) done++
      at++
    }
    await store.refresh()
    store.importing = false
    store.say(t.importDone(done), done < keys.length && !stop)
  }
  const close = () => (at === null ? (store.importing = false) : (stop = true))
</script>

<Sheet title={t.importTitle} wide note={names} onclose={close}>
  {#if !list}
    <p>{t.importLooking}</p>
  {:else if error}
    <p class="bad">{error}</p>
  {:else if !list.length}
    <p>{t.importNone}</p>
  {:else}
    <p>{t.importText}</p>
    <ul>
      {#each list as c (c.key)}
        <li>
          <label class={{ off: !can(c) }}>
            <input type="checkbox" disabled={!can(c) || at !== null} checked={chosen.has(c.key)} onchange={(e) => tick(c.key, e.currentTarget.checked)} />
            <span class="what">
              <span class="cut" title={c.name}>{c.name || t.importBroken}</span>
              <span class={['soft cut', { bad: c.shape === 'missing' }]} title={c.folder}>
                {c.shape === 'missing' ? t.importMissing : c.shape === 'known' ? t.importKnown : c.shape === 'broken' ? t.importBad : c.folder}
              </span>
            </span>
            <span class="soft num">{size(c.size)}</span>
          </label>
        </li>
      {/each}
    </ul>
  {/if}

  {#snippet foot()}
    <button class="btn" disabled={at !== null} onclick={pick}>{t.importPick}</button>
    {#if list?.some(can)}
      <button class="btn main num" disabled={!chosen.size || at !== null} onclick={go}>
        {at === null ? t.importGo(chosen.size) : t.queue(Math.min(at + 1, chosen.size), chosen.size)}
      </button>
    {/if}
  {/snippet}
</Sheet>

<style>
  ul {
    max-height: 340px;
    margin: 14px -12px 0 0;
    padding-right: 12px;
    overflow-y: auto;
  }
  label {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 8px 0;
  }
  .what {
    flex: 1;
    display: grid;
    min-width: 0;
  }
  .off {
    color: var(--muted);
  }
  .soft {
    color: var(--muted);
    font-size: 13px;
  }
  .bad {
    color: var(--danger);
  }
</style>
