<!-- How Roy goes online: directly, or only through a VPN or a proxy. -->
<script lang="ts">
  import { untrack } from 'svelte'
  import { api } from '../lib/api'
  import { store } from '../lib/store.svelte'
  import PhoneSettings from './PhoneSettings.svelte'
  import type { Link, Settings } from '../lib/types'

  const t = $derived(store.t)
  const s = $derived(store.settings!)
  type Way = Settings['route']
  const ways: [Way, string, string][] = $derived([
    ['direct', t.wayDirect, t.wayDirectHint],
    ['vpn', t.wayVpn, t.wayVpnHint],
    ['proxy', t.wayProxy, t.wayProxyHint],
  ])

  /** What is picked here. It counts only once it is saved as `route`. */
  let way = $state<Way>(untrack(() => s.route))
  let links = $state.raw<Link[] | null>(null)
  let proxy = $state(untrack(() => ({ proxy: s.proxy, proxyUser: s.proxyUser, proxyPass: s.proxyPass })))
  let checking = $state(false)
  let error = $state<string | null>(null)

  const on = $derived(way === s.route)
  const link = $derived(links?.find((l) => l.name === s.vpn))
  const proxySaved = $derived(
    s.route === 'proxy' && proxy.proxy.trim() === s.proxy && proxy.proxyUser === s.proxyUser && proxy.proxyPass === s.proxyPass,
  )

  // A VPN may come up while this is open.
  $effect(() => {
    if (way !== 'vpn') return
    const look = async () => (links = await api.links())
    look()
    const timer = setInterval(look, 2000)
    return () => clearInterval(timer)
  })

  async function pick(to: Way) {
    way = to
    error = null
    if (to === 'direct') await store.save({ route: 'direct' })
    if (to !== 'vpn') return
    links = await api.links()
    const known = links.find((l) => l.name === s.vpn) ?? links.find((l) => l.vpn)
    if (known && way === 'vpn') await store.save({ route: 'vpn', vpn: known.name })
  }

  async function turnOn(e: Event) {
    e.preventDefault()
    const next = { ...proxy, proxy: proxy.proxy.trim(), route: 'proxy' as const }
    checking = true
    error = null
    try {
      await api.checkProxy({ ...s, ...next })
      await store.save(next)
    } catch (e) {
      error = store.explain(e)
    }
    checking = false
  }
</script>

<fieldset>
  <legend>{t.way}</legend>
  {#each ways as [id, name, hint]}
    <label class="way">
      <input type="radio" name="way" value={id} checked={way === id} onchange={() => pick(id)} />
      <span class="grow"><span>{name}</span><span class="soft">{hint}</span></span>
    </label>
    {#if way === id && id === 'vpn'}
      <div class="more">
        <label class="set">
          <span>{t.vpnPick}</span>
          <select class="field" value={on ? s.vpn : ''} onchange={(e) => store.save({ route: 'vpn', vpn: e.currentTarget.value })}>
            {#if !on}<option value="" disabled>{t.vpnChoose}</option>{/if}
            {#if on && links && !link}<option value={s.vpn}>{t.vpnOff(s.vpn)}</option>{/if}
            {#each links ?? [] as l (l.name)}<option value={l.name}>{l.name}{l.v4 ? ` (${l.v4})` : ''}</option>{/each}
          </select>
        </label>
        {#if !on}<p class="soft">{t.notYet} {links && !links.some((l) => l.vpn) ? t.vpnNone : ''}</p>
        {:else if link && !link.vpn}<p class="soft">{t.vpnPlain}</p>{/if}
      </div>
    {:else if way === id && id === 'proxy'}
      <form class="more" onsubmit={turnOn}>
        <label class="set">
          <span>{t.proxyAddress}</span>
          <input class="field num" bind:value={proxy.proxy} placeholder="127.0.0.1:1080" autocomplete="off" spellcheck="false" />
        </label>
        <label class="set">
          <span>{t.proxyUser}</span>
          <input class="field" bind:value={proxy.proxyUser} placeholder={t.ifNeeded} autocomplete="off" spellcheck="false" />
        </label>
        <label class="set">
          <span>{t.proxyPass}</span>
          <input class="field" type="password" bind:value={proxy.proxyPass} placeholder={t.ifNeeded} autocomplete="off" />
        </label>
        <div class="set">
          <p class={['soft', { bad: error }]} role="status">{error} {proxySaved ? (error ? '' : t.proxyWorks) : t.notYet}</p>
          {#if !proxySaved || error}
            <button class="btn" disabled={checking || !proxy.proxy.trim()}>{checking ? t.proxyChecking : t.proxyOn}</button>
          {/if}
        </div>
      </form>
    {/if}
  {/each}
</fieldset>

{#if s.route !== 'proxy'}
  <label class="set">
    <span class="grow">
      <span>{t.setPort}</span>
      {#if store.port}<span class="soft">{t.setPortHint(String(store.port))}</span>{/if}
    </span>
    <input
      class="field num"
      inputmode="numeric"
      placeholder={t.auto}
      value={s.port || ''}
      onchange={(e) => {
        const p = Math.round(Number(e.currentTarget.value))
        store.save({ port: p > 0 && p <= 65535 ? p : 0 })
        e.currentTarget.value = s.port ? String(s.port) : ''
      }}
    />
  </label>
{/if}
{#if s.route === 'direct'}
  <label class="set">
    <span>{t.setUpnp}</span>
    <input type="checkbox" checked={s.upnp} onchange={(e) => store.save({ upnp: e.currentTarget.checked })} />
  </label>
{/if}

<PhoneSettings />

<style>
  fieldset {
    margin: 0 0 12px;
    padding: 0;
    border: 0;
  }
  legend {
    padding: 8px 0 6px;
    font-weight: 600;
  }
  .way {
    display: flex;
    gap: 12px;
    padding: 8px 0;
  }
  input[type='radio'] {
    flex: none;
    width: 16px;
    height: 16px;
    margin: 3px 0 0;
    accent-color: var(--ink);
  }
  .more {
    padding: 2px 0 10px 28px;
  }
  .set {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    min-height: 46px;
  }
  .grow {
    display: grid;
    min-width: 0;
  }
  .soft {
    color: var(--muted);
    font-size: 13px;
  }
  .bad {
    color: var(--danger);
  }
  .field {
    width: 220px;
  }
</style>
