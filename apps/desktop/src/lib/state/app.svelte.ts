import { tick } from 'svelte';
import { backend } from '../api';
import type { BatchResult, BatchSummary, Entry, OpKind, Operation, Plan, PlanReport, Progress } from '../api/types';
import { errText, formatDate } from '../format';
import { i18n, issueText, t, type Lang } from '../i18n.svelte';
import { globs } from '../match';
import { basename, dirname, join, resolvePath } from '../paths';
import { demoAiPlan, isBlocked, makePlan, op } from '../plan';
import { defaultSpec, type RenameSpec } from '../rename';
import { PlanPreview } from './preview.svelte';
import { Pane, Tab, type Side, type SortKey } from './tab.svelte';

export type Theme = 'system' | 'light' | 'dark';

/** Props of each dialog and, via `close(result)`, what it answers. */
export interface DialogProps {
  confirm: { plan: Plan; report: PlanReport; secondOnly?: boolean };
  ask: { title: string; body: string; ok: string };
  prompt: { title: string; label: string; value?: string; ok: string; context?: string; submit: (v: string) => Promise<string | null> };
  roots: { side: Side };
  palette: Record<string, never>;
  viewer: { entry: Entry };
  history: Record<string, never>;
  multiRename: { dir: string; items: Entry[]; siblings: string[]; side: Side };
  result: { result: BatchResult; names: Map<string, string> };
  progress: Record<string, never>;
}
export type DialogType = keyof DialogProps;
export interface OpenDialog {
  id: number;
  type: DialogType;
  props: DialogProps[DialogType];
  resolve: (result?: unknown) => void;
}

/** Above this many items F5/F6 show the two-pane preview instead of the compact confirmation. */
const PREVIEW_FROM = 10;
const PREVIEW_BYTES = 256 * 1024;
const STORE = 'commander-ai.v1';

interface Saved {
  lang: Lang;
  theme: Theme;
  widths: App['widths'];
  active: Side;
  panes: { index: number; tabs: { path: string; sortKey: SortKey; sortAsc: boolean }[] }[];
}

class App {
  panes = $state.raw<[Pane, Pane] | null>(null);
  active = $state<Side>(0);
  home = '';
  theme = $state<Theme>('system');
  widths = $state({ ext: 62, size: 76, date: 122 });
  dialogs = $state.raw<OpenDialog[]>([]);
  preview = $state.raw<PlanPreview | null>(null);
  progress = $state.raw<{ label: string; done: number; total: number; current: string | null } | null>(null);
  busy = $state(false);
  renaming = $state.raw<{ side: Side; entry: Entry } | null>(null);
  renameSpec: RenameSpec = defaultSpec();

  get pane() {
    return this.panes![this.active];
  }
  get tab() {
    return this.pane.tab;
  }
  get other(): Side {
    return this.active === 0 ? 1 : 0;
  }

  // ---- start-up and persistence ----

  async start() {
    let saved: Partial<Saved> = {};
    try {
      saved = JSON.parse(localStorage.getItem(STORE) ?? '{}');
    } catch {
      // Unreadable settings: start with defaults.
    }
    if (saved.lang === 'en') i18n.lang = 'en';
    if (saved.theme) this.theme = saved.theme;
    if (saved.widths) this.widths = { ...this.widths, ...saved.widths };
    if (saved.active === 1) this.active = 1;
    let homeError: string | null = null;
    try {
      this.home = await backend.homeDir();
    } catch (e) {
      homeError = errText(e);
    }
    const make = (side: Side) => {
      const p = saved.panes?.[side];
      const tabs = p?.tabs?.length ? p.tabs.map((x) => new Tab(x.path, x.sortKey, x.sortAsc)) : [new Tab(this.home)];
      return new Pane(tabs, p?.index ?? 0);
    };
    this.panes = [make(0), make(1)];
    this.focusMain();
    await Promise.all(this.panes.map(async ({ tab }) => {
      if (homeError) tab.error = homeError;
      await tab.refresh();
      if (!tab.listing && this.home) await tab.load(this.home);
    }));
  }

  snapshot(): string {
    const saved: Saved = {
      lang: i18n.lang, theme: this.theme, widths: { ...this.widths }, active: this.active,
      panes: this.panes!.map((p) => ({ index: p.index, tabs: p.tabs.map(({ path, sortKey, sortAsc }) => ({ path, sortKey, sortAsc })) })),
    };
    return JSON.stringify(saved);
  }
  save(json: string) {
    try {
      localStorage.setItem(STORE, json);
    } catch {
      // Storage full or disabled: the session still works.
    }
  }

  // ---- focus, dialogs, messages ----

  /** Puts keyboard focus back on the file list, or on the plan while one is being previewed. */
  async focusMain() {
    await tick();
    if (this.dialogs.length) return;
    document.getElementById(this.preview ? 'plan-rows' : `list-input-${this.active}`)?.focus();
  }
  activate(side: Side) {
    if (this.preview?.side === side) return;
    this.active = side;
    void this.focusMain();
  }

