<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { app } from '$lib/state/app.svelte';
  import { backend } from '$lib/api';
  import type { BatchSummary } from '$lib/api/types';
  import { errText, formatDate } from '$lib/format';
  import { t } from '$lib/i18n.svelte';
  import Dialog from './Dialog.svelte';

  let { close }: { close: () => void } = $props();
  let batches = $state.raw<BatchSummary[] | null>(null);
  let problem = $state('');
  let body = $state<HTMLElement>();

  async function load() {
    try {
      batches = await backend.history(200);
    } catch (e) {
      problem = errText(e);
    }
  }
  onMount(load);

  async function undo(b: BatchSummary) {
    await app.undo(b);
    await load();
    await tick();
    // The button just used is disabled now and dropped the focus.
    if (!body?.contains(document.activeElement)) body?.closest('dialog')?.querySelector<HTMLElement>('[data-autofocus]')?.focus();
  }

  function keydown(e: KeyboardEvent) {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const buttons = [...(body?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? [])];
    if (!buttons.length) return;
    e.preventDefault();
    const i = buttons.indexOf(document.activeElement as HTMLButtonElement) + (e.key === 'ArrowDown' ? 1 : -1);
    buttons[Math.max(0, Math.min(buttons.length - 1, i))].focus();
  }
</script>

<Dialog title={t('history.title')} onclose={close} width={820} onkeydown={keydown}>
  <div class="wrap" bind:this={body}>
    {#if problem}<p class="bad" role="alert">{problem}</p>{/if}
    {#if batches && !batches.length}<p class="dim">{t('history.empty')}</p>{/if}
    {#if batches?.length}
      <table class="num">
        <thead>
          <tr>
            <th>{t('history.time')}</th><th>{t('history.origin')}</th><th>{t('history.command')}</th>
            <th>{t('history.counts')}</th><th>{t('history.state')}</th>
          </tr>
        </thead>
        <tbody>
          {#each batches as b (b.batchId)}
            <tr>
              <td>{formatDate(b.timestampMs)}</td>
              <td>{t(`origin.${b.origin}`)}</td>
              <td class="command">{b.command ?? '-'}</td>
              <td>
                {b.doneCount.toLocaleString()} / {b.opCount.toLocaleString()}
                {#if b.failedCount}<span class="bad">{t('history.failed', { n: b.failedCount })}</span>{/if}
              </td>
              <td>
                {#if b.undone}<span class="dim">{t('history.undone')}</span>{/if}
                <button class="btn" disabled={!b.undoable || b.undone} title={b.undoable || b.undone ? '' : t('history.fixed')} onclick={() => undo(b)}>
                  {t('undo.ok')}
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </div>
  {#snippet footer()}
    <button class="btn" data-autofocus onclick={close}>{t('btn.close')}</button>
  {/snippet}
</Dialog>

<style>
  .wrap {
    min-height: 160px;
  }
  p {
    margin: 0;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th {
    text-align: left;
    font-weight: 600;
    color: var(--dim);
    white-space: nowrap;
  }
  th,
  td {
    padding: 4px 10px 4px 0;
    border-bottom: 1px solid var(--line);
  }
  td {
    white-space: nowrap;
  }
  .command {
    width: 100%;
    white-space: normal;
  }
  td:last-child,
  th:last-child {
    text-align: right;
    padding-right: 0;
  }
  td .btn {
    margin-left: 8px;
    min-height: 24px;
    padding: 1px 10px;
  }
</style>
