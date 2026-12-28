<script lang="ts">
  import { app } from '$lib/state/app.svelte';
  import { label, run, searchCommands, type CommandId } from '$lib/commands';
  import { t } from '$lib/i18n.svelte';

  const keys: [string, CommandId][] = [
    ['F3', 'file.view'], ['F5', 'file.copy'], ['F6', 'file.move'], ['F7', 'file.mkdir'], ['F8', 'file.trash'],
  ];
  let text = $state('');

  async function submit() {
    const q = text.trim();
    if (!q) return;
    const cd = /^cd(?:\s+(.*))?$/i.exec(q);
    // Later an AI request goes through here. Nothing shows the match before it runs, so no loose matches.
    const id = cd ? null : searchCommands(q, true)[0];
    if (!cd && !id) return app.say(t('cmdline.unknown', { q }), true);
    text = '';
    await app.focusMain();
    if (cd) {
      if (app.preview) app.say(t('plan.busy'));
      else if (!app.busy) await app.cd(cd[1] ?? '');
    } else await run(id!);
  }
</script>

<div class="line">
  <label for="cmdline" class="cut dim">{app.tab.path}&gt;</label>
  <input
    id="cmdline"
    aria-label={t('cmdline.label')}
    placeholder={t('cmdline.placeholder')}
    autocomplete="off"
    spellcheck="false"
    bind:value={text}
    onkeydown={(e) => {
      if (e.isComposing) return;
      if (e.key === 'Enter') void submit();
      else if (e.key === 'Escape') {
        text = '';
        void app.focusMain();
      } else return;
      e.preventDefault();
      e.stopPropagation();
    }}
  />
</div>
<div class="keys" role="toolbar" aria-label="F1-F8">
  {#each keys as [key, id]}
    <button tabindex="-1" onclick={() => { void app.focusMain(); void run(id); }}><kbd>{key}</kbd>{label(id)}</button>
  {/each}
</div>

<style>
  .line {
    display: flex;
    align-items: center;
    height: 28px;
    padding: 0 4px 0 8px;
    border: 1px solid var(--line);
    background: var(--panel);
  }
  .line:focus-within {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent);
  }
  label {
    max-width: 40%;
    direction: ltr;
  }
  input {
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0 8px;
    border: 0;
    outline: 0;
    background: none;
  }
  input::placeholder {
    color: var(--dim);
    opacity: 1;
  }
  .keys {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: 1fr;
    gap: 4px;
  }
  .keys button {
    height: 26px;
    border: 1px solid var(--line);
    border-radius: 3px;
    background: var(--raised);
  }
  .keys button:hover {
    border-color: var(--accent);
  }
  kbd {
    margin-right: 6px;
    font: inherit;
    font-weight: 600;
    color: var(--accent);
  }
</style>
