import { backend } from '../api';
import type { Entry, Issue, Operation, Plan, PlanReport } from '../api/types';
import { basename, fold } from '../paths';
import { buildTree, issuesByOp, opPath, type TreeNode } from '../plan';
import type { Side } from './tab.svelte';

export type Mark = Operation['kind'] | 'conflict' | 'blocked' | 'excluded' | 'existing';

/** One plan awaiting approval. Origin-agnostic: user, AI and MCP plans all go through here. */
export class PlanPreview {
  readonly plan: Plan;
  readonly side: Side;
  /** Runs when the person backs out, e.g. to return to the multi-rename dialog. */
  readonly onCancel?: () => void;
  report = $state.raw<PlanReport>()!;
  view = $state<'tree' | 'list'>('tree');
  showExisting = $state(false);
  cursor = $state(0);

  #excluded = new Set<string>();
  #collapsed = new Set<string>();
  #version = $state(0);
  #existing = $state.raw<Entry[]>([]);

  root = $derived.by(() => buildTree(this.plan.operations, this.showExisting ? this.#existing : []));
  #violations = $derived(issuesByOp(this.report.violations));
  #conflicts = $derived(issuesByOp(this.report.conflicts));

  rows = $derived.by((): TreeNode[] => {
    this.#version;
    const out: TreeNode[] = [];
    const walk = (n: TreeNode) => {
      const folder = n.children.length > 0;
      if (this.view === 'tree' ? n !== this.root : n.op) out.push(n);
      if (folder && (this.view === 'list' || !this.#collapsed.has(n.path))) n.children.forEach(walk);
    };
    walk(this.root);
    return out;
  });

  included = $derived.by(() => {
    this.#version;
    return this.plan.operations.filter((o) => !this.#excluded.has(o.id));
  });
  stats = $derived.by(() => {
    const counts = { mkdir: 0, copy: 0, move: 0, rename: 0, trash: 0 };
    let conflicts = 0;
    for (const o of this.included) {
      if (this.#conflicts.has(o.id)) conflicts++;
      else counts[o.kind]++;
    }
    const runnable = this.included.length - conflicts;
    return { ...counts, conflicts, runnable, excluded: this.plan.operations.length - this.included.length };
  });
  /** Violations that still apply after exclusions. Any of them blocks the plan. */
  violations = $derived.by(() => {
    const ids = new Set(this.included.map((o) => o.id));
    return this.report.violations.filter((v) => !v.opId || ids.has(v.opId));
  });
  canRun = $derived(this.violations.length === 0 && this.stats.runnable > 0);

  constructor(plan: Plan, report: PlanReport, side: Side, onCancel?: () => void) {
    this.plan = plan;
    this.report = report;
    this.side = side;
    this.onCancel = onCancel;
  }

  mark(n: TreeNode): Mark {
    this.#version;
    if (!n.op) return 'existing';
    if (this.#excluded.has(n.op.id)) return 'excluded';
    if (this.#violations.has(n.op.id)) return 'blocked';
    if (this.#conflicts.has(n.op.id)) return 'conflict';
    return n.op.kind;
  }
  knows(conflict: Issue) {
    return !!conflict.opId && this.#conflicts.has(conflict.opId);
  }
  issue(n: TreeNode) {
    return n.op ? (this.#violations.get(n.op.id) ?? this.#conflicts.get(n.op.id) ?? null) : null;
  }
  /** Where the item comes from, when that differs from what the row already shows. */
  origin(n: TreeNode): string | null {
    const o = n.op;
    if (!o?.source || !o.target) return null;
    return o.kind === 'rename' ? basename(o.source) : fold(basename(o.source)) === fold(n.name) ? null : basename(o.source);
  }
  isCollapsed(n: TreeNode) {
    this.#version;
    return this.#collapsed.has(n.path);
  }

  moveTo(i: number) {
    this.cursor = Math.max(0, Math.min(this.rows.length - 1, i));
  }
  collapse(n: TreeNode, on: boolean) {
    if (on && (!n.children.length || this.#collapsed.has(n.path))) {
      const up = n.parent ? this.rows.indexOf(n.parent) : -1;
      if (up >= 0) this.cursor = up;
      return;
    }
    on ? this.#collapsed.add(n.path) : this.#collapsed.delete(n.path);
    this.#version++;
  }

  /** A folder row takes everything below it along; including an item brings its new folders back. */
  toggle(n: TreeNode) {
    const ids: string[] = [];
    const walk = (x: TreeNode) => {
      if (x.op) ids.push(x.op.id);
      if (this.view === 'tree' || x.op?.kind === 'mkdir') x.children.forEach(walk);
    };
    walk(n);
    if (!ids.length) return;
    if (ids.some((id) => !this.#excluded.has(id))) ids.forEach((id) => this.#excluded.add(id));
    else {
      ids.forEach((id) => this.#excluded.delete(id));
      for (let p = n.parent; p; p = p.parent) if (p.op) this.#excluded.delete(p.op.id);
    }
    this.#version++;
    // Conflicts are only reported for plans without violations, so look again once those are excluded.
    if (this.report.violations.length && !this.violations.length) void this.#recheck();
  }

  async #recheck() {
    try {
      this.report = await backend.validatePlan({ ...this.plan, operations: this.included });
    } catch {
      // Running the plan validates it again and reports the error.
    }
  }

  async toggleExisting() {
    if (!this.showExisting) {
      try {
        this.#existing = (await backend.listDir(this.root.path)).entries;
      } catch {
        this.#existing = []; // The base folder itself may not exist yet.
      }
    }
    this.showExisting = !this.showExisting;
    this.moveTo(this.cursor);
  }

  title(n: TreeNode) {
    const o = n.op;
    return o?.source && o.target ? `${o.source}\n→ ${o.target}` : o ? opPath(o) : n.path;
  }
}
