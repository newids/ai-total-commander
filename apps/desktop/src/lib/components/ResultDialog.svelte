<script lang="ts">
  import type { DialogProps } from '$lib/state/app.svelte';
  import { resultText, t } from '$lib/i18n.svelte';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';
  import VirtualList, { ROW } from './VirtualList.svelte';

  let { result, names, close }: DialogProps['result'] & { close: () => void } = $props();
  const rows = $derived(result.results.filter((r) => r.status !== 'done').sort((a, b) => a.status.localeCompare(b.status)));
  const n = $derived({
    done: result.results.length - rows.length,
    skipped: rows.filter((r) => r.status === 'skipped').length,
    failed: rows.filter((r) => r.status === 'failed').length,
  });
</script>

<Dialog title={t('result.title')} onclose={close} width={640}>
  <p class="num">{t('result.summary', n)}</p>
  <div class="list" style:height="{Math.min(rows.length, 12) * ROW + 2}px" role="table" aria-label={t('result.title')}>
    <VirtualList count={rows.length}>
      {#snippet row(i)}
        {const r = $derived(rows[i])}
        <div class="row" role="row">
          <span class={['state', { bad: r.status === 'failed' }]} role="cell">
            <Icon name={r.status === 'failed' ? 'blocked' : 'excluded'} />{t(`result.${r.status}`)}
          </span>
          <span class="cut" role="cell" title={names.get(r.opId)}>{names.get(r.opId) ?? ''}</span>
          <span class="cut dim" role="cell" title={resultText(r.message)}>{resultText(r.message)}</span>
        </div>
      {/snippet}
    </VirtualList>
  </div>
  {#snippet footer()}
    <button class="btn primary" data-autofocus onclick={close}>{t('btn.close')}</button>
  {/snippet}
</Dialog>

<style>
  p {
    margin: 0 0 10px;
  }
  .list {
    display: flex;
    border: 1px solid var(--line);
    border-radius: 4px;
  }
  .row {
    display: grid;
    grid-template-columns: 84px 1fr 1.4fr;
    gap: 10px;
    height: var(--row);
    align-items: center;
    padding: 0 10px;
  }
  .state {
    display: flex;
    align-items: center;
    gap: 5px;
  }
</style>
