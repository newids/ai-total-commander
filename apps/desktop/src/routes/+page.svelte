<script lang="ts">
  import '../app.css';
  import { onMount, type Component } from 'svelte';
  import { app, type DialogType } from '$lib/state/app.svelte';
  import { command, run } from '$lib/commands';
  import { byChord, chordOf, isBrowserShortcut } from '$lib/keymap';
  import { i18n } from '$lib/i18n.svelte';
  import PaneView from '$lib/components/PaneView.svelte';
  import PlanBar from '$lib/components/PlanBar.svelte';
  import BottomBar from '$lib/components/BottomBar.svelte';
  import ConfirmDialog from '$lib/components/ConfirmDialog.svelte';
  import AskDialog from '$lib/components/AskDialog.svelte';
  import PromptDialog from '$lib/components/PromptDialog.svelte';
  import RootsDialog from '$lib/components/RootsDialog.svelte';
  import PaletteDialog from '$lib/components/PaletteDialog.svelte';
  import ViewerDialog from '$lib/components/ViewerDialog.svelte';
  import HistoryDialog from '$lib/components/HistoryDialog.svelte';
  import MultiRenameDialog from '$lib/components/MultiRenameDialog.svelte';
  import ResultDialog from '$lib/components/ResultDialog.svelte';
  import ProgressDialog from '$lib/components/ProgressDialog.svelte';

  const dialogs: Record<DialogType, Component<any>> = {
    confirm: ConfirmDialog, ask: AskDialog, prompt: PromptDialog, roots: RootsDialog, palette: PaletteDialog,
    viewer: ViewerDialog, history: HistoryDialog, multiRename: MultiRenameDialog, result: ResultDialog, progress: ProgressDialog,
  };

  const osDark = matchMedia('(prefers-color-scheme: dark)');
  let systemDark = $state(osDark.matches);
  onMount(() => {
    void app.start();
    const follow = () => (systemDark = osDark.matches);
    osDark.addEventListener('change', follow);
    return () => osDark.removeEventListener('change', follow);
  });

  $effect(() => {
    const dark = app.theme === 'dark' || (app.theme === 'system' && systemDark);
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  });
  $effect(() => {
    document.documentElement.lang = i18n.lang;
  });
  $effect(() => {
    if (app.panes) app.save(app.snapshot());
  });

  function keydown(e: KeyboardEvent) {
    // 229 is what a key swallowed by an input method reports.
    if (e.isComposing || e.keyCode === 229) return;
    // Already handled, e.g. the F3 that just closed the viewer must not open it again.
    if (e.defaultPrevented) return;
    const chord = chordOf(e);
    if (isBrowserShortcut(chord)) e.preventDefault();
    if (!app.panes || app.dialogs.length) return;

    const id = byChord.get(chord);
    if (!id) return;
    const target = e.target as HTMLElement;
    const inList = target === document.body || target.dataset.list !== undefined;
    const typing = target instanceof HTMLInputElement && !inList;
    // Other fields and buttons keep their own editing keys, "Delete" included.
    if (!inList && (command(id).list || (typing && chord === 'Delete'))) return;
    // While filtering, Space and Backspace edit the filter text.
    if (inList && app.tab.filter && (chord === 'Space' || chord === 'Backspace')) return;
    e.preventDefault();
    if (e.repeat && !/^(cursor|select)\./.test(id)) return;
    void run(id);
  }
</script>

<svelte:window onkeydown={keydown} oncontextmenu={(e) => { if (!(e.target instanceof HTMLInputElement)) e.preventDefault(); }} />

{#if app.panes}
  <main>
    <div class="panes">
      <PaneView side={0} />
      <PaneView side={1} />
    </div>
    {#if app.preview}<PlanBar plan={app.preview} />{/if}
    <BottomBar />
  </main>
  {#each app.dialogs as d (d.id)}
    {const View = $derived(dialogs[d.type])}
    <View {...d.props} close={d.resolve} />
  {/each}
{/if}

<style>
  main {
    display: flex;
    flex-direction: column;
    gap: 4px;
    height: 100vh;
    padding: 4px;
  }
  .panes {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 4px;
    flex: 1;
    min-height: 0;
  }
  .panes > :global(section) {
    min-height: 0;
  }
</style>
