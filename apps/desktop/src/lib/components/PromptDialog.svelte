<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import type { DialogProps } from '$lib/state/app.svelte';
  import { t } from '$lib/i18n.svelte';
  import Dialog from './Dialog.svelte';

  let { title, label, value = '', ok, context, submit, close }: DialogProps['prompt'] & { close: (ok?: boolean) => void } = $props();
  let text = $state(untrack(() => value));
  let problem = $state<string | null>(null);
  let input: HTMLInputElement;
  onMount(() => input.select());

  async function send() {
    if (!text.trim()) return;
    problem = await submit(text);
    if (problem) input.focus();
    else close(true);
  }
</script>

<Dialog {title} onclose={() => close()}>
  {#if context}<p class="dim">{context}</p>{/if}
  <label for="prompt-input">{label}</label>
  <input
    id="prompt-input"
    class="field"
    data-autofocus
    autocomplete="off"
    spellcheck="false"
    aria-invalid={!!problem}
    aria-describedby="prompt-problem"
    bind:this={input}
    bind:value={text}
    oninput={() => (problem = null)}
    onkeydown={(e) => {
      if (e.key === 'Enter' && !e.isComposing && !e.repeat) {
        e.preventDefault();
        void send();
      }
    }}
  />
  <p id="prompt-problem" class="bad" role="alert">{problem ?? ''}</p>
  {#snippet footer()}
    <button class="btn primary" disabled={!text.trim()} onclick={send}>{ok}</button>
    <button class="btn" onclick={() => close()}>{t('btn.cancel')}</button>
  {/snippet}
</Dialog>

<style>
  p {
    margin: 0 0 10px;
    overflow-wrap: anywhere;
  }
  label {
    margin-bottom: 4px;
  }
  #prompt-problem {
    min-height: 18px;
    margin: 6px 0 0;
  }
</style>
