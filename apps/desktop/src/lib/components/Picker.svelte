<script lang="ts" module>
  export interface PickItem {
    id: string;
    label: string;
    hint?: string;
  }
</script>

<script lang="ts">
  import { t } from '$lib/i18n.svelte';
  import Dialog from './Dialog.svelte';

  interface Props {
    title: string;
    placeholder?: string;
    search: (query: string) => PickItem[];
    side?: 0 | 1;
    width?: number;
    onpick: (id: string) => void;
    onclose: () => void;
  }
  let { title, placeholder = '', search, side, width = 520, onpick, onclose }: Props = $props();
  let query = $state('');
  let index = $state(0);
  let list: HTMLUListElement;
  const items = $derived(search(query));

  $effect(() => {
    list.children[index]?.scrollIntoView({ block: 'nearest' });
  });

  function keydown(e: KeyboardEvent) {
    if (e.isComposing || !items.length) return;
    const n = items.length;
    if (e.key === 'ArrowDown') index = (index + 1) % n;
    else if (e.key === 'ArrowUp') index = (index + n - 1) % n;
    else if (e.key === 'PageDown') index = Math.min(n - 1, index + 10);
    else if (e.key === 'PageUp') index = Math.max(0, index - 10);
    else if (e.key === 'Enter') onpick(items[index].id);
    else return;
    e.preventDefault();
  }
</script>

<Dialog {title} {onclose} {side} {width}>
  <input
    class="field"
    data-autofocus
    role="combobox"
    aria-label={title}
    aria-expanded="true"
    aria-controls="picker-list"
    aria-activedescendant={items.length ? `pick-${index}` : undefined}
    autocomplete="off"
    spellcheck="false"
    {placeholder}
    bind:value={query}
    oninput={() => (index = 0)}
    onkeydown={keydown}
  />
  <ul id="picker-list" role="listbox" aria-label={title} bind:this={list}>
    {#each items as item, i (item.id)}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <li id="pick-{i}" role="option" aria-selected={i === index} onclick={() => onpick(item.id)}>
        <span class="cut">{item.label}</span>
        {#if item.hint}<span class="dim hint">{item.hint}</span>{/if}
      </li>
    {/each}
  </ul>
  {#if !items.length}<p class="dim">{t('palette.none')}</p>{/if}
</Dialog>

<style>
  ul {
    height: 340px;
    max-height: 50vh;
    margin: 10px 0 0;
    padding: 0;
    list-style: none;
    overflow: auto;
  }
  li {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    padding: 0 8px;
    line-height: 26px;
    border-radius: 3px;
  }
  li:hover {
    background: var(--raised);
  }
  li[aria-selected='true'] {
    background: var(--cursor);
    box-shadow: inset 0 0 0 1px var(--accent);
  }
  .hint {
    flex: none;
  }
  p {
    position: absolute;
    margin: 48px 8px;
  }
</style>
