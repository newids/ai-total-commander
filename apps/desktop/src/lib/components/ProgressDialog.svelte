<script lang="ts">
  import { app } from '$lib/state/app.svelte';
  import { t } from '$lib/i18n.svelte';
  import Dialog from './Dialog.svelte';

  const p = $derived(app.progress);
</script>

<Dialog title={p?.label ?? t('progress.title')}>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div tabindex="0" data-autofocus role="status">
    <progress max={p?.total || undefined} value={p?.total ? p.done : undefined}></progress>
    {#if p?.total}<p class="num">{t('progress.of', { done: p.done, total: p.total })}</p>{/if}
    <p class="cut dim" title={p?.current}>{p?.current ?? ''}&nbsp;</p>
  </div>
</Dialog>

<style>
  div {
    outline: none;
  }
  progress {
    width: 100%;
    height: 10px;
    accent-color: var(--accent);
  }
  p {
    margin: 6px 0 0;
  }
</style>
