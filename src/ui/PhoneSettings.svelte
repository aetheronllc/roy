<!-- A page for the phone, opened with a QR code. -->
<script lang="ts">
  import { onMount } from 'svelte'
  import { api } from '../lib/api'
  import { store } from '../lib/store.svelte'
  import type { Remote } from '../lib/types'

  const t = $derived(store.t)
  let r = $state.raw<Remote | null>(null)
  onMount(async () => (r = await api.remote()))

  const side = $derived(Math.sqrt(r?.code.length ?? 0))
  const dots = $derived(
    (r?.code ?? []).map((on, i) => (on ? `M${i % side} ${Math.floor(i / side)}h1v1h-1z` : '')).join(''),
  )
  const set = async (p: Promise<Remote>) => {
    r = (await store.run(p)) ?? r
  }
</script>

{#if r}
  <label>
    <span class="grow"><span>{t.phone}</span><span class="soft">{t.phoneHint}</span></span>
    <input type="checkbox" checked={r.on} onchange={(e) => set(api.setRemote(e.currentTarget.checked))} />
  </label>
  {#if r.error}<p class="bad">{store.explain(r.error)}</p>{/if}
  {#if r.code.length}
    <div class="phone">
      <svg viewBox="-2 -2 {side + 4} {side + 4}" role="img" aria-label={t.phoneCode}><path d={dots} /></svg>
      <div>
        <p>{t.phoneScan}</p>
        <p class="soft">{t.phoneSafe}</p>
        <button class="link" onclick={() => set(api.renewRemote())}>{t.phoneOut}</button>
      </div>
    </div>
  {/if}
{/if}

<style>
  label {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    min-height: 46px;
    margin-top: 12px;
  }
  .grow {
    display: grid;
  }
  .soft {
    color: var(--muted);
    font-size: 13px;
  }
  .bad {
    color: var(--danger);
  }
  .phone {
    display: flex;
    gap: 20px;
    margin-top: 12px;
  }
  .phone div {
    display: grid;
    align-content: start;
    justify-items: start;
    gap: 8px;
  }
  /* Dark on light in both themes: some cameras do not read it the other way round. */
  svg {
    flex: none;
    width: 184px;
    height: 184px;
    border-radius: 8px;
    background: #fff;
    fill: #10202b;
    shape-rendering: crispEdges;
  }
</style>
