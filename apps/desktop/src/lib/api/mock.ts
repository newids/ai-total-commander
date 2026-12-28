// In-memory backend for running the UI in a plain browser. Mirrors the rules of the Rust core:
// never overwrite, report conflicts, journal every batch, undo in reverse order.
import type {
  Backend, BatchResult, BatchSummary, Entry, Issue, Listing, Operation, OpResult, Origin, Plan, PlanReport, Progress,
} from './types';
import { basename, dirname, fold, isInside, isValidName, join, segments } from '../paths';

interface Node {
  name: string;
  size: number;
  mtime: number | null;
  /** null for files. */
  kids: Map<string, Node> | null;
  text?: string;
  hidden?: boolean;
  link?: boolean;
  denied?: boolean;
}

type Undo = { opId: string; path: string; run: () => string | null };
interface Batch {
  summary: BatchSummary;
  undo: Undo[];
}

const HOME = 'C:\\Users\\user';
const NOW = Date.UTC(2026, 11, 28, 5, 30);
const DAY = 86_400_000;
const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));

const file = (name: string, size: number, daysAgo = 1, extra: Partial<Node> = {}): Node =>
  ({ name, size, mtime: NOW - daysAgo * DAY - (size % 86_400) * 1000, kids: null, ...extra });
const text = (name: string, body: string, daysAgo = 1): Node =>
  file(name, new TextEncoder().encode(body).length, daysAgo, { text: body });
const dir = (name: string, kids: Node[] = [], extra: Partial<Node> = {}): Node =>
  ({ name, size: 0, mtime: NOW - (name.length % 30) * DAY, kids: new Map(kids.map((k) => [fold(k.name), k])), ...extra });

function bulk(count: number): Node[] {
  const exts = ['jpg', 'pdf', 'txt', 'docx', 'xlsx', 'png', 'log', 'json'];
  const stems = ['사진', '보고서', 'invoice', 'scan', '회의록', 'export'];
  return Array.from({ length: count }, (_, i) => {
    // Multiplying by a prime scatters the numbers, so sorting does real work.
    const n = (i * 48_271) % 1_000_003;
    return file(`${stems[n % stems.length]}_${String(n).padStart(7, '0')}.${exts[n % exts.length]}`, (n * 977) % 40_000_000, n % 900);
  });
}

