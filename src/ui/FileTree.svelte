<!-- Files as folders with checkboxes. Used when adding a torrent and in the side panel. -->
<script lang="ts">
  import { SvelteSet } from 'svelte/reactivity'
  import { percent, size } from '../lib/format'
  import { store } from '../lib/store.svelte'
  import type { FileRow } from '../lib/types'
  import Icon from './Icon.svelte'

  let {
    files,
    chosen,
    onchange,
    onopen,
    onlink,
  }: {
    files: FileRow[]
    chosen: Set<number>
    onchange: (next: Set<number>) => void
    onopen?: (f: FileRow) => void
    onlink?: (f: FileRow) => void
  } = $props()

  interface Folder {
    name: string
    key: string
    folders: Map<string, Folder>
    files: { name: string; row: FileRow }[]
    ids: number[]
    size: number
  }

  const empty = (name: string, key: string): Folder => ({
    name, key, folders: new Map(), files: [], ids: [], size: 0,
  })

  const root = $derived.by(() => {
    const r = empty('', '')
    for (const row of files) {
      const path = row.path.split('/')
      const name = path.pop()!
      let at = r
      for (const p of path) {
        let next = at.folders.get(p)
        if (!next) at.folders.set(p, (next = empty(p, `${at.key}/${p}`)))
        at = next
        at.ids.push(row.id)
        at.size += row.size
      }
      at.files.push({ name, row })
    }
    return r
  })

  // Small torrents open fully; a torrent with thousands of files starts folded.
  const unfolded = new SvelteSet<string>()
  const folded = new SvelteSet<string>()
  const isOpen = (f: Folder) => (files.length > 120 ? unfolded.has(f.key) : !folded.has(f.key))
  function fold(f: Folder) {
    const set = files.length > 120 ? unfolded : folded
    if (!set.delete(f.key)) set.add(f.key)
  }

  function set(ids: number[], on: boolean) {
    const next = new Set(chosen)
    for (const id of ids) on ? next.add(id) : next.delete(id)
    onchange(next)
  }

  const MEDIA = /\.(mkv|mp4|m4v|avi|mov|webm|ts|m2ts|wmv|flv|mpe?g|mp3|flac|m4a|ogg|opus|wav|aac)$/i
  const collator = new Intl.Collator(undefined, { numeric: true })
</script>

{#snippet folder(f: Folder, depth: number)}
  {#each [...f.folders.values()].sort((a, b) => collator.compare(a.name, b.name)) as sub (sub.key)}
    {const on = $derived(sub.ids.filter((i) => chosen.has(i)).length)}
    <li class="line" style:padding-left="{depth * 20}px">
      <input
        type="checkbox"
        aria-label={sub.name}
        checked={on === sub.ids.length}
        indeterminate={on > 0 && on < sub.ids.length}
        onchange={() => set(sub.ids, on < sub.ids.length)}
      />
      <button class="name" aria-expanded={isOpen(sub)} onclick={() => fold(sub)}>
        <span class={['chev', { open: isOpen(sub) }]}><Icon name="chevron" size={14} /></span>
        <span class="cut">{sub.name}</span>
      </button>
      <span class="size num">{size(sub.size)}</span>
    </li>
    {#if isOpen(sub)}{@render folder(sub, depth + 1)}{/if}
  {/each}
  {#each [...f.files].sort((a, b) => collator.compare(a.name, b.name)) as { name, row } (row.id)}
    {const here = $derived(row.have >= row.size)}
    {const can = $derived(onopen && (here || MEDIA.test(name)))}
    <li class="line" style:padding-left="{depth * 20}px">
      <input
        type="checkbox"
        aria-label={name}
        checked={chosen.has(row.id)}
        onchange={(e) => set([row.id], e.currentTarget.checked)}
      />
      {#if can}
        <button class="name" title={here ? store.t.open : store.t.play} onclick={() => onopen!(row)}>
          <span class={['cut link', { faint: !chosen.has(row.id) }]}>{name}</span>
          {#if !here}<span class="play"><Icon name="play" size={14} fill /></span>{/if}
        </button>
        {#if !here && onlink}
          <button class="copy" title={store.t.copyStream} aria-label={store.t.copyStream} onclick={() => onlink(row)}>
            <Icon name="link" size={15} />
          </button>
        {/if}
      {:else}
        <span class={['name', { faint: !chosen.has(row.id) }]}><span class="cut" title={name}>{name}</span></span>
      {/if}
      {#if row.risk}
        {const what = $derived(row.risk === 'disguised' ? store.t.isDisguised : store.t.isProgram)}
        <span class={['risk', { bad: row.risk === 'disguised' }]} role="img" aria-label={what} title={what}><Icon name="alert" size={16} /></span>
      {/if}
      <span class="size num">
        {onopen && !here && row.have > 0 ? percent(row.have, row.size) : size(row.size)}
      </span>
    </li>
  {/each}
{/snippet}

<ul>{@render folder(root, 0)}</ul>

<style>
  .line {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 32px;
    font-size: 13.5px;
  }
  .name {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .chev {
    color: var(--muted);
    transition: transform 0.15s;
  }
  .chev.open {
    transform: rotate(90deg);
  }
  .play {
    color: var(--hue);
  }
  .copy {
    color: var(--muted);
    opacity: 0;
  }
  .line:hover .copy,
  .copy:focus-visible {
    opacity: 1;
  }
  .copy:hover {
    color: var(--ink);
  }
  .risk {
    color: var(--muted);
  }
  .risk.bad {
    color: var(--danger);
  }
  .faint,
  .size {
    color: var(--muted);
  }
  .size {
    white-space: nowrap;
  }
</style>
