<script lang="ts">
  import { app } from '$lib/state/app.svelte';
  import type { PlanPreview } from '$lib/state/preview.svelte';
  import { issueText, t } from '$lib/i18n.svelte';
  import Icon from './Icon.svelte';

  let { plan }: { plan: PlanPreview } = $props();
  const s = $derived(plan.stats);
  const summary = $derived(
    [
      s.mkdir && t('plan.mkdir', { n: s.mkdir }),
      s.move && t('plan.move', { n: s.move }),
      s.copy && t('plan.copy', { n: s.copy }),
      s.rename && t('plan.rename', { n: s.rename }),
      s.trash ? t('plan.trash', { n: s.trash }) : t('plan.noTrash'),
      s.conflicts ? t('plan.conflicts', { n: s.conflicts }) : t('plan.noConflicts'),
      s.excluded && t('plan.excluded', { n: s.excluded }),
    ].filter(Boolean).join(', '),
  );
</script>

<section aria-label={t('plan.bar')}>
  <div class="line">
    <strong>{t('plan.bar')}</strong>
    <span class="tag">{t(`origin.${plan.plan.origin}`)}</span>
    <span class="num" role="status">{summary}</span>
    <span class={['risk', { high: plan.report.risk === 'high' }]}>
      {#if plan.report.risk === 'high'}<Icon name="conflict" />{/if}{t(`plan.risk.${plan.report.risk}`)}
    </span>
  </div>
  {#if plan.plan.command}<div class="cut dim" title={plan.plan.command}>{t('plan.command')}: {plan.plan.command}</div>{/if}
  {#if plan.violations.length}
    <div class="bad line" role="alert"><Icon name="blocked" />{t('confirm.blocked')}: {issueText(plan.violations[0])} ({plan.violations.length})</div>
  {/if}
  <div class="line">
    <button class="btn primary" disabled={!plan.canRun} onclick={() => app.runPreview()}>{t('btn.run')}</button>
    <button class="btn" onclick={() => app.cancelPreview()}>{t('btn.cancel')}</button>
    <button class="btn" onclick={() => { plan.view = plan.view === 'tree' ? 'list' : 'tree'; plan.moveTo(0); }}>
      {t(plan.view === 'tree' ? 'plan.asList' : 'plan.asTree')}
    </button>
    <button class="btn" aria-pressed={plan.showExisting} disabled={plan.view === 'list'} onclick={() => plan.toggleExisting()}>
      {#if plan.showExisting}<Icon name="check" size={12} />{/if}{t('plan.showExisting')}
    </button>
    <span class="dim keys">{t('plan.keys')}</span>
  </div>
</section>

<style>
  section {
    display: grid;
    gap: 6px;
    padding: 8px 12px;
    border: 1px solid var(--accent);
    background: var(--raised);
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .tag {
    padding: 0 6px;
    border: 1px solid var(--field-line);
    border-radius: 3px;
  }
  .risk {
    display: flex;
    align-items: center;
    gap: 5px;
    margin-left: auto;
    color: var(--dim);
  }
  .risk.high {
    color: var(--warn);
    font-weight: 600;
  }
  .btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-height: 26px;
  }
  .keys {
    margin-left: auto;
    white-space: pre;
  }
</style>
