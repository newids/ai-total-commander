<script lang="ts">
  import { app } from '$lib/state/app.svelte';
  import type { Side, SortKey, Tab } from '$lib/state/tab.svelte';
  import { page, run } from '$lib/commands';
  import { formatDate, formatSize } from '$lib/format';
  import { t } from '$lib/i18n.svelte';
  import { splitExt } from '$lib/paths';
  import Icon from './Icon.svelte';
  import RenameInput from './RenameInput.svelte';
  import VirtualList from './VirtualList.svelte';

  let { tab, side }: { tab: Tab; side: Side } = $props();
  const columns: SortKey[] = ['name', 'ext', 'size', 'date'];
  const active = $derived(app.active === side);
  const w = $derived(app.widths);
  const place = $derived(t('list.label', { side: t(side === 0 ? 'side.left' : 'side.right'), path: tab.path }));

  let anchor = 0;
  function mousedown(e: MouseEvent) {
    const el = (e.target as Element).closest<HTMLElement>('[data-i]');
    if ((e.target as Element).closest('input')) return;
    // Focus stays in the filter input, which is what receives typing and IME composition.
    e.preventDefault();
    app.activate(side);
    if (!el || app.preview) return;
    const i = Number(el.dataset.i);
    if (e.shiftKey) tab.selectRange(anchor, i);
    else {
      if (e.ctrlKey || e.metaKey) tab.toggle(i);
      anchor = i;
    }
    tab.moveTo(i);
  }

  function resize(e: PointerEvent, key: 'ext' | 'size' | 'date') {
    e.preventDefault();
    e.stopPropagation();
    const x = e.clientX;
    const start = app.widths[key];
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    handle.onpointermove = (m) => (app.widths[key] = Math.max(40, Math.min(260, start + x - m.clientX)));
    handle.onpointerup = () => (handle.onpointermove = null);
  }

  function input(e: Event & { currentTarget: HTMLInputElement }) {
    const v = e.currentTarget.value;
    // Some Korean IMEs deliver Space as text instead of a usable keydown.
    if (v === ' ') {
      e.currentTarget.value = '';
      void run('select.toggle');
    } else if (app.preview || app.busy) e.currentTarget.value = tab.filter;
    else tab.setFilter(v);
  }
</script>

<!-- svelte-ignore a11y_interactive_supports_focus -->
<div
  id="list-{side}"
  class={['grid', { active }]}
  role="grid"
  aria-label={place}
  aria-multiselectable="true"
  aria-rowcount={tab.count + 1}
  style:--cols="minmax(0, 1fr) {w.ext}px {w.size}px {w.date}px"
  onmousedown={mousedown}
  ondblclick={(e) => {
    if ((e.target as Element).closest('[data-i]') && !(e.target as Element).closest('input')) void run('nav.open');
  }}
