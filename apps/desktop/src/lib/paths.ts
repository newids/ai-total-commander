// Paths stay in the OS-native form the backend returns: POSIX paths start with "/", anything else is Windows.
export const sepOf = (p: string) => (p.startsWith('/') ? '/' : '\\');

function rootOf(p: string): string {
  if (p.startsWith('/')) return '/';
  const unc = /^\\\\[^\\]+\\[^\\]+\\?/.exec(p);
  if (unc) return unc[0];
  return /^[A-Za-z]:\\?/.exec(p)?.[0] ?? '';
}

export function join(dir: string, name: string): string {
  const s = sepOf(dir);
  return dir.endsWith(s) ? dir + name : dir + s + name;
}

export function basename(p: string): string {
  if (p.length <= rootOf(p).length) return p;
  const s = sepOf(p);
  const t = p.endsWith(s) ? p.slice(0, -1) : p;
  return t.slice(t.lastIndexOf(s) + 1);
}

/** null at a filesystem root. */
export function dirname(p: string): string | null {
  const root = rootOf(p);
  if (p.length <= root.length) return null;
  const s = sepOf(p);
  const t = p.endsWith(s) ? p.slice(0, -1) : p;
  const cut = t.lastIndexOf(s);
  return cut < root.length ? root : t.slice(0, cut);
}

/** Path components below the root. */
export const segments = (p: string) => p.slice(rootOf(p).length).split(sepOf(p)).filter(Boolean);

/** Comparison key: NFC so macOS NFD names match typed text, lower-cased. */
export const fold = (s: string) => s.normalize('NFC').toLowerCase();

export function isInside(child: string, parent: string): boolean {
  const c = fold(child);
  const p = fold(parent);
  return c === p || c.startsWith(p.endsWith(sepOf(parent)) ? p : p + sepOf(parent));
}

/** Deepest folder containing every path (the paths themselves are treated as items in it). */
export function commonParent(paths: string[]): string {
  let base = dirname(paths[0]) ?? paths[0];
  for (const p of paths) {
    while (!isInside(dirname(p) ?? p, base)) {
      const up = dirname(base);
      if (up === null) return base;
      base = up;
    }
  }
  return base;
}

/** ".gitignore" and folders have no extension. */
export function splitExt(name: string, isDir = false): [base: string, ext: string] {
  const dot = isDir ? -1 : name.lastIndexOf('.');
  return dot <= 0 ? [name, ''] : [name.slice(0, dot), name.slice(dot + 1)];
}

/** Resolves what a person types after `cd`: absolute, "~", relative, with "." and "..". */
export function resolvePath(base: string, input: string, home: string): string {
  let p = input.trim().replace(/^"(.*)"$/, '$1');
  if (p === '~' || /^~[\\/]/.test(p)) p = home + p.slice(1);
  const s = sepOf(base);
  if (s === '\\') p = p.replaceAll('/', '\\');
  let full: string;
  if (s === '/') full = p.startsWith('/') ? p : join(base, p);
  else if (p.startsWith('\\\\')) full = p;
  else if (/^[A-Za-z]:/.test(p)) full = p[2] === '\\' ? p : p.slice(0, 2) + '\\' + p.slice(2);
  else if (p.startsWith('\\')) full = join(rootOf(base), p.slice(1));
  else full = join(base, p);
  const root = rootOf(full);
  const out: string[] = [];
  for (const seg of segments(full)) {
    if (seg === '..') out.pop();
    else if (seg !== '.') out.push(seg);
  }
  return out.reduce(join, root);
}

const RESERVED = /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\.|$)/i;
/** Windows rules everywhere: a name valid there is valid on macOS and Linux too. */
export const isValidName = (n: string) =>
  n !== '' && n !== '.' && n !== '..' && !/[\\/:*?"<>|\x00-\x1f]/.test(n) && !/[. ]$/.test(n) && !RESERVED.test(n);
