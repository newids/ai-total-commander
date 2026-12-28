<script lang="ts">
  import { onMount } from 'svelte';
  import { app, type DialogProps } from '$lib/state/app.svelte';
  import { backend } from '$lib/api';
  import type { Root } from '$lib/api/types';
  import { errText } from '$lib/format';
  import { t } from '$lib/i18n.svelte';
  import { fuzzy } from '$lib/match';
  import Picker from './Picker.svelte';

  let { side, close }: DialogProps['roots'] & { close: () => void } = $props();
  let roots = $state.raw<Root[]>([]);
  onMount(async () => {
    try {
      roots = await backend.roots();
    } catch (e) {
      app.say(errText(e), true, side);
      close();
    }
  });
</script>

<Picker
  title="{t(side === 0 ? 'side.left' : 'side.right')}: {t('pane.drives')}"
  {side}
  width={360}
  search={(q) =>
    roots.filter((r) => !q || fuzzy(q, `${r.label} ${r.path}`) !== null).map((r) => ({ id: r.path, label: r.label, hint: r.path }))}
  onpick={(path) => {
    close();
    void app.panes![side].tab.load(path);
  }}
  onclose={close}
/>
