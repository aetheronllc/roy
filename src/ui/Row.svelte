<script lang="ts">
  import { duration, number, percent, size, speed } from '../lib/format'
  import { finished, running, store } from '../lib/store.svelte'
  import type { Torrent } from '../lib/types'
  import Icon from './Icon.svelte'
  import Ribbon from './Ribbon.svelte'

  let { item }: { item: Torrent } = $props()
  const t = $derived(store.t)
  const on = $derived(running(item))
  const whole = $derived(finished(item))
  const color = $derived(store.hue(item))
  const eta = $derived.by(() => {
    const s = store.etas.get(item.id)
    return s === undefined ? null : duration(s)
  })
  const action = $derived(
    item.state === 'seeding' ? t.stopSeeding : item.state === 'done' ? t.seed : on ? t.pause : t.resume,
  )
  const status = $derived(
    item.moving !== null ? t.sMoving(percent(item.moving, 1)) : {
      checking: t.sChecking,
      downloading: eta ? t.left(eta) : item.peers ? t.sDownloading : t.sSearching,
      queued: t.sQueued,
      seeding: t.sSeeding,
      paused: t.sPaused,
      done: t.sDone,
      error: t.sError,
    }[item.state],
  )
</script>

<div class={['row', { picked: store.selected.has(item.id) }]} style:--hue={color}>
  <button
    class={['toggle', { on }]}
   
    title={action}
    aria-label="{action}: {item.name}"
    tabindex="-1"
    onclick={(e) => {
      e.stopPropagation()
      store.toggle([item])
    }}
  >
    {#if item.state === 'error'}
      <Icon name="alert" />
    {:else if item.state === 'seeding'}
      <span class="swap"><Icon name="up" /></span><span class="over"><Icon name="pause" /></span>
    {:else if item.state === 'done'}
      <span class="swap"><Icon name="check" /></span><span class="over"><Icon name="up" /></span>
    {:else}
      <Icon name={on ? 'pause' : 'play'} fill={!on} />
    {/if}
  </button>

  <div class="body">
    <div class="name cut" title={item.name}>{item.name}</div>
    {#if item.map}
      <Ribbon map={item.map} {color} dim={!on || item.state === 'queued'} />
    {:else if item.state === 'checking'}
      <div class="bar"><i style:width={percent(item.have, item.total)}></i></div>
    {:else}
      <div class={['bar whole', { off: !on }]}></div>
    {/if}
    <div class="facts num">
      {#if item.error}
        <span class="error cut" title={item.error}>{store.explain(item.error)}</span>
      {:else if whole}
        <span>{size(item.total)}</span>
        {#if item.shared}<span>{t.yours}</span>{/if}
        {#if item.uploaded > 0}
          <span>{t.sent(size(item.uploaded))}</span>
          <span class="extra">{t.ratio(number(item.uploaded / Math.max(1, item.total), 2))}</span>
        {/if}
      {:else}
        <span>{t.ofTotal(size(item.have), size(item.total))}</span>
      {/if}
      {#if item.peers > 0}<span class="extra">{t.peers(item.peers)}</span>{/if}
    </div>
  </div>

  <div class="side">
    <div class="big num">
      {#if item.state === 'downloading' && item.down > 1023}{speed(item.down)}
      {:else if item.state === 'seeding' && item.up > 1023}<Icon name="up" size={16} />{speed(item.up)}
      {:else if !whole && item.state !== 'error'}{percent(item.have, item.total)}{/if}
    </div>
    <div class="state num">{status}</div>
  </div>
</div>

<style>
  .row {
    display: grid;
    grid-template-columns: 40px minmax(0, 1fr) 132px;
    gap: 16px;
    align-items: center;
    padding: 12px 24px;
  }
  .row:hover {
    background: var(--hover);
  }
  .picked,
  .picked:hover {
    background: var(--pick);
  }
  .toggle {
    position: relative;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    color: var(--hue);
    background: color-mix(in srgb, var(--hue) 16%, transparent);
  }
  .toggle:not(.on) {
    color: var(--muted);
    background: color-mix(in srgb, var(--muted) 15%, transparent);
  }
  .toggle:hover {
    color: var(--page);
    background: var(--hue);
  }
  .over {
    display: none;
  }
  .toggle:hover .over {
    display: block;
  }
  .toggle:hover .swap {
    display: none;
  }
  .body {
    display: grid;
    gap: 7px;
  }
  .name {
    font-size: 15px;
    font-weight: 540;
    line-height: 1.3;
  }
  .bar {
    height: 12px;
    border-radius: 3px;
    background: var(--track);
    overflow: hidden;
  }
  .bar i {
    display: block;
    height: 100%;
    background: var(--muted);
  }
  /* A finished torrent has nothing left to show, so it gets out of the way. */
  .bar.whole {
    height: 4px;
    border-radius: 2px;
    background: var(--hue);
  }
  .bar.off {
    opacity: 0.4;
  }
  .facts {
    display: flex;
    gap: 18px;
    font-size: 13px;
    color: var(--muted);
    white-space: nowrap;
    min-width: 0;
  }
  .error {
    color: var(--danger);
  }
  .side {
    text-align: right;
    white-space: nowrap;
  }
  .big {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 3px;
    font: 600 24px/1.1 var(--num);
    min-height: 26px;
  }
  .big:empty {
    display: none;
  }
  .state {
    font-size: 13px;
    color: var(--muted);
  }
  @media (max-width: 760px) {
    .extra {
      display: none;
    }
  }
</style>
