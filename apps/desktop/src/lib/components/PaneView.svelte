<script lang="ts">
  import { app } from '$lib/state/app.svelte';
  import type { Side } from '$lib/state/tab.svelte';
  import { formatSize } from '$lib/format';
  import { t } from '$lib/i18n.svelte';
  import { basename, resolvePath } from '$lib/paths';
  import FileList from './FileList.svelte';
  import Icon from './Icon.svelte';
  import PlanRows from './PlanRows.svelte';

  let { side }: { side: Side } = $props();
  const pane = $derived(app.panes![side]);
  const tab = $derived(pane.tab);
  const active = $derived(app.active === side);
  let path = $state<HTMLInputElement>();

  function pathKey(e: KeyboardEvent & { currentTarget: HTMLInputElement }) {
    if (e.isComposing) return;
    if (e.key === 'Enter') void go(e.currentTarget.value);
    else if (e.key === 'Escape') leave();
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
  async function go(value: string) {
    app.active = side;
    await tab.load(resolvePath(tab.path, value || tab.path, app.home));
    leave();
  }
  function leave() {
    if (path) path.value = tab.path;
    app.activate(side);
  }
</script>

{#if app.preview?.side === side}
  <PlanRows plan={app.preview} />
{:else}
  <section class={{ active }} aria-label={t(side === 0 ? 'side.left' : 'side.right')}>
    <div class="tabs">
      <div class="strip" role="tablist" aria-label={t('pane.tabs')}>
        {#each pane.tabs as x, i (x.id)}
          <div class={['tab', { on: i === pane.index }]} role="presentation">
            <button
              role="tab"
              tabindex="-1"
              aria-selected={i === pane.index}
              title={x.path}
              onclick={() => { app.activate(side); if (i !== pane.index && !app.preview) pane.activate(i); }}
              onauxclick={(e) => { if (e.button === 1 && !app.preview) pane.close(i); }}
            >
              <span class="cut">{basename(x.path)}</span>
            </button>
            {#if pane.tabs.length > 1}
              <button class="icon-btn x" tabindex="-1" aria-label={t('pane.closeTab')} disabled={!!app.preview} onclick={() => { pane.close(i); app.activate(side); }}>
                <Icon name="close" size={10} />
              </button>
            {/if}
          </div>
        {/each}
      </div>
      <button class="icon-btn" tabindex="-1" aria-label={t('pane.newTab')} title={t('pane.newTab')} disabled={!!app.preview} onclick={() => { pane.open(); app.activate(side); }}>
        <Icon name="plus" size={12} />
      </button>
    </div>

    <div class="path">
      <button class="icon-btn" tabindex="-1" aria-label={t('pane.drives')} title="{t('pane.drives')} (Alt+F{side + 1})" disabled={!!app.preview} onclick={() => app.dialog('roots', { side })}>
        <Icon name="drive" />
      </button>
      <input
        id="path-{side}"
        bind:this={path}
        value={tab.path}
        readonly={!!app.preview}
        aria-label="{t(side === 0 ? 'side.left' : 'side.right')} {t('pane.path')}"
        autocomplete="off"
        spellcheck="false"
        onfocus={(e) => e.currentTarget.select()}
        onblur={(e) => (e.currentTarget.value = tab.path)}
        onkeydown={pathKey}
      />
    </div>

    {#if tab.error}
      <div class="error" role="alert">
        <Icon name="conflict" />
        <span class="text"><strong>{t('pane.listError')}</strong> {tab.error}</span>
        <button class="btn" onclick={() => { app.activate(side); void tab.refresh(); }}>{t('pane.retry')}</button>
        <button class="btn" onclick={() => { tab.error = null; app.activate(side); }}>{t('pane.dismiss')}</button>
      </div>
    {/if}

    <FileList {tab} {side} />

    <footer class="num">
      <span class="cut">
        {#if tab.selection.count}<strong>{t('status.selected', { n: tab.selection.count, size: formatSize(tab.selection.size) })}</strong>
        {:else if tab.filter}{t('status.shown', { n: tab.visible.length, total: tab.totals.dirs + tab.totals.files })}
        {:else}{t('status.total', { d: tab.totals.dirs, f: tab.totals.files })}{/if}
      </span>
      <span class={['cut', 'msg', { bad: pane.message?.bad }]} role="status" title={pane.message?.text}>
        {pane.message?.text ?? (tab.loading ? t('list.loading') : '')}
      </span>
    </footer>
  </section>
{/if}

<style>
  section {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    background: var(--panel);
    border: 1px solid var(--line);
  }
  section.active {
    border-color: var(--accent);
  }
  .tabs {
    display: flex;
    align-items: center;
    height: 26px;
    background: var(--bg);
  }
  .strip {
    display: flex;
    min-width: 0;
    height: 100%;
  }
  .tab {
    display: flex;
    align-items: center;
    min-width: 0;
    max-width: 190px;
    border-right: 1px solid var(--line);
    color: var(--dim);
  }
  .tab button[role='tab'] {
    min-width: 0;
    height: 100%;
    padding: 0 10px;
    border: 0;
    background: none;
    display: flex;
    align-items: center;
  }
  .tab.on {
    background: var(--panel);
    color: var(--text);
  }
  .active .tab.on {
    box-shadow: inset 0 2px 0 var(--accent);
    font-weight: 600;
  }
  .x {
    width: 18px;
    height: 18px;
    margin-right: 4px;
  }
  .path {
    display: flex;
    align-items: center;
    height: 28px;
    padding: 0 2px;
    border-bottom: 1px solid var(--line);
  }
  .active .path {
    background: var(--cursor);
  }
  .path input {
    flex: 1;
    min-width: 0;
    height: 24px;
    padding: 0 6px;
    border: 0;
    border-radius: 3px;
    background: none;
  }
  .path input:focus {
    background: var(--panel);
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }
  .error {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--line);
    color: var(--bad);
  }
  .error .text {
    flex: 1;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .error .btn {
    min-height: 24px;
    padding: 1px 10px;
    color: var(--text);
  }
  footer {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    height: 24px;
    align-items: center;
    padding: 0 8px;
    border-top: 1px solid var(--line);
    background: var(--raised);
  }
  footer > :first-child {
    flex: none;
  }
  .msg:not(.bad) {
    color: var(--dim);
  }
</style>
