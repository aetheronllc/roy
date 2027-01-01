<script lang="ts">
  import { api } from '../lib/api'
  import { store } from '../lib/store.svelte'
  import Sheet from './Sheet.svelte'

  const t = $derived(store.t)
  const ids = $derived(store.removing ?? [])
  const one = $derived(store.torrents.find((x) => x.id === ids[0])?.name ?? '')
  let busy = $state(false)

  async function go(files: boolean) {
    busy = true
    for (const id of ids) await store.run(api.remove(id, files))
    await store.refresh()
    store.removing = null
  }
</script>

<Sheet title={ids.length > 1 ? t.removeMany(ids.length) : t.removeOne(one)} onclose={() => (store.removing = null)}>
  <p>{t.removeText}</p>
  {#snippet foot()}
    <button class="btn bad" disabled={busy} onclick={() => go(true)}>{t.removeFiles}</button>
    <!-- svelte-ignore a11y_autofocus -->
    <button class="btn main" autofocus disabled={busy} onclick={() => go(false)}>{t.removeKeep}</button>
  {/snippet}
</Sheet>