>
  <div class="head row" role="row" aria-rowindex={1}>
    {#each columns as key}
      <div class="col" role="columnheader" aria-sort={tab.sortKey === key ? (tab.sortAsc ? 'ascending' : 'descending') : 'none'}>
        <button tabindex="-1" onclick={() => tab.sortBy(key)}>
          <span class="cut">{t(`col.${key}`)}</span>
          {#if tab.sortKey === key}<span class={['arrow', { desc: !tab.sortAsc }]}><Icon name="up" size={10} /></span>{/if}
        </button>
        {#if key !== 'name'}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <span class="grip" title={t('pane.resize')} onpointerdown={(e) => resize(e, key)}></span>
        {/if}
      </div>
    {/each}
  </div>

  {#key tab.id}
    <VirtualList
      count={tab.count}
      cursor={tab.cursor}
      initialTop={tab.scrollTop}
      onscrolled={(y) => (tab.scrollTop = y)}
      onpage={(n) => (page.rows = n)}
    >
      {#snippet row(i)}
        {const e = $derived(tab.rowAt(i))}
        {#if e}
          {const [base, ext] = $derived(splitExt(e.name, e.isDir))}
          {const selected = $derived(tab.isSelected(e.path))}
          <div
            id="row-{side}-{i}"
            data-i={i}
            class={['row', { cursor: i === tab.cursor, selected, hidden: e.hidden }]}
            role="row"
            aria-rowindex={i + 2}
            aria-selected={selected}
          >
            <div class="name" role="gridcell">
              <span class="mark" title={selected ? t('list.selected') : undefined}>{#if selected}<Icon name="check" size={12} />{/if}</span>
              <span class={['icon', { dir: e.isDir }]}><Icon name={e.isSymlink ? 'link' : e.isDir ? 'folder' : 'file'} /></span>
              {#if app.renaming?.side === side && app.renaming.entry.path === e.path}
                <RenameInput entry={e} />
              {:else}
                <span class="cut" title={e.name}>{base}</span>
              {/if}
            </div>
            <div class="cut" role="gridcell">{ext}</div>
            <div class="cut num right" role="gridcell" title={e.isDir ? undefined : `${e.size.toLocaleString()} B`}>
              {e.isSymlink ? t('list.link') : e.isDir ? t('list.dir') : formatSize(e.size)}
            </div>
            <div class="cut num right" role="gridcell">{formatDate(e.modifiedMs)}</div>
          </div>
        {:else}
          <div id="row-{side}-{i}" data-i={i} class={['row', { cursor: i === tab.cursor }]} role="row" aria-rowindex={i + 2} aria-selected="false">
            <div class="name" role="gridcell" aria-label={t('list.up')}><span class="mark"></span><Icon name="up" /><span>..</span></div>
          </div>
        {/if}
      {/snippet}
    </VirtualList>
  {/key}

  {#if tab.listing && !tab.visible.length}
    <p class="note dim">{tab.filter ? t('list.noMatch', { q: tab.filter }) : t('list.empty')}</p>
  {/if}

  <!-- The keyboard focus of the list. Being a real text field, it accepts IME input from the first letter. -->
  <label class={['filter', { shown: tab.filter }]}>
    <Icon name="search" size={12} />
    <span class="dim">{t('list.filter')}</span>
    <input
      id="list-input-{side}"
      data-list={side}
      role="combobox"
      aria-label="{place}. {t('list.filter')}"
      aria-expanded="true"
      aria-haspopup="grid"
      aria-controls="list-{side}"
      aria-activedescendant={tab.count ? `row-${side}-${tab.cursor}` : undefined}
      autocomplete="off"
      autocapitalize="off"
      spellcheck="false"
      value={tab.filter}
      oninput={input}
      onfocus={() => (app.active = side)}
    />
  </label>
</div>

<style>
  .grid {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    user-select: none;
    -webkit-user-select: none;
  }
  .row {
    display: grid;
    grid-template-columns: var(--cols);
    align-items: center;
    height: var(--row);
  }
  .row > :global(*) {
    padding: 0 6px;
  }
  .right {
    text-align: right;
  }
  .head {
    flex: none;
    height: 24px;
    border-bottom: 1px solid var(--line);
    background: var(--raised);
    overflow: hidden;
    scrollbar-gutter: stable;
  }
  .head .col {
    position: relative;
    height: 100%;
    padding: 0;
  }
  .col + .col {
    border-left: 1px solid var(--line);
  }
  .col button {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
    height: 100%;
    padding: 0 6px;
    border: 0;
    background: none;
    color: var(--dim);
  }
  .col button:hover {
    color: var(--text);
  }
  .arrow.desc {
    transform: rotate(180deg);
  }
  .grip {
    position: absolute;
    inset: 0 auto 0 -4px;
    width: 8px;
    cursor: col-resize;
    touch-action: none;
  }
  .name {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    padding-left: 2px !important;
  }
  .mark {
    flex: none;
    width: 13px;
  }
  .icon {
    color: var(--dim);
  }
  .icon.dir {
    color: var(--accent);
  }
  .row[data-i] > div:not(.name) {
    color: var(--dim);
  }
  .hidden .name > :global(*) {
    opacity: 0.72;
  }
  .row.selected,
  .row.selected > div:not(.name),
  .row.selected .icon {
    color: var(--selected-text);
  }
  .selected {
    background: var(--selected);
  }
  .cursor {
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .active .cursor {
    box-shadow: inset 0 0 0 1px var(--accent);
  }
  .active:focus-within .cursor {
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }
  .active .cursor:not(.selected) {
    background: var(--cursor);
  }
  .note {
    position: absolute;
    top: 60px;
    left: 24px;
    right: 24px;
    margin: 0;
    pointer-events: none;
  }
  .filter {
    position: absolute;
    left: 8px;
    bottom: 8px;
    display: flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 8px;
    border: 1px solid var(--accent);
    border-radius: 4px;
    background: var(--panel);
    box-shadow: 0 2px 8px rgb(0 0 0 / 18%);
  }
  .filter:not(.shown) {
    opacity: 0;
    pointer-events: none;
  }
  .filter input {
    width: 180px;
    border: 0;
    outline: 0;
    background: none;
  }
</style>
