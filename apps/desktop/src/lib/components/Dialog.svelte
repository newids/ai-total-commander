<script lang="ts">
  import { onMount, tick, type Snippet } from 'svelte';
  import { app } from '$lib/state/app.svelte';
  import { t } from '$lib/i18n.svelte';
  import Icon from './Icon.svelte';

  interface Props {
    title: string;
    onclose?: () => void;
    width?: number;
    height?: string;
    side?: 0 | 1;
    onkeydown?: (e: KeyboardEvent) => void;
    children: Snippet;
    footer?: Snippet;
  }
  let { title, onclose, width = 460, height, side, onkeydown, children, footer }: Props = $props();
  let el: HTMLDialogElement;

  // The native modal makes the rest of the page inert; focus return is handled here because
  // Svelte removes the element without calling close().
  onMount(() => {
    const before = document.activeElement;
    el.showModal();
    el.querySelector<HTMLElement>('[data-autofocus]')?.focus();
    return () => {
      void tick().then(() => {
        if (app.dialogs.length && before instanceof HTMLElement && before.isConnected) before.focus();
        else if (!document.querySelector('dialog[open]')) void app.focusMain();
      });
    };
  });

  function keydown(e: KeyboardEvent) {
    if (e.isComposing) return;
    onkeydown?.(e);
    if (e.defaultPrevented) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      onclose?.();
    } else if (e.key === 'Tab') {
      const items = [...el.querySelectorAll<HTMLElement>('button, input, select, [tabindex="0"]')].filter((x) => !x.matches(':disabled') && x.tabIndex >= 0);
      const edge = e.shiftKey ? items[0] : items.at(-1);
      if (!items.length || document.activeElement === edge) {
        e.preventDefault();
        (e.shiftKey ? items.at(-1) : items[0])?.focus();
      }
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<dialog
  bind:this={el}
  aria-label={title}
  style:width="{width}px"
  style:height
  class={{ left: side === 0, right: side === 1 }}
  onkeydown={keydown}
  oncancel={(e) => {
    // Escape while nothing inside has the focus.
    e.preventDefault();
    onclose?.();
  }}
  onclose={() => onclose?.()}
>
  <header>
    <h2>{title}</h2>
    {#if onclose}
      <button class="icon-btn" tabindex="-1" aria-label={t('btn.close')} onclick={onclose}><Icon name="close" /></button>
    {/if}
  </header>
  <div class="body">{@render children()}</div>
  {#if footer}<footer>{@render footer()}</footer>{/if}
</dialog>

<style>
  dialog {
    max-width: calc(100vw - 32px);
    max-height: calc(100vh - 64px);
    padding: 0;
    border: 1px solid var(--field-line);
    border-radius: 6px;
    background: var(--panel);
    color: var(--text);
    box-shadow: 0 8px 28px rgb(0 0 0 / 28%);
    overflow: hidden;
  }
  dialog[open] {
    display: flex;
    flex-direction: column;
  }
  dialog.left {
    margin: 60px auto auto 12px;
  }
  dialog.right {
    margin: 60px auto auto calc(50vw + 6px);
  }
  dialog::backdrop {
    background: var(--shade);
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 8px 8px 16px;
    border-bottom: 1px solid var(--line);
  }
  h2 {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
  }
  .body {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 14px 16px;
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding: 10px 16px;
    border-top: 1px solid var(--line);
    background: var(--raised);
  }
</style>
