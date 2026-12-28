import { backend } from '../api';
import type { Entry, Listing } from '../api/types';
import { errText } from '../format';
import { quickFilter } from '../match';
import { basename, dirname, splitExt } from '../paths';

export type SortKey = 'name' | 'ext' | 'size' | 'date';

const collator = new Intl.Collator(['ko', 'en'], { numeric: true, sensitivity: 'base' });
const byName = (a: Entry, b: Entry) => collator.compare(a.name, b.name);

function sortEntries(entries: Entry[], key: SortKey, asc: boolean): Entry[] {
  const cmp: Record<SortKey, (a: Entry, b: Entry) => number> = {
    name: byName,
    ext: (a, b) => {
      const x = splitExt(a.name)[1].toLowerCase();
      const y = splitExt(b.name)[1].toLowerCase();
      return x < y ? -1 : x > y ? 1 : byName(a, b);
    },
    size: (a, b) => a.size - b.size || byName(a, b),
    date: (a, b) => (a.modifiedMs ?? 0) - (b.modifiedMs ?? 0) || byName(a, b),
  };
  const dirs = entries.filter((e) => e.isDir).sort(key === 'date' ? cmp.date : byName);
  const files = entries.filter((e) => !e.isDir).sort(cmp[key]);
  if (!asc) {
    files.reverse();
    if (key === 'name' || key === 'date') dirs.reverse();
  }
  return dirs.concat(files);
}

let nextId = 1;

export class Tab {
  readonly id = nextId++;
  path = $state('');
  listing = $state.raw<Listing | null>(null);
  loading = $state(false);
  error = $state<string | null>(null);
  sortKey = $state<SortKey>('name');
  sortAsc = $state(true);
  filter = $state('');
  /** Index into the visible rows, ".." included. */
  cursor = $state(0);
  scrollTop = 0;

  // A plain Map plus a version counter: a reactive map would allocate a signal per selected path.
  #selected = new Map<string, Entry>();
  #version = $state(0);
  #seq = 0;

