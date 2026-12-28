<script lang="ts">
  import { onMount } from 'svelte';
  import type { Entry } from '$lib/api/types';
  import { app } from '$lib/state/app.svelte';
  import { t } from '$lib/i18n.svelte';
  import { splitExt } from '$lib/paths';

  let { entry }: { entry: Entry } = $props();
  let el: HTMLInputElement;
  onMount(() => {
    el.value = entry.name;
    el.focus();
    el.setSelectionRange(0, splitExt(entry.name, entry.isDir)[0].length);
  });
  const cancel = () => {
    if (app.renaming?.entry !== entry) return;
    app.renaming = null;
    void app.focusMain();
  };
</script>

<input
  bind:this={el}
  aria-label={t('rename.label')}
  autocomplete="off"
  spellcheck="false"
  onblur={() => {
    if (app.renaming?.entry === entry) app.renaming = null;
  }}
  onkeydown={(e) => {
    if (e.isComposing) return;
    if (e.key === 'Enter') void app.commitRename(entry, el.value.trim());
    else if (e.key === 'Escape' || e.key === 'Tab') cancel();
    else return;
    e.preventDefault();
    e.stopPropagation();
  }}
/>

<style>
  input {
    flex: 1;
    min-width: 0;
    height: 20px;
    padding: 0 4px;
    border: 1px solid var(--accent);
    border-radius: 2px;
    background: var(--panel);
    color: var(--text);
    outline-offset: 0;
  }
</style>