  dialog<T = boolean, K extends DialogType = DialogType>(type: K, props: DialogProps[K]): Promise<T | undefined> {
    return new Promise((done) => {
      const id = Math.random();
      const resolve = (result?: unknown) => {
        if (!this.dialogs.some((d) => d.id === id)) return;
        this.dialogs = this.dialogs.filter((d) => d.id !== id);
        done(result as T | undefined);
      };
      this.dialogs = [...this.dialogs, { id, type, props, resolve }];
    });
  }

  say(text: string, bad = false, side: Side = this.active) {
    this.panes![side].message = { text, bad };
  }

  // ---- plans ----

  /** Validates, then shows the preview or the compact confirmation, then runs. */
  async submit(plan: Plan, how: { preview?: boolean; side?: Side; onCancel?: () => void } = {}) {
    if (!plan.operations.length) return this.say(t('msg.nothing'));
    let report: PlanReport;
    try {
      report = await backend.validatePlan(plan);
    } catch (e) {
      return this.say(errText(e), true);
    }
    if (how.preview) {
      const side = how.side ?? this.other;
      if (side === this.active) this.active = this.other;
      this.preview = new PlanPreview(plan, report, side, how.onCancel);
      return this.focusMain();
    }
    if (await this.dialog('confirm', { plan, report })) await this.execute(plan);
  }

  /** For names typed by the person (F2, F7): Enter is the approval, so only problems interrupt. Returns the problem. */
  async submitTyped(plan: Plan, focusName: string): Promise<string | null> {
    try {
      const report = await backend.validatePlan(plan);
      const issue = report.violations[0] ?? report.conflicts[0];
      if (issue) return issueText(issue);
      if (report.risk === 'high') {
        if (await this.dialog('confirm', { plan, report })) void this.execute(plan, focusName);
      } else void this.execute(plan, focusName);
      return null;
    } catch (e) {
      return errText(e);
    }
  }

  cancelPreview() {
    const p = this.preview;
    this.preview = null;
    void this.focusMain();
    p?.onCancel?.();
  }

  async runPreview() {
    const p = this.preview;
    if (!p || !p.canRun || this.busy) return;
    const plan = { ...p.plan, operations: p.included };
    try {
      const report = await backend.validatePlan(plan);
      // Anything the person has not been shown yet goes back to the preview first.
      if (isBlocked(report) || report.conflicts.some((c) => !p.knows(c))) {
        p.report = report;
        return;
      }
      if (report.risk === 'high' && !(await this.dialog('confirm', { plan, report, secondOnly: true }))) return;
    } catch (e) {
      return this.say(errText(e), true);
    }
    // A second Enter could have landed while validating.
    if (this.preview !== p || this.busy) return;
    this.preview = null;
    void this.focusMain();
    await this.execute(plan);
  }

  async execute(plan: Plan, focusName?: string) {
    const names = new Map(plan.operations.map((o) => [o.id, basename((o.source ?? o.target)!)]));
    const result = await this.#busy(t('progress.title'), plan.operations.length, (report) => backend.executePlan(plan, report));
    if (result) this.tab.clearSelection();
    await this.#refreshAll(focusName);
    if (result) await this.#report(result, names);
  }

  async undo(b: BatchSummary) {
    const body = t('undo.body', { time: formatDate(b.timestampMs), n: b.doneCount });
    if (!(await this.dialog('ask', { title: t('undo.title'), body: b.command ? `${b.command}\n${body}` : body, ok: t('undo.ok') }))) return;
    const result = await this.#busy(t('progress.undo'), 0, () => backend.undo(b.batchId));
    await this.#refreshAll();
    if (result) await this.#report(result, new Map(), `${t('undo.done')}: `);
  }

  async undoLast() {
    try {
      const last = (await backend.history(100)).find((b) => !b.undone);
      if (!last) return this.say(t('undo.none'));
      if (!last.undoable) return this.say(t('undo.impossible'), true);
      await this.undo(last);
    } catch (e) {
      this.say(errText(e), true);
    }
  }