  #sorted = $derived(this.listing ? sortEntries(this.listing.entries, this.sortKey, this.sortAsc) : []);
  visible = $derived.by(() => {
    if (!this.filter) return this.#sorted;
    const re = quickFilter(this.filter);
    return this.#sorted.filter((e) => re.test(e.name.normalize('NFC')));
  });
  hasUp = $derived(!this.filter && !!this.listing?.parent);
  count = $derived(this.visible.length + (this.hasUp ? 1 : 0));
  selection = $derived.by(() => {
    this.#version;
    let size = 0;
    for (const e of this.#selected.values()) size += e.size;
    return { count: this.#selected.size, size };
  });
  totals = $derived.by(() => {
    const all = this.listing?.entries ?? [];
    const dirs = all.reduce((n, e) => n + (e.isDir ? 1 : 0), 0);
    return { dirs, files: all.length - dirs };
  });

  constructor(path: string, sortKey: SortKey = 'name', sortAsc = true) {
    this.path = path;
    this.sortKey = sortKey;
    this.sortAsc = sortAsc;
  }

  /** null for the ".." row. */
  rowAt(i: number): Entry | null {
    return this.visible[this.hasUp ? i - 1 : i] ?? null;
  }
  get current(): Entry | null {
    return this.rowAt(this.cursor);
  }
  isSelected(path: string): boolean {
    this.#version;
    return this.#selected.has(path);
  }

  /** Selected entries in display order, or the entry under the cursor. Never "..". */
  targets(): Entry[] {
    if (this.#selected.size) return this.#sorted.filter((e) => this.#selected.has(e.path));
    return this.current ? [this.current] : [];
  }

  moveTo(i: number) {
    this.cursor = Math.max(0, Math.min(this.count - 1, i));
  }
  #cursorTo(name: string | null | undefined, fallback: number) {
    const i = name ? this.visible.findIndex((e) => e.name === name) : -1;
    this.moveTo(i < 0 ? fallback : i + (this.hasUp ? 1 : 0));
  }

  toggle(i = this.cursor) {
    const e = this.rowAt(i);
    if (!e) return;
    if (!this.#selected.delete(e.path)) this.#selected.set(e.path, e);
    this.#version++;
  }
  select(entries: Entry[], on = true) {
    for (const e of entries) on ? this.#selected.set(e.path, e) : this.#selected.delete(e.path);
    this.#version++;
  }
  selectRange(from: number, to: number) {
    const rows: Entry[] = [];
    for (let i = Math.min(from, to); i <= Math.max(from, to); i++) {
      const e = this.rowAt(i);
      if (e) rows.push(e);
    }
    this.select(rows);
  }
  invert() {
    for (const e of this.visible) if (!this.#selected.delete(e.path)) this.#selected.set(e.path, e);
    this.#version++;
  }
  clearSelection() {
    this.#selected.clear();
    this.#version++;
  }

  setFilter(v: string) {
    const name = this.current?.name;
    this.filter = v;
    if (v) this.cursor = 0;
    else this.#cursorTo(name, 0);
  }

  sortBy(key: SortKey) {
    const name = this.current?.name;
    if (this.sortKey === key) this.sortAsc = !this.sortAsc;
    else {
      this.sortKey = key;
      this.sortAsc = key === 'name' || key === 'ext';
    }
    this.#cursorTo(name, this.cursor);
  }

  /**
   * On failure the current listing stays and `error` is shown in the pane.
   * 'stale' means a newer load took over and this one changed nothing.
   */
  async load(path: string, focusName?: string): Promise<'ok' | 'failed' | 'stale'> {
    const seq = ++this.#seq;
    this.loading = true;
    try {
      const next = await backend.listDir(path);
      if (seq !== this.#seq) return 'stale';
      const same = this.listing?.path === next.path;
      const name = focusName ?? (same ? this.current?.name : undefined);
      this.error = null;
      this.listing = next;
      this.path = next.path;
      if (same) {
        const fresh = this.#selected.size ? next.entries.filter((e) => this.#selected.has(e.path)) : [];
        this.#selected = new Map(fresh.map((e) => [e.path, e]));
        this.#version++;
      } else {
        this.filter = '';
        this.clearSelection();
      }
      this.#cursorTo(name, same ? this.cursor : 0);
      return 'ok';
    } catch (e) {
      if (seq !== this.#seq) return 'stale';
      this.error = errText(e);
      return 'failed';
    } finally {
      if (seq === this.#seq) this.loading = false;
    }
  }

  /** Reloads; when the folder itself is gone, climbs to the nearest one that opens. */
  async refresh(focusName?: string) {
    let path: string | null = this.path;
    let outcome = await this.load(path, focusName);
    if (outcome !== 'failed') return;
    const error = this.error;
    while (outcome === 'failed' && (path = dirname(path))) outcome = await this.load(path);
    if (outcome !== 'stale') this.error = error;
  }

  async up() {
    if (!this.listing?.parent) return;
    await this.load(this.listing.parent, basename(this.listing.path));
  }
}

export interface Message {
  text: string;
  bad: boolean;
}

export type Side = 0 | 1;

export class Pane {
  tabs = $state.raw<Tab[]>([]);
  index = $state(0);
  message = $state.raw<Message | null>(null);
  tab = $derived(this.tabs[this.index]);

  constructor(tabs: Tab[], index = 0) {
    this.tabs = tabs;
    this.index = Math.min(index, tabs.length - 1);
  }
  activate(i: number) {
    this.index = i;
    void this.tab.refresh();
  }
  open() {
    const { path, sortKey, sortAsc } = this.tab;
    this.tabs = this.tabs.toSpliced(this.index + 1, 0, new Tab(path, sortKey, sortAsc));
    this.activate(this.index + 1);
  }
  close(i = this.index) {
    if (this.tabs.length === 1) return;
    const next = i < this.index || this.index === this.tabs.length - 1 ? this.index - 1 : this.index;
    const wasActive = i === this.index;
    this.tabs = this.tabs.toSpliced(i, 1);
    this.index = Math.max(0, next);
    if (wasActive) void this.tab.refresh();
  }
}
