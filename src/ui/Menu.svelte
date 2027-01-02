<!-- Right-click menu for one or more torrents. -->
<script lang="ts">
  import { onMount } from 'svelte'
  import { api } from '../lib/api'
  import { running, store } from '../lib/store.svelte'
  import type { Torrent } from '../lib/types'

  let { x, y, items, onclose }: { x: number; y: number; items: Torrent[]; onclose: () => void } = $props()
  const t = $derived(store.t)
  const one = $derived(items.length === 1 ? items[0] : undefined)
  const on = $derived(items.some(running))
  let el: HTMLDivElement
  let pos = $state({ left: 0, top: 0 })

  onMount(() => {
    pos = {
      left: Math.min(x, innerWidth - el.offsetWidth - 8),
      top: Math.min(y, innerHeight - el.offsetHeight - 8),
    }
    el.querySelector('button')?.focus()
    const out = (e: Event) => !el.contains(e.target as Node) && onclose()
    addEventListener('pointerdown', out, true)
    addEventListener('blur', onclose)
    return () => {
      removeEventListener('pointerdown', out, true)
      removeEventListener('blur', onclose)
    }
  })

  function keys(e: KeyboardEvent) {
    e.stopPropagation()
    if (e.key === 'Escape') onclose()
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key]
    if (!step) return
    e.preventDefault()
    const all = [...el.querySelectorAll('button')]
    const i = all.indexOf(document.activeElement as HTMLButtonElement)
    all[(i + step + all.length) % all.length]?.focus()
  }

  // First the action, then the closing: once closed, the menu no longer knows its torrents.
  const act = (f: () => void) => () => {
    f()
    onclose()
  }
</script>

<div bind:this={el} class="menu" role="menu" tabindex="-1" style:left="{pos.left}px" style:top="{pos.top}px" onkeydown={keys}>
  <button role="menuitem" onclick={act(() => store.toggle(items))}>
    {on ? (one?.state === 'seeding' ? t.stopSeeding : t.pause) : one?.state === 'done' ? t.seed : t.resume}
  </button>
  {#if one?.state === 'queued'}
    <button role="menuitem" onclick={act(() => store.run(api.startNow(one.id)))}>{t.startNow}</button>
  {/if}
  {#if one}
    <button role="menuitem" onclick={act(() => store.run(api.reveal(one.id)))}>{t.openFolder}</button>
    <button role="menuitem" onclick={act(() => store.copyMagnet(one.id))}>{t.copyMagnet}</button>
  {/if}
  <hr />
  {#if one?.moving != null}
    <button role="menuitem" onclick={act(() => store.run(api.cancelMove(one.id)))}>{t.cancelMove}</button>
  {:else if !items.some((i) => i.shared)}
    <button role="menuitem" onclick={act(() => store.move(items.map((i) => i.id)))}>{t.move}</button>
  {/if}
  {#if items.every((i) => i.state !== 'checking')}
    <button role="menuitem" onclick={act(() => items.forEach((i) => store.run(api.recheck(i.id))))}>{t.recheck}</button>
  {/if}
  <hr />
  <button role="menuitem" class="bad" onclick={act(() => (store.removing = items.map((i) => i.id)))}>{t.remove}</button>
</div>

<style>
  .menu {
    position: fixed;
    z-index: 5;
    min-width: 210px;
    padding: 6px;
    border-radius: 10px;
    background: var(--page);
    border: 1px solid var(--line);
    box-shadow: 0 10px 30px rgb(6 14 20 / 0.2);
  }
  button {
    display: block;
    width: 100%;
    padding: 7px 12px;
    border-radius: 6px;
  }
  button:hover,
  button:focus {
    background: var(--pick);
    outline: none;
  }
  .bad {
    color: var(--danger);
  }
  hr {
    border: 0;
    border-top: 1px solid var(--line);
    margin: 6px 12px;
  }
</style>
