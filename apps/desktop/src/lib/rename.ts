import { fold, isValidName, splitExt } from './paths';

export type CaseMode = 'keep' | 'lower' | 'upper' | 'title' | 'extLower';

export interface RenameSpec {
  nameMask: string;
  extMask: string;
  search: string;
  replace: string;
  regex: boolean;
  caseSensitive: boolean;
  includeExt: boolean;
  caseMode: CaseMode;
  start: number;
  step: number;
  digits: number;
}

export const defaultSpec = (): RenameSpec => ({
  nameMask: '[N]', extMask: '[E]', search: '', replace: '', regex: false, caseSensitive: false,
  includeExt: false, caseMode: 'keep', start: 1, step: 1, digits: 1,
});

export type RenameProblem = 'invalid_name' | 'duplicate_target' | 'target_exists';
export interface RenameRow<T> {
  item: T;
  to: string;
  problem: RenameProblem | null;
}

/** Throws SyntaxError when the regular expression is invalid. */
export function planRenames<T extends { name: string; isDir: boolean }>(
  items: T[], spec: RenameSpec, siblingNames: string[],
): RenameRow<T>[] {
  const flags = spec.caseSensitive ? 'gu' : 'giu';
  const re = spec.search
    ? new RegExp(spec.regex ? spec.search : spec.search.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&'), flags)
    : null;
  // A function replacement keeps "$1" literal when not in regex mode.
  const sub = (s: string) => (!re ? s : spec.regex ? s.replace(re, spec.replace) : s.replace(re, () => spec.replace));

  const rows = items.map((item, i): RenameRow<T> => {
    const [base, ext] = splitExt(item.name, item.isDir);
    const counter = String(spec.start + i * spec.step).padStart(spec.digits, '0');
    const fill = (mask: string) =>
      mask.replace(/\[([NEC])\]/g, (_, k) => (k === 'N' ? base : k === 'E' ? ext : counter));
    let n = fill(spec.nameMask);
    let e = item.isDir ? '' : fill(spec.extMask);
    if (spec.includeExt && e) [n, e] = splitExt(sub(`${n}.${e}`));
    else n = sub(n);
    if (spec.caseMode === 'lower') n = n.toLowerCase();
    else if (spec.caseMode === 'upper') n = n.toUpperCase();
    else if (spec.caseMode === 'title') n = n.toLowerCase().replace(/(^|[\s_\-.(])(\p{L})/gu, (_, a, b) => a + b.toUpperCase());
    else if (spec.caseMode === 'extLower') e = e.toLowerCase();
    return { item, to: e ? `${n}.${e}` : n, problem: null };
  });

  const seen = new Map<string, number>();
  for (const r of rows) seen.set(fold(r.to), (seen.get(fold(r.to)) ?? 0) + 1);
  const taken = new Set(siblingNames.map(fold));
  const byName = new Map(rows.map((r) => [fold(r.item.name), r]));
  for (const r of rows) {
    if (!isValidName(r.to)) r.problem = 'invalid_name';
    else if (seen.get(fold(r.to))! > 1) r.problem = 'duplicate_target';
    // A name held by another item in the batch is fine: that item moves away first (see inOrder).
    else if (fold(r.to) !== fold(r.item.name) && taken.has(fold(r.to)) && !byName.has(fold(r.to))) r.problem = 'target_exists';
  }
  for (const r of rows.filter((x) => !x.problem && swaps(x, byName))) r.problem = 'target_exists';
  return rows;
}

/** True when the names form a loop (a → b, b → a), which needs a temporary name. */
function swaps<T extends { name: string }>(start: RenameRow<T>, byName: Map<string, RenameRow<T>>): boolean {
  if (fold(start.to) === fold(start.item.name)) return false;
  const key = fold(start.item.name);
  // Targets are unique here, so following them either ends or comes back to the start.
  for (let r = byName.get(fold(start.to)); r && !r.problem && fold(r.to) !== fold(r.item.name); r = byName.get(fold(r.to))) {
    if (fold(r.item.name) === key) return true;
  }
  return false;
}

/** Orders changed rows so that "1 → 2, 2 → 3" runs from the far end and never meets an occupied name. */
export function inOrder<T extends { name: string }>(rows: RenameRow<T>[]): RenameRow<T>[] {
  const pending = new Map(rows.map((r) => [fold(r.item.name), r]));
  const out: RenameRow<T>[] = [];
  for (const first of rows) {
    const chain: RenameRow<T>[] = [];
    for (let r: RenameRow<T> | undefined = pending.get(fold(first.item.name)); r; r = pending.get(fold(r.to))) {
      pending.delete(fold(r.item.name));
      chain.push(r);
    }
    out.push(...chain.reverse());
  }
  return out;
}