function seed(): Map<string, Node> {
  const c = dir('C:\\', [
    dir('Program Files', [dir('Git'), dir('7-Zip')]),
    dir('System Volume Information', [], { hidden: true, denied: true }),
    dir('Users', [
      dir('Public', [dir('Documents')]),
      dir('user', [
        dir('AppData', [], { hidden: true }),
        dir('Desktop', [text('할 일.txt', '- 견적서 회신\n- 백업 확인\n- 12월 정산\n', 0)]),
        dir('Documents', [
          dir('계약서', [
            file('계약서_A사.pdf', 1_258_291, 8), file('계약서_B사.pdf', 902_144, 40),
            file('계약서_B사_개정.docx', 88_064, 12), file('NDA_2026_C사.pdf', 310_220, 90),
          ]),
          dir('회의록', [
            text('2026-12-02 주간회의.md', '# 주간회의\n\n- 참석: 4명\n- 배포 일정 확정\n', 26),
            text('2026-12-09 주간회의.md', '# 주간회의\n\n- 복사 성능 측정\n', 19),
            text('2026-12-16 주간회의.md', '# 주간회의\n\n- 실제 기기 테스트 준비\n', 12),
          ]),
          file('견적서.xlsx', 86_016, 10), file('사업계획서 최종.docx', 412_672, 5),
          file('사업계획서 최종_수정.docx', 418_120, 3), file('Resume_EN.pdf', 164_002, 200),
          text('notes.md', '# Notes\n\n한글과 English가 섞인 메모.\n', 2),
        ]),
        dir('Downloads', [
          file('스크린샷 2026-12-01 093211.png', 482_113, 27), file('스크린샷 2026-12-03 141002.png', 511_920, 25),
          file('스크린샷 2026-12-15 180455.png', 390_244, 13), file('IMG_2041.JPG', 3_204_118, 30),
          file('IMG_2042.JPG', 3_410_772, 30), file('IMG_2043.JPG', 2_998_004, 30),
          file('카드명세서_202611.pdf', 201_728, 28), file('카드명세서_202612.pdf', 204_100, 1),
          file('invoice-0412.pdf', 90_112, 60), file('invoice-0413.pdf', 91_004, 31),
          file('node-v24.12.0-x64.msi', 31_457_280, 15), file('dataset.zip', 734_003_200, 9),
          text('README', 'No extension, still text.\n', 44), text('sales.csv', 'date,amount\n2026-12-01,1200\n2026-12-02,900\n', 4),
          file('강의자료 1강.pptx', 5_242_880, 70), file('강의자료 2강.pptx', 6_100_120, 63),
          file('desktop.ini', 282, 300, { hidden: true }),
        ]),
        dir('Pictures', [
          dir('2025 제주', Array.from({ length: 24 }, (_, i) => file(`DSC_${String(i + 101).padStart(4, '0')}.jpg`, 4_100_000 + i * 7_919, 400 + i))),
          dir('가족사진', Array.from({ length: 9 }, (_, i) => file(`가족 ${i + 1}.jpg`, 2_600_000 + i * 4_513, 120 + i))),
        ]),
        dir('Projects', [
          dir('commander-ai', [
            dir('.git', [text('HEAD', 'ref: refs/heads/main\n')], { hidden: true }),
            dir('src', [text('main.rs', 'fn main() {\n    println!("hello");\n}\n'), text('lib.rs', 'pub mod engine;\n')]),
            text('Cargo.toml', '[package]\nname = "commander-ai"\n'), text('.env', 'KEY=example\n'), text('.gitignore', 'target/\n'),
          ]),
        ]),
        dir('OneDrive 바로가기', [], { link: true }),
        text('.gitconfig', '[user]\n  name = user\n', 100),
      ]),
    ]),
    dir('Windows', [dir('System32')]),
    file('pagefile.sys', 8_589_934_592, 0, { hidden: true }),
  ]);
  const d = dir('D:\\', [
    dir('Archive', [dir('2024'), dir('2025'), file('invoice-0412.pdf', 90_112, 60)]),
    dir('Bulk 100k', bulk(100_000)),
    dir('백업', [file('backup-2026-11.zip', 2_147_483_648, 30)]),
  ]);
  return new Map([['c:', c], ['d:', d]]);
}

const clone = (n: Node): Node => ({ ...n, kids: n.kids && new Map([...n.kids].map(([k, v]) => [k, clone(v)])) });

