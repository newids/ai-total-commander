<script lang="ts">
  import type { DialogProps } from '$lib/state/app.svelte';
  import { basename, commonParent, dirname } from '$lib/paths';
  import { isBlocked, issuesByOp, mainKind } from '$lib/plan';
  import { issueText, t } from '$lib/i18n.svelte';
  import { tick, untrack } from 'svelte';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';

  let { plan, report, secondOnly = false, close }: DialogProps['confirm'] & { close: (ok?: boolean) => void } = $props();
  const SHOWN = 6;

  let second = $state(untrack(() => secondOnly));
  let buttonRow = $state<HTMLElement>();

  const kind = $derived(mainKind(plan));
  const action = $derived(t(`kind.${kind}`));
  const blocked = $derived(isBlocked(report));
  const conflicts = $derived(issuesByOp(report.conflicts));
  const names = $derived(new Map(plan.operations.map((o) => [o.id, basename((o.source ?? o.target)!)])));
  const live = $derived(plan.operations.filter((o) => !conflicts.has(o.id)));
  const sources = $derived(plan.operations.flatMap((o) => (o.source ? [o.source] : [])));
  const targets = $derived(plan.operations.flatMap((o) => (o.target ? [o.target] : [])));
  const place = $derived(
    targets.length === 1 && kind === 'mkdir' ? dirname(targets[0]) : commonParent(targets.length ? targets : sources),
  );

  async function next() {
    if (report.risk === 'high' && !second) {
      second = true;
      await tick();
      // Cancel gets the focus, so a second Enter by habit does not approve.
      buttonRow?.querySelector<HTMLElement>('[data-cancel]')?.focus();
    } else close(true);
  }

  function keydown(e: KeyboardEvent) {
    // A held Enter must not run through both steps.
    if (e.repeat && e.key === 'Enter') e.preventDefault();
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      const buttons = [...(buttonRow?.querySelectorAll('button') ?? [])].filter((b) => !b.disabled);
      const i = buttons.indexOf(document.activeElement as HTMLButtonElement);
      buttons[(i + 1) % buttons.length]?.focus();
      e.preventDefault();
    }
  }
</script>

{#snippet list(items: { name: string; note?: string }[], total: number)}
  <ul>
    {#each items as x}
      <li><span class="cut" title={x.name}>{x.name}</span>{#if x.note}<span class="dim note">{x.note}</span>{/if}</li>
    {/each}
    {#if total > items.length}<li class="dim">{t('confirm.more', { n: total - items.length })}</li>{/if}
  </ul>
{/snippet}

<Dialog title={second ? t('confirm.highTitle') : action} onclose={() => close()} onkeydown={keydown}>
  {#if blocked}
    <p class="notice bad"><Icon name="blocked" />{t('confirm.blocked')}</p>
    {@render list(
      report.violations.slice(0, SHOWN).map((v) => ({ name: issueText(v), note: v.opId ? names.get(v.opId) : undefined })),
      report.violations.length,
    )}
  {:else}
    {#if second}
      <p class="big"><Icon name="conflict" size={18} />{t('confirm.high', { action, n: live.length })}</p>
      <p class="dim">{t('confirm.highNote')}</p>
    {/if}
    <dl>
      <dt>{action}</dt>
      <dd class="num">{t('confirm.count', { n: live.length })}</dd>
      <dt>{t(kind === 'trash' ? 'confirm.from' : 'confirm.to')}</dt>
      <dd class="path">{place}</dd>
    </dl>
    {#if live.length}
      {@render list(live.slice(0, SHOWN).map((o) => ({ name: names.get(o.id)! })), live.length)}
    {:else}
      <p>{t('confirm.nothing')}</p>
    {/if}
    {#if report.conflicts.length}
      <p class="notice warn"><Icon name="conflict" />{t('confirm.conflicts', { n: report.conflicts.length })}</p>
      {@render list(
        report.conflicts.slice(0, SHOWN).map((c) => ({ name: (c.opId && names.get(c.opId)) || '', note: issueText(c) })),
        report.conflicts.length,
      )}
    {/if}
    {#if kind === 'trash'}<p class="dim">{t('confirm.trashNote')}</p>{/if}
  {/if}
  {#snippet footer()}
    <div class="buttons" bind:this={buttonRow}>
      {#if !blocked && live.length}
        <button class="btn primary" data-autofocus={!second || undefined} onclick={next}>
          {second ? t('confirm.run', { action, n: live.length }) : report.risk === 'high' ? t('confirm.next') : action}
        </button>
      {/if}
      <button class="btn" data-cancel data-autofocus={second || blocked || !live.length || undefined} onclick={() => close()}>
        {t(blocked || !live.length ? 'btn.close' : 'btn.cancel')}
      </button>
    </div>
  {/snippet}
</Dialog>

<style>
  p {
    margin: 8px 0;
  }
  .big {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 0;
    font-size: 15px;
    font-weight: 600;
  }
  .notice {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .warn {
    color: var(--warn);
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 16px;
    margin: 0 0 8px;
  }
  dt {
    color: var(--dim);
  }
  dd {
    margin: 0;
  }
  .path {
    overflow-wrap: anywhere;
    user-select: text;
  }
  ul {
    margin: 0;
    padding: 6px 10px;
    list-style: none;
    border: 1px solid var(--line);
    border-radius: 4px;
  }
  li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    line-height: 21px;
  }
  .note {
    flex: none;
    max-width: 60%;
  }
  .buttons {
    display: flex;
    gap: 8px;
  }
</style>
