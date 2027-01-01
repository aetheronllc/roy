<script lang="ts">
  import { onDestroy } from 'svelte'
  import { api } from '../lib/api'
  import { percent, size } from '../lib/format'
  import { store } from '../lib/store.svelte'
  import Icon from './Icon.svelte'
  import Sheet from './Sheet.svelte'

  const t = $derived(store.t)
  const path = $derived(store.sharing)
  let done = $state(0)
  let total = $state(0)
  let link = $state('')
  let error = $state('')

  $effect(() => {
    if (path) start(path)
  })

  async function start(path: string) {
    const timer = setInterval(async () => ([done, total] = await api.shareProgress()), 150)
    try {
      const id = await api.share(path)
      const d = await api.details(id)
      await store.refresh()
      store.filter = 'all'
      store.query = ''
      store.selected = new Set([id])
      link = d.magnet
    } catch (e) {
      if (!String(e).includes('cancelled')) error = store.explain(e)
    }
    clearInterval(timer)
  }

  async function pick(p: Promise<string | null>) {
    const chosen = await store.run(p)
    if (chosen) store.sharing = chosen
  }

  const close = () => (store.sharing = null)
  onDestroy(() => !link && !error && api.cancelShare())
  const focus = (el: HTMLElement) => el.focus({ preventScroll: true })
</script>

<Sheet title={link ? t.shareReady : path ? path.split(/[\\/]/).filter(Boolean).pop()! : t.shareTitle} onclose={close}>
  {#if error}
    <p class="error">{error}</p>
  {:else if link}
    <p>{t.shareNote}</p>
    <input class="field link-box" readonly value={link} aria-label={t.shareCopy} onfocus={(e) => e.currentTarget.select()} />
  {:else if path}
    <div class="bar" role="progressbar" aria-label={t.shareReading} aria-valuenow={total ? Math.floor((done / total) * 100) : 0}>
      <i style:width={percent(done, total)}></i>
    </div>
    <p class="num">{t.shareReading}{#if total}: {t.ofTotal(size(done), size(total))}{/if}</p>
  {:else}
    <p>{t.shareText}</p>
  {/if}

  {#snippet foot()}
    {#if error}
      <button class="btn main" {@attach focus} onclick={close}>{t.close}</button>
    {:else if link}
      <button class="btn" onclick={close}>{t.close}</button>
      <button class="btn main" {@attach focus} onclick={() => store.copy(link, t.copied)}><Icon name="link" size={18} />{t.shareCopy}</button>
    {:else if path}
      <button class="btn" onclick={close}>{t.cancel}</button>
    {:else}
      <button class="btn" onclick={() => pick(api.pickFile())}>{t.shareFile}</button>
      <button class="btn main" {@attach focus} onclick={() => pick(api.pickFolder())}><Icon name="folder" size={18} />{t.shareFolder}</button>
    {/if}
  {/snippet}
</Sheet>

<style>
  .error {
    color: var(--danger);
    overflow-wrap: anywhere;
  }
  .link-box {
    width: 100%;
    margin-top: 16px;
  }
  .bar {
    height: 12px;
    margin: 6px 0 12px;
    border-radius: 3px;
    background: var(--track);
    overflow: hidden;
  }
  .bar i {
    display: block;
    height: 100%;
    background: var(--ink);
    transition: width 0.15s linear;
  }
</style>