export function createMock(): Backend {
  const drives = seed();
  const batches: Batch[] = [];

  const find = (path: string): Node | null => {
    let node: Node | undefined = drives.get(path.slice(0, 2).toLowerCase());
    for (const s of segments(path)) node = node?.kids?.get(fold(s));
    return node ?? null;
  };
  const parentKids = (path: string) => find(dirname(path) ?? '')?.kids ?? null;
  const detach = (path: string): Node => {
    const kids = parentKids(path)!;
    const node = kids.get(fold(basename(path)))!;
    kids.delete(fold(basename(path)));
    return node;
  };
  // Like the core, creates missing parent folders.
  const attach = (path: string, node: Node) => {
    node.name = basename(path);
    const up = dirname(path)!;
    if (!find(up)) attach(up, { ...dir(''), mtime: Date.now() });
    parentKids(path)!.set(fold(node.name), node);
  };

  const BLOCKED = /(^|\\)(\.git|\.ssh|\.aws|\.env)(\\|$)/i;
  function violation(o: Operation, origin: Origin, scope: string[]): [string, string] | null {
    const paths = [o.source, o.target].filter((p): p is string => p !== null);
    if (!paths.length || (o.kind !== 'trash' && !o.target) || (o.kind !== 'mkdir' && !o.source)) return ['invalid_name', 'path is missing'];
    if (paths.some((p) => dirname(p) === null) || (o.source && isInside(HOME, o.source))) return ['root_target', '드라이브 최상위는 대상이 될 수 없습니다'];
    if (o.target && !isValidName(basename(o.target))) return ['invalid_name', `사용할 수 없는 이름: ${basename(o.target)}`];
    if (o.source && o.target && fold(o.source) !== fold(o.target) && isInside(o.target, o.source)) return ['into_self', '폴더를 자기 자신 안으로 옮길 수 없습니다'];
    if (origin !== 'user') {
      if (!paths.every((p) => scope.some((r) => isInside(p, r) && fold(p) !== fold(r)))) return ['outside_scope', '허용한 폴더 밖의 경로입니다'];
      if (paths.some((p) => BLOCKED.test(p))) return ['blocked_path', '차단 목록에 있는 경로입니다'];
    }
    return null;
  }

  /** Checks one operation, given the paths earlier operations created and vacated. */
  function conflict(o: Operation, made = new Set<string>(), gone = new Set<string>()): [string, string] | null {
    const source = o.source ? find(o.source) : null;
    if (o.source && (gone.has(fold(o.source)) || !source) && !made.has(fold(o.source))) return ['source_missing', o.source];
    if (!o.target) return null;
    if (made.has(fold(o.target))) return ['duplicate_target', o.target];
    const existing = gone.has(fold(o.target)) ? null : find(o.target);
    // Renaming only the letter case finds the item itself.
    if (existing && !(existing === source && o.target !== o.source)) return ['target_exists', o.target];
    return null;
  }

  function validate(plan: Plan): PlanReport {
    const violations: Issue[] = [];
    const conflicts: Issue[] = [];
    const counts = { mkdir: 0, copy: 0, move: 0, rename: 0, trash: 0 };
    const made = new Set<string>();
    const gone = new Set<string>();
    let high = plan.operations.length >= 100;
    if (plan.origin !== 'user') {
      if (!plan.scopeRoots.length) violations.push({ opId: null, code: 'bad_scope', message: 'the plan names no scope folder' });
      for (const r of plan.scopeRoots) {
        if (!dirname(r) || isInside(HOME, r) || /^c:\\(windows|program)/i.test(r)) violations.push({ opId: null, code: 'bad_scope', message: r });
      }
    }
    for (const o of plan.operations) {
      counts[o.kind]++;
      if (o.kind === 'trash' || (o.kind === 'move' && o.source?.[0].toLowerCase() !== o.target?.[0].toLowerCase())) high = true;
      const v = violation(o, plan.origin, plan.scopeRoots);
      if (v) { violations.push({ opId: o.id, code: v[0], message: v[1] }); continue; }
      const c = conflict(o, made, gone);
      if (c) conflicts.push({ opId: o.id, code: c[0], message: c[1] });
      else {
        if (o.source && o.kind !== 'copy') gone.add(fold(o.source));
        if (o.target) made.add(fold(o.target));
      }
    }
    // The core only looks for conflicts once the plan is free of violations.
    if (violations.length) conflicts.length = 0;
    return { risk: high ? 'high' : 'medium', violations, conflicts, counts };
  }

  function apply(o: Operation): Undo {
    const { source, target } = o;
    const back = (from: string, to: string) => () => {
      if (!find(from)) return `source_missing: ${from}`;
      if (find(to) && find(to) !== find(from)) return `target_exists: ${to}`;
      if (!parentKids(to)) return `parent_missing: ${to}`;
      attach(to, detach(from));
      return null;
    };
    if (o.kind === 'mkdir') {
      attach(target!, { ...dir(''), mtime: Date.now() });
      return { opId: o.id, path: target!, run: () => {
        if (!find(target!)) return null;
        if (find(target!)!.kids!.size) return `not_empty: ${target}`;
        detach(target!);
        return null;
      } };
    }
    if (o.kind === 'copy') {
      attach(target!, clone(find(source!)!));
      return { opId: o.id, path: target!, run: () => (find(target!) ? (detach(target!), null) : null) };
    }
    if (o.kind === 'trash') {
      const node = detach(source!);
      return { opId: o.id, path: source!, run: () => {
        if (!parentKids(source!)) return `parent_missing: ${source}`;
        if (find(source!)) return `target_exists: ${source}`;
        attach(source!, node);
        return null;
      } };
    }
    attach(target!, detach(source!));
    return { opId: o.id, path: target!, run: back(target!, source!) };
  }

  return {
    homeDir: async () => HOME,
    roots: async () => [{ path: 'C:\\', label: 'Windows (C:)' }, { path: 'D:\\', label: 'Data (D:)' }, { path: HOME, label: '홈' }],
    async listDir(path): Promise<Listing> {
      await pause(5);
      const node = find(path);
      if (!node) throw new Error(`경로를 찾을 수 없습니다: ${path}`);
      if (!node.kids) throw new Error(`폴더가 아닙니다: ${path}`);
      if (node.denied) throw new Error(`접근이 거부되었습니다: ${path}`);
      const clean = path.length > 3 && path.endsWith('\\') ? path.slice(0, -1) : path.length === 2 ? path + '\\' : path;
      const entries = Array.from(node.kids.values(), (n): Entry => ({
        name: n.name, path: join(clean, n.name), isDir: n.kids !== null, isSymlink: !!n.link, hidden: !!n.hidden, size: n.size, modifiedMs: n.mtime,
      }));
      return { path: clean, parent: dirname(clean), entries };
    },
    validatePlan: async (plan) => validate(plan),
    async executePlan(plan, onProgress?: (p: Progress) => void): Promise<BatchResult> {
      const { violations } = validate(plan);
      if (violations.length) throw new Error(violations[0].message);
      const batchId = crypto.randomUUID();
      const total = plan.operations.length;
      const results: OpResult[] = [];
      const undo: Undo[] = [];
      for (const [i, o] of plan.operations.entries()) {
        const c = conflict(o);
        if (c) results.push({ opId: o.id, status: 'skipped', message: `${c[0]}: ${c[1]}` });
        else {
          undo.push(apply(o));
          results.push({ opId: o.id, status: 'done', message: null });
        }
        if (i % 200 === 0) {
          onProgress?.({ batchId, done: i, total, current: o.source ?? o.target });
          await pause(4);
        }
      }
      onProgress?.({ batchId, done: total, total, current: null });
      batches.unshift({
        undo,
        summary: {
          batchId, timestampMs: Date.now(), origin: plan.origin, command: plan.command, opCount: total,
          doneCount: undo.length, failedCount: 0, undoable: undo.length > 0, undone: false,
        },
      });
      return { batchId, results, undoable: undo.length > 0 };
    },
    history: async (limit) => batches.slice(0, limit).map((b) => ({ ...b.summary })),
    async undo(batchId): Promise<BatchResult> {
      const b = batches.find((x) => x.summary.batchId === batchId);
      if (!b || b.summary.undone || !b.summary.undoable) throw new Error('되돌릴 수 없는 작업입니다');
      const results = b.undo.toReversed().map((u): OpResult => {
        const problem = u.run();
        return { opId: u.opId, status: problem ? 'skipped' : 'done', message: problem };
      });
      b.summary.undone = true;
      b.summary.undoable = false;
      return { batchId, results, undoable: false };
    },
    async readTextPreview(path, maxBytes) {
      const n = find(path);
      if (!n || n.kids) throw new Error(`파일을 읽을 수 없습니다: ${path}`);
      if (n.text === undefined) return { text: '', truncated: false, binary: true, size: n.size };
      return { text: n.text.slice(0, maxBytes), truncated: n.text.length > maxBytes, binary: false, size: n.size };
    },
    openPath: async (path) => console.info('[mock] open', path),
  };
}
