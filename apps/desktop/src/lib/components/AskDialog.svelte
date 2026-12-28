<script lang="ts">
  import type { DialogProps } from '$lib/state/app.svelte';
  import { t } from '$lib/i18n.svelte';
  import Dialog from './Dialog.svelte';

  let { title, body, ok, close }: DialogProps['ask'] & { close: (ok?: boolean) => void } = $props();
</script>

<Dialog {title} onclose={() => close()}>
  <p>{body}</p>
  {#snippet footer()}
    <button class="btn primary" data-autofocus onclick={() => close(true)}>{ok}</button>
    <button class="btn" onclick={() => close()}>{t('btn.cancel')}</button>
  {/snippet}
</Dialog>

<style>
  p {
    margin: 0;
    white-space: pre-line;
  }
</style>
