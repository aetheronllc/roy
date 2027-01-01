<!-- A modal built on <dialog>, which brings focus trapping and Esc for free. -->
<script lang="ts">
  import { onMount, type Snippet } from 'svelte'
  import { store } from '../lib/store.svelte'
  import Icon from './Icon.svelte'

  let {
    title,
    note = '',
    wide = false,
    onclose,
    children,
    foot,
  }: {
    title: string
    note?: string
    wide?: boolean
    onclose: () => void
    children: Snippet
    foot?: Snippet
  } = $props()

  let el: HTMLDialogElement
  onMount(() => {
    el.showModal()
    // Without an obvious first field, do not let the close button grab the focus.
    if (!el.querySelector('[autofocus]') && document.activeElement?.ariaLabel === store.t.close) el.focus()
  })
</script>

<dialog class={{ wide }}
  tabindex="-1"
  bind:this={el}
 
  aria-label={title}
  oncancel={(e) => {
    e.preventDefault()
    onclose()
  }}
  onmousedown={(e) => e.target === el && onclose()}
>
  <div class="box">
    <header>
      <h2>{title}</h2>
      {#if note}<span class="note num">{note}</span>{/if}
      <button class="icon" aria-label={store.t.close} title={store.t.close} onclick={onclose}>
        <Icon name="close" />
      </button>
    </header>
    <div class="content">{@render children()}</div>
    {#if foot}<footer>{@render foot()}</footer>{/if}
  </div>
</dialog>

<style>
  dialog {
    width: min(480px, calc(100vw - 48px));
    max-height: calc(100vh - 48px);
    padding: 0;
    border: 0;
    border-radius: 14px;
    color: var(--ink);
    background: var(--page);
    box-shadow: 0 24px 64px rgb(6 14 20 / 0.32);
    animation: rise 0.16s ease-out;
    overflow: hidden;
  }
  dialog:focus {
    outline: none;
  }
  dialog.wide {
    width: min(620px, calc(100vw - 48px));
  }
  dialog::backdrop {
    background: var(--shade);
  }
  @keyframes rise {
    from {
      transform: translateY(10px);
      opacity: 0;
    }
  }
  .box {
    display: flex;
    flex-direction: column;
    max-height: calc(100vh - 48px);
  }
  header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 18px 16px 10px 24px;
  }
  h2 {
    flex: 1;
    min-width: 0;
    font-size: 19px;
    font-weight: 600;
    line-height: 1.3;
    overflow-wrap: anywhere;
  }
  .note {
    color: var(--muted);
  }
  .content {
    padding: 4px 24px 20px;
    overflow-y: auto;
  }
  footer {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
    padding: 14px 24px;
    border-top: 1px solid var(--line);
  }
</style>
