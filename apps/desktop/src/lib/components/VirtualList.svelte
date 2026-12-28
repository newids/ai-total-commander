<script lang="ts" module>
  export const ROW = 23;
</script>

<script lang="ts">
  import { onMount, untrack, type Snippet } from 'svelte';

  interface Props {
    count: number;
    /** Kept in view whenever it changes. */
    cursor?: number;
    row: Snippet<[number]>;
    role?: string;
    initialTop?: number;
    onscrolled?: (top: number) => void;
    onpage?: (rows: number) => void;
  }
  let { count, cursor = -1, row, role = 'rowgroup', initialTop = 0, onscrolled, onpage }: Props = $props();

  const OVERSCAN = 8;
  let el: HTMLDivElement;
  let scrollTop = $state(untrack(() => initialTop));
  let height = $state(0);

  // Clamped, because the scroll event for a shrunken list arrives after the first render.
  const top = $derived(Math.min(scrollTop, Math.max(0, count * ROW - height)));
  const first = $derived(Math.max(0, Math.floor(top / ROW) - OVERSCAN));
  const last = $derived(Math.min(count, Math.ceil((top + height) / ROW) + OVERSCAN));
  const window = $derived(Array.from({ length: Math.max(0, last - first) }, (_, i) => first + i));

  function reveal(i: number) {
    if (i < 0 || !height) return;
    const y = i * ROW;
    if (y < el.scrollTop) el.scrollTop = y;
    else if (y + ROW > el.scrollTop + height) el.scrollTop = y + ROW - height;
    scrollTop = el.scrollTop;
  }

  $effect(() => onpage?.(Math.max(1, Math.floor(height / ROW) - 1)));
  $effect(() => {
    reveal(cursor);
  });
  onMount(() => {
    el.scrollTop = initialTop;
  });
</script>

<div
  class="scroll"
  bind:this={el}
  bind:clientHeight={height}
  onscroll={() => {
    scrollTop = el.scrollTop;
    onscrolled?.(scrollTop);
  }}
  tabindex="-1"
  {role}
>
  <div class="space" style:height="{count * ROW}px" role="presentation">
    <div class="rows" style:transform="translateY({first * ROW}px)" role="presentation">
      {#each window as i (i)}{@render row(i)}{/each}
    </div>
  </div>
</div>

<style>
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: hidden auto;
    scrollbar-gutter: stable;
    outline: none;
  }
  .space {
    overflow: hidden;
  }
</style>
