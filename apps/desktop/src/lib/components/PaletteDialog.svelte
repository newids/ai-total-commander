<script lang="ts">
  import { label, run, searchCommands, type CommandId } from '$lib/commands';
  import { shortcut } from '$lib/keymap';
  import { t } from '$lib/i18n.svelte';
  import { tick } from 'svelte';
  import Picker from './Picker.svelte';

  let { close }: { close: () => void } = $props();
</script>

<Picker
  title={t('palette.title')}
  placeholder={t('palette.placeholder')}
  search={(q) => searchCommands(q).map((id) => ({ id, label: label(id), hint: shortcut(id) }))}
  onpick={async (id) => {
    close();
    await tick();
    void run(id as CommandId);
  }}
  onclose={close}
/>
