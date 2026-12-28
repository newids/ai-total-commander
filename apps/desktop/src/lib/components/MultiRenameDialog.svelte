<script lang="ts">
  import { untrack } from 'svelte';
  import { app, type DialogProps } from '$lib/state/app.svelte';
  import { t, type Key } from '$lib/i18n.svelte';
  import { join } from '$lib/paths';
  import { op } from '$lib/plan';
  import { inOrder, planRenames, type CaseMode, type RenameRow } from '$lib/rename';
  import type { Entry } from '$lib/api/types';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';
  import VirtualList from './VirtualList.svelte';

  let { dir, items, siblings, side, close }: DialogProps['multiRename'] & { close: () => void } = $props();
  const cases: CaseMode[] = ['keep', 'lower', 'upper', 'title', 'extLower'];

  // Kept on the app so backing out of the preview finds the same settings.
  let spec = $state(untrack(() => ({ ...app.renameSpec })));

  const outcome = $derived.by((): { rows: RenameRow<Entry>[]; badRegex: boolean } => {
    try {
      const clean = { ...spec, start: spec.start || 0, step: spec.step || 0, digits: Math.min(20, spec.digits || 1) };
      return { rows: planRenames(items, clean, siblings), badRegex: false };
    } catch {
      return { rows: items.map((item) => ({ item, to: item.name, problem: null })), badRegex: true };
    }
  });
  const rows = $derived(outcome.rows);
  const changed = $derived(rows.filter((r) => !r.problem && r.to !== r.item.name));
  const bad = $derived(rows.filter((r) => r.problem).length);

  function next() {
    if (!changed.length || bad) return;
    const ops = inOrder(changed).map((r) => op('rename', r.item.path, join(dir, r.to)));
    app.renameSpec = { ...spec };
    close();
    void app.previewRenames({ dir, items, siblings, side }, ops);
  }
</script>

<Dialog
  title={t('mr.title')}
  onclose={() => close()}
  width={900}
  height="82vh"
  onkeydown={(e) => {
    if (e.key === 'Enter' && !e.repeat && e.target instanceof HTMLInputElement) {
      e.preventDefault();
      next();
    }
  }}
>
  <div class="form">
    <label>{t('mr.nameMask')}<input class="field" data-autofocus spellcheck="false" autocomplete="off" bind:value={spec.nameMask} /></label>
    <label>{t('mr.extMask')}<input class="field" spellcheck="false" autocomplete="off" bind:value={spec.extMask} /></label>
    <label>{t('mr.start')}<input class="field num" type="number" bind:value={spec.start} /></label>
    <label>{t('mr.step')}<input class="field num" type="number" bind:value={spec.step} /></label>
    <label>{t('mr.digits')}<input class="field num" type="number" min="1" max="20" bind:value={spec.digits} /></label>
    <label>{t('mr.search')}<input class="field" spellcheck="false" autocomplete="off" aria-invalid={outcome.badRegex} bind:value={spec.search} /></label>
    <label>{t('mr.replace')}<input class="field" spellcheck="false" autocomplete="off" bind:value={spec.replace} /></label>
    <label class="wide">
      {t('mr.case')}
      <select class="field" bind:value={spec.caseMode}>
        {#each cases as c}<option value={c}>{t(`mr.case.${c}` as Key)}</option>{/each}
      </select>
    </label>
  </div>
  <div class="checks">
    <label><input type="checkbox" bind:checked={spec.regex} />{t('mr.regex')}</label>
    <label><input type="checkbox" bind:checked={spec.caseSensitive} />{t('mr.caseSensitive')}</label>
    <label><input type="checkbox" bind:checked={spec.includeExt} />{t('mr.includeExt')}</label>
    <span class="dim hint">{t('mr.hint')}</span>
  </div>

  <div class="table" role="table" aria-label={t('mr.title')} aria-rowcount={rows.length + 1}>
    <div class="row head" role="row">
      <span role="columnheader">{t('mr.before')}</span><span role="columnheader">{t('mr.after')}</span><span role="columnheader">{t('mr.state')}</span>
    </div>
    <VirtualList count={rows.length}>
      {#snippet row(i)}
        {const r = $derived(rows[i])}
        {const same = $derived(r.to === r.item.name)}
        <div class={['row', { problem: r.problem }]} role="row" aria-rowindex={i + 2}>
          <span class="cut" role="cell" title={r.item.name}>{r.item.name}</span>
          <span class={['cut', { dim: same }]} role="cell" title={r.to}>{r.to}</span>
          <span class={['state', { dim: same && !r.problem }]} role="cell">
            {#if r.problem}<Icon name="conflict" />{t(`issue.${r.problem}`)}
            {:else if same}{t('mr.same')}
            {:else}<Icon name="rename" />{t('mr.changed')}{/if}
          </span>
        </div>
      {/snippet}
    </VirtualList>
  </div>
  {#snippet footer()}
    <span class={['info', 'num', { bad: bad || outcome.badRegex }]} role="status">
      {outcome.badRegex ? t('mr.badRegex') : t('mr.summary', { n: rows.length, changed: changed.length, bad })}
    </span>
    <button class="btn primary" disabled={!changed.length || bad > 0} onclick={next}>{t('mr.next')}</button>
    <button class="btn" onclick={() => close()}>{t('btn.cancel')}</button>
  {/snippet}
</Dialog>

<style>
  .form {
    display: grid;
    grid-template-columns: 2fr 1.4fr repeat(3, 72px);
    gap: 10px 12px;
  }
  .form label {
    display: grid;
    gap: 3px;
    color: var(--dim);
  }
  .form .field {
    color: var(--text);
  }
  .wide {
    grid-column: span 3;
  }
  .checks {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 18px;
    margin: 10px 0;
  }
  .checks label {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .checks input {
    accent-color: var(--accent);
    margin: 0;
  }
  .hint {
    margin-left: auto;
  }
  .table {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 160px;
    border: 1px solid var(--line);
    border-radius: 4px;
  }
  .row {
    display: grid;
    grid-template-columns: 1fr 1fr 210px;
    gap: 12px;
    align-items: center;
    height: var(--row);
    padding: 0 10px;
  }
  .head {
    flex: none;
    overflow: hidden;
    scrollbar-gutter: stable;
    border-bottom: 1px solid var(--line);
    background: var(--raised);
    color: var(--dim);
  }
  .problem {
    color: var(--bad);
  }
  .state {
    display: flex;
    align-items: center;
    gap: 5px;
    white-space: nowrap;
  }
  .info {
    margin-right: auto;
  }
</style>
