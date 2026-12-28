// @ts-nocheck — runs with plain Node (`pnpm test`); no test framework or @types/node needed.
import test from 'node:test';
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';

// The app uses extensionless imports, which Node does not resolve by itself.
registerHooks({ resolve: (id, ctx, next) => next(/^\.{1,2}\//.test(id) && !/\.\w+$/.test(id) ? `${id}.ts` : id, ctx) });
const { basename, commonParent, dirname, isValidName, join, resolvePath, splitExt } = await import('./paths.ts');
const { fuzzy, globs, quickFilter } = await import('./match.ts');
const { defaultSpec, inOrder, planRenames } = await import('./rename.ts');
const { buildTree, demoAiPlan, makePlan, op } = await import('./plan.ts');
const { createMock } = await import('./api/mock.ts');

test('paths on both platforms', () => {
  assert.equal(dirname('C:\\a'), 'C:\\');
  assert.equal(dirname('C:\\'), null);
  assert.equal(dirname('/a/b'), '/a');
  assert.equal(dirname('/'), null);
  assert.equal(dirname('\\\\srv\\share\\x'), '\\\\srv\\share\\');
  assert.equal(join('C:\\', 'a'), 'C:\\a');
  assert.equal(basename('/a/b\\c'), 'b\\c');
  assert.equal(resolvePath('C:\\a\\b', '..\\c', 'C:\\h'), 'C:\\a\\c');
  assert.equal(resolvePath('C:\\a', 'D:', 'C:\\h'), 'D:\\');
  assert.equal(resolvePath('C:\\a', '~/x', 'C:\\h'), 'C:\\h\\x');
  assert.equal(resolvePath('/a', '../../..', '/h'), '/');
  assert.equal(commonParent(['C:\\a\\b\\1', 'C:\\a\\bc\\2']), 'C:\\a');
  assert.deepEqual(splitExt('.gitignore'), ['.gitignore', '']);
  assert.ok(!isValidName('con.txt') && !isValidName('a?') && isValidName('보고서 1.pdf'));
});

test('quick filter follows Hangul composition', () => {
  for (const q of ['ㅂ', '보', '복', '보고', '보고서', 'ㅂㄱㅅ']) assert.match('월간 보고서', quickFilter(q), q);
  assert.match('닭', quickFilter('달'));
  assert.match('달걀', quickFilter('닭'));
  assert.match('A(1).TXT', quickFilter('(1).t'));
  assert.doesNotMatch('회의록', quickFilter('보'));
  assert.match('a.PDF', globs('*.pdf; *.doc'));
  assert.ok(fuzzy('mrn', 'multi rename') !== null && fuzzy('zz', 'multi') === null);
});

test('multi-rename', () => {
  const items = ['a.JPG', 'b.JPG'].map((name) => ({ name, isDir: false }));
  const run = (s, sib = []) => planRenames(items, { ...defaultSpec(), ...s }, sib).map((r) => [r.to, r.problem]);
  assert.deepEqual(run({ nameMask: '여행_[C]', digits: 3, caseMode: 'extLower' }), [['여행_001.jpg', null], ['여행_002.jpg', null]]);
  assert.deepEqual(run({ search: '^(.)', replace: '$1$1', regex: true }), [['aa.JPG', null], ['bb.JPG', null]]);
  assert.deepEqual(run({ search: 'a', replace: '$1' }), [['$1.JPG', null], ['b.JPG', null]]);
  assert.deepEqual(run({ nameMask: 'x' }).map((r) => r[1]), ['duplicate_target', 'duplicate_target']);
  assert.equal(run({ search: 'a', replace: 'c' }, ['a.JPG', 'b.JPG', 'C.jpg'])[0][1], 'target_exists');
  // Shifting a numbered series runs from the far end; a swap is refused.
  const shift = ['1', '2', '3'].map((name) => ({ name, isDir: false }));
  const rows = planRenames(shift, { ...defaultSpec(), nameMask: '[C]', start: 2 }, ['1', '2', '3']);
  assert.ok(rows.every((r) => !r.problem));
  assert.deepEqual(inOrder(rows).map((r) => r.to), ['4', '3', '2']);
  const swap = planRenames(shift, { ...defaultSpec(), nameMask: '[C]', start: 3, step: -1 }, ['1', '2', '3']);
  assert.deepEqual(swap.map((r) => r.problem), ['target_exists', null, 'target_exists']);
  assert.throws(() => run({ search: '(', regex: true }), SyntaxError);
});

test('mock: execute, conflict, undo', async () => {
  const b = createMock();
  const dl = 'C:\\Users\\user\\Downloads';
  const names = async (p) => (await b.listDir(p)).entries.map((e) => e.name).sort();
  const before = await names(dl);
  const plan = makePlan([op('copy', dl + '\\invoice-0412.pdf', 'D:\\Archive\\invoice-0412.pdf'), op('move', dl + '\\invoice-0413.pdf', 'D:\\Archive\\invoice-0413.pdf')], null);
  const report = await b.validatePlan(plan);
  assert.deepEqual(report.conflicts.map((c) => c.code), ['target_exists']);
  const res = await b.executePlan(plan);
  assert.deepEqual(res.results.map((r) => r.status), ['skipped', 'done']);
  await b.undo(res.batchId);
  assert.deepEqual(await names(dl), before);

  const trash = makePlan([op('trash', dl + '\\README', null)], null);
  assert.equal((await b.validatePlan(trash)).risk, 'high');
  await b.undo((await b.executePlan(trash)).batchId);
  assert.deepEqual(await names(dl), before);

  const { entries } = await b.listDir(dl);
  const ai = demoAiPlan(dl, entries, { command: 'x', noExt: '기타', reason: String });
  const r = await b.validatePlan(ai);
  assert.equal(r.violations.length + r.conflicts.length, 0);
  assert.equal(buildTree(ai.operations).children.length, r.counts.mkdir);
  const done = await b.executePlan(ai);
  assert.ok(done.results.every((x) => x.status === 'done'));
  const undone = await b.undo(done.batchId);
  assert.ok(undone.results.every((x) => x.status === 'done'));
  assert.deepEqual(await names(dl), before);

  const escape = makePlan([op('move', dl + '\\README', 'D:\\README')], null, 'ai', [dl]);
  assert.equal((await b.validatePlan(escape)).violations[0].code, 'outside_scope');
  const chain = makePlan([op('rename', dl + '\\sales.csv', dl + '\\s2.csv'), op('rename', dl + '\\README', dl + '\\sales.csv')], null);
  assert.equal((await b.validatePlan(chain)).conflicts.length, 0);
  const deep = await b.executePlan(makePlan([op('copy', dl + '\\README', 'D:\\new\\a\\README')], null));
  assert.equal(deep.results[0].status, 'done');
  const self = makePlan([op('copy', dl, dl + '\\x')], null);
  assert.equal((await b.validatePlan(self)).violations[0].code, 'into_self');
});
