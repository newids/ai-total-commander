<script lang="ts">
  import { app, type DialogProps } from '$lib/state/app.svelte';
  import { errText, formatSize } from '$lib/format';
  import { t } from '$lib/i18n.svelte';
  import { untrack } from 'svelte';
  import Dialog from './Dialog.svelte';

  let { entry, close }: DialogProps['viewer'] & { close: () => void } = $props();
  const preview = untrack(() => app.readPreview(entry.path));
</script>

<Dialog
  title={entry.name}
  onclose={close}
  width={860}
  height="80vh"
  onkeydown={(e) => {
    if (e.key === 'F3') {
      e.preventDefault();
      close();
    }
  }}
>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div class="view" tabindex="0" data-autofocus role="document">
    {#await preview}
      <p class="dim">{t('view.loading')}</p>
    {:then p}
      {#if p.binary}<p class="dim">{t('view.binary')}</p>{:else}<pre>{p.text}</pre>{/if}
    {:catch e}
      <p class="bad" role="alert">{errText(e)}</p>
    {/await}
  </div>
  {#snippet footer()}
    <span class="dim num info">
      {formatSize(entry.size)}
      {#await preview then p}{#if p.truncated}{t('view.truncated', { size: formatSize(new Blob([p.text]).size) })}{/if}{:catch}{/await}
    </span>
    <button class="btn" onclick={close}>{t('btn.close')}</button>
  {/snippet}
</Dialog>

<style>
  .view {
    flex: 1;
    overflow: auto;
  }
  pre {
    margin: 0;
    font: 12.5px/1.55 var(--mono);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
  p {
    margin: 0;
  }
  .info {
    margin-right: auto;
  }
</style>
