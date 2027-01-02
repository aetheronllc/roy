<!-- What can be changed about one torrent: limits, trackers, folder. -->
<script lang="ts">
  import { untrack } from 'svelte'
  import { api } from '../lib/api'
  import { number } from '../lib/format'
  import { store } from '../lib/store.svelte'
  import type { Details, Torrent } from '../lib/types'

  let { item, info }: { item: Torrent; info: Details } = $props()
  const t = $derived(store.t)
  const MB = 1024 * 1024
  const inMB = (b: number) => (b ? number(b / MB, b % MB ? 2 : 0) : '')

  let limits = $state(untrack(() => [info.downLimit, info.upLimit] as [number, number]))
  let text = $state(untrack(() => info.trackers.join('\n')))
  let saved = $state(untrack(() => info.trackers.join('\n')))
  let busy = $state(false)

  function limit(which: 0 | 1, e: Event & { currentTarget: HTMLInputElement }) {
    const n = parseFloat(e.currentTarget.value.replace(/\s/g, '').replace(',', '.'))
    limits[which] = isFinite(n) && n > 0 ? Math.min(4e9, Math.round(n * MB)) : 0
    e.currentTarget.value = inMB(limits[which])
    store.run(api.setLimits(item.id, limits[0], limits[1]))
  }

  async function trackers() {
    busy = true
    const list = text.split(/\s+/).filter(Boolean)
    const ok = await api.setTrackers(item.id, list).then(() => true, (e) => (store.say(store.explain(e), true), false))
    if (ok) saved = text = list.join('\n')
    busy = false
  }
</script>

{#each [t.limitDown, t.limitUp] as label, i}
  <label>
    <span>{label}</span>
    <span class="unit">
      <input class="field num" inputmode="decimal" placeholder={t.noLimit} value={inMB(limits[i as 0 | 1])} onchange={(e) => limit(i as 0 | 1, e)} />
      {t.units[2]}{t.perSec}
    </span>
  </label>
{/each}

<label class="col" for="trackers">{t.trackers}</label>
<textarea id="trackers" class="field" rows="5" spellcheck="false" placeholder={t.trackersHint} bind:value={text}></textarea>
{#if text !== saved}
  <div class="acts">
    <button class="btn" onclick={() => (text = saved)}>{t.cancel}</button>
    <button class="btn main" disabled={busy || item.state === 'checking'} onclick={trackers}>{t.save}</button>
  </div>
{/if}

<div class="acts">
  {#if item.moving !== null}<button class="btn" onclick={() => store.run(api.cancelMove(item.id))}>{t.cancelMove}</button>
  {:else if !item.shared}<button class="btn" onclick={() => store.move([item.id])}>{t.move}</button>{/if}
  <button class="btn" disabled={item.state === 'checking'} onclick={() => store.run(api.recheck(item.id))}>{t.recheck}</button>
</div>

<style>
  label {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 44px;
  }
  .col {
    min-height: 0;
    margin: 10px 0 6px;
  }
  .unit {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--muted);
  }
  .unit .field {
    width: 112px;
    color: var(--ink);
  }
  textarea {
    width: 100%;
    height: auto;
    padding: 9px 12px;
    font-size: 13px;
    line-height: 1.5;
    color: inherit;
    font-family: inherit;
    resize: vertical;
    white-space: pre;
  }
  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 12px;
  }
</style>
