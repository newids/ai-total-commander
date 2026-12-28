<script lang="ts">
  import { app } from '$lib/state/app.svelte';
  import type { PlanPreview } from '$lib/state/preview.svelte';
  import { page } from '$lib/commands';
  import { chordOf } from '$lib/keymap';
  import { issueText, t } from '$lib/i18n.svelte';
  import { dirname } from '$lib/paths';
  import Icon from './Icon.svelte';
  import VirtualList from './VirtualList.svelte';

  let { plan }: { plan: PlanPreview } = $props();
  const rows = $derived(plan.rows);

  function keydown(e: KeyboardEvent) {
    const n = rows[plan.cursor];
    const c = plan.cursor;
    switch (chordOf(e)) {
      case 'ArrowUp': plan.moveTo(c - 1); break;
      case 'ArrowDown': plan.moveTo(c + 1); break;
      case 'PageUp': plan.moveTo(c - page.rows); break;
      case 'PageDown': plan.moveTo(c + page.rows); break;
      case 'Home': plan.moveTo(0); break;
      case 'End': plan.moveTo(rows.length - 1); break;
      case 'ArrowLeft': if (n && plan.view === 'tree') plan.collapse(n, true); break;
      case 'ArrowRight': if (n && plan.view === 'tree') plan.collapse(n, false); break;
      case 'Space': if (n) plan.toggle(n); break;
      case 'Enter': if (!e.repeat) void app.runPreview(); break;
      case 'Escape': app.cancelPreview(); break;
      default: return;
    }
    e.preventDefault();
    e.stopPropagation();
  }
</script>

<section aria-label={t('plan.title')}>
  <header>
    <strong>{t('plan.title')}</strong>
    <span class="tag">{t('plan.virtual')}</span>
    <span class="cut dim path" title={plan.root.path}>{plan.root.path}</span>
  </header>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions, a11y_no_noninteractive_tabindex -->
  <div
    id="plan-rows"
    class="rows"
    role="treegrid"
    tabindex="0"
    aria-label={t('plan.title')}
    aria-rowcount={rows.length}
    aria-activedescendant={rows.length ? `plan-row-${plan.cursor}` : undefined}
    onkeydown={keydown}
    onclick={(e) => {
      const row = (e.target as Element).closest<HTMLElement>('[data-i]');
      if (!row) return;
      plan.moveTo(Number(row.dataset.i));
      if ((e.target as Element).closest('.box')) plan.toggle(rows[plan.cursor]);
      else if ((e.target as Element).closest('.twist')) plan.collapse(rows[plan.cursor], !plan.isCollapsed(rows[plan.cursor]));
    }}
  >
    <VirtualList count={rows.length} cursor={plan.cursor} role="presentation" onpage={(n) => (page.rows = n)}>
      {#snippet row(i)}
        {const n = $derived(rows[i])}
        {const mark = $derived(plan.mark(n))}
        {const issue = $derived(plan.issue(n))}
        {const from = $derived(plan.origin(n))}
        {const tree = $derived(plan.view === 'tree')}
        <div
          id="plan-row-{i}"
          data-i={i}
          class={['row', mark, { cursor: i === plan.cursor }]}
          role="row"
          aria-rowindex={i + 1}
          aria-level={tree ? n.depth : 1}
          aria-expanded={tree && n.children.length ? !plan.isCollapsed(n) : undefined}
          aria-selected={n.op ? mark !== 'excluded' : undefined}
          title={plan.title(n)}
        >
          <span class={['box', { off: !n.op }]} role="gridcell">
            {#if n.op}<span class="check">{#if mark !== 'excluded'}<Icon name="check" size={11} />{/if}</span>{/if}
          </span>
          <span class="name" role="gridcell" style:padding-left="{tree ? (n.depth - 1) * 16 : 0}px">
            {#if tree}
              <span class="twist">{#if n.children.length}<Icon name={plan.isCollapsed(n) ? 'right' : 'down'} size={12} />{/if}</span>
            {/if}
            {#if tree || !n.op?.source || !n.op.target}
              <span class="cut label">{n.name}</span>
              {#if from}<span class="cut dim">← {from}</span>{/if}
            {:else}
              <span class="cut dim">{n.op.source}</span><span class="dim">→</span>
              <span class="cut label">{n.op.kind === 'rename' ? n.name : `${dirname(n.path)?.slice(plan.root.path.length) || '.'} / ${n.name}`}</span>
            {/if}
          </span>
          <span class="why cut dim" role="gridcell">{issue ? issueText(issue) : mark === 'existing' ? '' : (n.op?.reason ?? '')}</span>
          <span class="mark" role="gridcell"><Icon name={mark} size={13} />{t(`mark.${mark}`)}</span>
        </div>
      {/snippet}
    </VirtualList>
  </div>
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    background: var(--panel);
    border: 1px solid var(--accent);
  }
  header {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 29px;
    padding: 0 10px;
    border-bottom: 1px solid var(--line);
    background: var(--raised);
    white-space: nowrap;
  }
  strong {
    font-weight: 600;
  }
  .tag {
    padding: 0 6px;
    border: 1px dashed var(--field-line);
    border-radius: 3px;
    color: var(--dim);
  }
  .rows {
    display: flex;
    flex: 1;
    min-height: 0;
    outline-offset: -2px;
    user-select: none;
    -webkit-user-select: none;
  }
  .row {
    display: grid;
    grid-template-columns: 26px minmax(0, 1fr) minmax(0, auto) 92px;
    gap: 6px;
    align-items: center;
    height: var(--row);
    padding-right: 6px;
  }
  .cursor {
    background: var(--cursor);
    box-shadow: inset 0 0 0 1px var(--accent);
  }
  .box {
    display: grid;
    place-items: center;
    height: 100%;
  }
  .check {
    display: grid;
    place-items: center;
    width: 14px;
    height: 14px;
    border: 1px solid var(--field-line);
    border-radius: 2px;
  }
  .name {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
  }
  .label {
    flex-shrink: 1;
  }
  .twist {
    flex: none;
    width: 14px;
    color: var(--dim);
  }
  .why {
    max-width: 220px;
  }
  .mark {
    display: flex;
    align-items: center;
    gap: 5px;
    white-space: nowrap;
    color: var(--accent);
  }
  .mkdir .mark {
    color: var(--ok);
  }
  .conflict .mark {
    color: var(--warn);
  }
  .blocked .mark,
  .trash .mark {
    color: var(--bad);
  }
  .excluded .mark,
  .existing .mark,
  .existing .label,
  .excluded .label {
    color: var(--dim);
  }
  .excluded .label {
    text-decoration: line-through;
  }
</style>
