import type { Entry, Issue, Operation, OpKind, Origin, Plan, PlanReport } from './api/types';
import { basename, commonParent, dirname, fold, join, splitExt } from './paths';

export const op = (kind: OpKind, source: string | null, target: string | null, reason: string | null = null): Operation =>
  ({ id: crypto.randomUUID(), kind, source, target, reason });

export const makePlan = (operations: Operation[], command: string | null, origin: Origin = 'user', scopeRoots: string[] = []): Plan =>
  ({ id: crypto.randomUUID(), origin, command, scopeRoots, operations });

export const opPath = (o: Operation) => (o.target ?? o.source)!;

/** The kind the person asked for; mkdir only when nothing else is in the plan. */
export const mainKind = (p: Plan): OpKind => p.operations.find((o) => o.kind !== 'mkdir')?.kind ?? 'mkdir';

/** Stand-in for a model answer: groups the files of one folder by extension. */
export function demoAiPlan(dir: string, entries: Entry[], text: { command: string; noExt: string; reason: (ext: string) => string }): Plan {
  const existing = new Set(entries.filter((e) => e.isDir).map((e) => fold(e.name)));
  const groups = new Map<string, Entry[]>();
  for (const e of entries) {
    if (e.isDir || e.isSymlink || e.hidden) continue;
    const g = splitExt(e.name)[1].toUpperCase() || text.noExt;
    groups.get(g)?.push(e) ?? groups.set(g, [e]);
  }
  const ops: Operation[] = [];
  for (const [g, files] of groups) {
    if (!existing.has(fold(g))) ops.push(op('mkdir', null, join(dir, g), text.reason(g)));
    for (const f of files) ops.push(op('move', f.path, join(join(dir, g), f.name), text.reason(g)));
  }
  return makePlan(ops, text.command, 'ai', [dir]);
}

export interface TreeNode {
  path: string;
  name: string;
  depth: number;
  op: Operation | null;
  parent: TreeNode | null;
  children: TreeNode[];
}

/** Folder structure as it would look after the plan, limited to what the plan touches. */
export function buildTree(ops: Operation[], existing: Entry[] = []): TreeNode {
  const base = commonParent(ops.map(opPath));
  const root: TreeNode = { path: base, name: base, depth: 0, op: null, parent: null, children: [] };
  const byPath = new Map([[fold(base), root]]);
  const folder = (path: string): TreeNode => {
    const hit = byPath.get(fold(path));
    if (hit) return hit;
    return add(path, null);
  };
  const add = (path: string, o: Operation | null): TreeNode => {
    const parent = folder(dirname(path) ?? base);
    const node: TreeNode = { path, name: basename(path), depth: parent.depth + 1, op: o, parent, children: [] };
    parent.children.push(node);
    if (!byPath.has(fold(path))) byPath.set(fold(path), node);
    return node;
  };
  for (const o of ops) {
    const known = byPath.get(fold(opPath(o)));
    if (known && !known.op && known !== root) known.op = o;
    else add(opPath(o), o);
  }
  const leaving = new Set(ops.filter((o) => o.kind !== 'copy' && o.source).map((o) => fold(o.source!)));
  for (const e of existing) if (!leaving.has(fold(e.path)) && !byPath.has(fold(e.path))) add(e.path, null);
  return root;
}

export const issuesByOp = (list: Issue[]) => new Map(list.filter((i) => i.opId).map((i) => [i.opId!, i]));

export const isBlocked = (r: PlanReport) => r.violations.length > 0;