  async #busy<T>(label: string, total: number, run: (report: (p: Progress) => void) => Promise<T>): Promise<T | null> {
    this.busy = true;
    this.progress = { label, done: 0, total, current: null };
    // Short jobs finish without a dialog flashing up.
    let dialog: OpenDialog | undefined;
    const timer = setTimeout(() => {
      void this.dialog('progress', {});
      dialog = this.dialogs.at(-1);
    }, 250);
    let last = 0;
    try {
      return await run((p) => {
        const now = performance.now();
        if (now - last < 50 && p.done < p.total) return;
        last = now;
        this.progress = { label, done: p.done, total: p.total, current: p.current };
      });
    } catch (e) {
      this.say(errText(e), true);
      return null;
    } finally {
      clearTimeout(timer);
      dialog?.resolve();
      this.busy = false;
      this.progress = null;
    }
  }

  async #refreshAll(focusName?: string) {
    await Promise.all(this.panes!.map((p, i) => p.tab.refresh(i === this.active ? focusName : undefined)));
  }

  async #report(result: BatchResult, names: Map<string, string>, prefix = '') {
    const n = { done: 0, skipped: 0, failed: 0 };
    for (const r of result.results) n[r.status]++;
    const hint = result.undoable ? t('result.undoHint') : prefix ? '' : t('msg.notUndoable');
    this.say(`${prefix}${t('result.summary', n)}${hint ? ` (${hint})` : ''}`, n.failed > 0);
    if (n.skipped + n.failed) await this.dialog('result', { result, names });
  }

  // ---- file operations ----

  /** Stored as the plan's command, so the history can say what a keyboard operation did. */
  #describe(kind: OpKind, names: string[], to?: string) {
    const more = names.length > 1 ? ` ${t('confirm.more', { n: names.length - 1 })}` : '';
    return `${t(`kind.${kind}`)}: ${names[0] ?? ''}${more}${to ? ` → ${to}` : ''}`;
  }

  transfer(kind: 'copy' | 'move') {
    const dest = this.panes![this.other].tab;
    const items = this.tab.targets();
    // The other pane shows an error banner over its last good listing; that listing is the destination.
    if (!items.length || !dest.listing) return this.say(t('msg.nothing'));
    const dir = dest.listing.path;
    const plan = makePlan(items.map((e) => op(kind, e.path, join(dir, e.name))), this.#describe(kind, items.map((e) => e.name), dir));
    return this.submit(plan, { preview: items.length >= PREVIEW_FROM });
  }

  trash() {
    const items = this.tab.targets();
    return this.submit(makePlan(items.map((e) => op('trash', e.path, null)), this.#describe('trash', items.map((e) => e.name))));
  }

  startRename() {
    const entry = this.tab.current;
    if (entry) this.renaming = { side: this.active, entry };
    else this.say(t('msg.nothing'));
  }
  async commitRename(entry: Entry, name: string) {
    this.renaming = null;
    void this.focusMain();
    if (name === entry.name || !name) return;
    const target = join(dirname(entry.path)!, name);
    const problem = await this.submitTyped(makePlan([op('rename', entry.path, target)], this.#describe('rename', [entry.name], name)), name);
    if (problem) this.say(`${name}: ${problem}`, true);
  }

  mkdir() {
    const dir = this.tab.path;
    return this.dialog('prompt', {
      title: t('mkdir.title'), label: t('mkdir.label'), ok: t('mkdir.ok'), context: dir,
      submit: (name) => this.submitTyped(makePlan([op('mkdir', null, join(dir, name.trim()))], this.#describe('mkdir', [name.trim()])), name.trim()),
    });
  }

  selectPattern(on: boolean) {
    const tab = this.tab;
    return this.dialog('prompt', {
      title: t(on ? 'select.title' : 'unselect.title'), label: t('select.label'), value: '*.*', ok: t('btn.ok'),
      submit: async (v) => {
        // "*.*" means everything in Total Commander, including names without a dot.
        const re = globs(v.replaceAll('*.*', '*'));
        const hits = tab.visible.filter((e) => re.test(e.name.normalize('NFC')));
        tab.select(hits, on);
        this.say(t('msg.selected', { n: tab.selection.count }));
        return null;
      },
    });
  }

  multiRename() {
    const { listing } = this.tab;
    const items = this.tab.targets();
    if (!items.length || !listing) return this.say(t('msg.nothing'));
    return this.dialog('multiRename', { dir: listing.path, items, siblings: listing.entries.map((e) => e.name), side: this.active });
  }
  previewRenames(props: DialogProps['multiRename'], ops: Operation[]) {
    return this.submit(makePlan(ops, this.#describe('rename', ops.map((o) => basename(o.source!)))), {
      preview: true,
      side: props.side === 0 ? 1 : 0,
      onCancel: () => void this.dialog('multiRename', props),
    });
  }

  view() {
    const e = this.tab.current;
    if (!e || e.isDir) return this.say(t('msg.noFile'));
    return this.dialog('viewer', { entry: e });
  }
  readPreview(path: string) {
    return backend.readTextPreview(path, PREVIEW_BYTES);
  }

  async open() {
    const e = this.tab.current;
    if (!e) return this.tab.hasUp ? this.tab.up() : undefined;
    if (e.isDir) return void (await this.tab.load(e.path));
    try {
      await backend.openPath(e.path);
      this.say(t('msg.opened', { name: e.name }));
    } catch (err) {
      this.say(errText(err), true);
    }
  }

  demoAi() {
    const { listing } = this.tab;
    if (!listing) return;
    const plan = demoAiPlan(listing.path, listing.entries, {
      command: t('demo.command'), noExt: t('demo.noExt'), reason: (ext) => (ext === t('demo.noExt') ? t('demo.reasonNone') : t('demo.reason', { ext })),
    });
    if (!plan.operations.length) return this.say(t('msg.noFiles'));
    return this.submit(plan, { preview: true });
  }

  cd(input: string) {
    return this.tab.load(resolvePath(this.tab.path, input || '~', this.home));
  }
}

export const app = new App();
