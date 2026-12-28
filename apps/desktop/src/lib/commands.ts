import { app, type Theme } from './state/app.svelte';
import { i18n, t, type Key } from './i18n.svelte';
import { fuzzy, LOOSE } from './match';
import { shortcut } from './keymap';

export interface Command {
  run: () => unknown;
  /** Only from the file list itself; other text fields keep these keys. */
  list?: boolean;
  /** Allowed while a plan is being previewed. */
  safe?: boolean;
  /** Listed in the palette only once something is typed. */
  dev?: boolean;
}

const theme = (v: Theme) => () => void (app.theme = v);
const roots = (side: 0 | 1) => () => {
  app.active = side;
  return app.dialog('roots', { side });
};

export const commands = {
  'file.view': { run: () => app.view() },
  'file.copy': { run: () => app.transfer('copy') },
  'file.move': { run: () => app.transfer('move') },
  'file.rename': { run: () => app.startRename() },
  'file.multiRename': { run: () => app.multiRename() },
  'file.mkdir': { run: () => app.mkdir() },
  'file.trash': { run: () => app.trash() },
  'edit.undo': { run: () => app.undoLast(), list: true },
  'view.history': { run: () => app.dialog('history', {}) },
  'nav.open': { run: () => app.open(), list: true },
  'nav.parent': { run: () => app.tab.up(), list: true },
  'nav.refresh': { run: () => app.tab.refresh() },
  'nav.path': { run: () => document.getElementById(`path-${app.active}`)?.focus() },
  'nav.rootsLeft': { run: roots(0) },
  'nav.rootsRight': { run: roots(1) },
  'pane.switch': { run: () => app.activate(app.other), list: true },
  'tab.new': { run: () => app.pane.open() },
  'tab.close': { run: () => app.pane.close() },
  'tab.next': { run: () => app.pane.activate((app.pane.index + 1) % app.pane.tabs.length) },
  'select.all': { run: () => app.tab.select(app.tab.visible), list: true },
  'select.add': { run: () => app.selectPattern(true), list: true },
  'select.remove': { run: () => app.selectPattern(false), list: true },
  'select.invert': { run: () => app.tab.invert(), list: true },
  'select.toggle': { run: () => app.tab.toggle(), list: true },
  'select.toggleDown': { run: () => (app.tab.toggle(), app.tab.moveTo(app.tab.cursor + 1)), list: true },
  'select.toggleUp': { run: () => (app.tab.toggle(), app.tab.moveTo(app.tab.cursor - 1)), list: true },
  'cursor.up': { run: () => app.tab.moveTo(app.tab.cursor - 1), list: true, safe: true },
  'cursor.down': { run: () => app.tab.moveTo(app.tab.cursor + 1), list: true, safe: true },
  'cursor.pageUp': { run: () => app.tab.moveTo(app.tab.cursor - page.rows), list: true, safe: true },
  'cursor.pageDown': { run: () => app.tab.moveTo(app.tab.cursor + page.rows), list: true, safe: true },
  'cursor.home': { run: () => app.tab.moveTo(0), list: true, safe: true },
  'cursor.end': { run: () => app.tab.moveTo(app.tab.count - 1), list: true, safe: true },
  'app.escape': { run: () => (app.tab.filter ? app.tab.setFilter('') : app.preview && app.cancelPreview()), list: true, safe: true },
  'app.cmdline': { run: () => document.getElementById('cmdline')?.focus(), safe: true },
  'app.palette': { run: () => app.dialog('palette', {}), safe: true },
  'view.language': { run: () => void (i18n.lang = i18n.lang === 'ko' ? 'en' : 'ko'), safe: true },
  'view.themeSystem': { run: theme('system'), safe: true },
  'view.themeLight': { run: theme('light'), safe: true },
  'view.themeDark': { run: theme('dark'), safe: true },
  'dev.aiDemo': { run: () => app.demoAi(), dev: true },
} satisfies Record<string, Command>;

export type CommandId = keyof typeof commands;
export const commandIds = Object.keys(commands) as CommandId[];
export const command = (id: CommandId): Command => commands[id];
export const label = (id: CommandId) => t(`cmd.${id}` as Key);

/** Rows that fit in a list; the visible list keeps it current. */
export const page = { rows: 20 };

export function run(id: CommandId) {
  if (app.busy) return;
  if (app.preview && !command(id).safe) return app.say(t('plan.busy'));
  if (!id.startsWith('cursor.')) app.pane.message = null;
  return command(id).run();
}

/** Best matches first, searching both languages, the id and the shortcut. `literal` drops loose subsequence matches. */
export function searchCommands(query: string, literal = false): CommandId[] {
  if (!query.trim()) return commandIds.filter((id) => !command(id).dev && !id.startsWith('cursor.'));
  return commandIds
    .map((id) => {
      const key = `cmd.${id}` as Key;
      const scores = [t(key, undefined, 'ko'), t(key, undefined, 'en'), id, shortcut(id)]
        .map((s) => fuzzy(query, s))
        .filter((s) => s !== null)
        .filter((s) => !literal || s < LOOSE);
      return { id, score: scores.length ? Math.min(...scores) : null };
    })
    .filter((x) => x.score !== null)
    .sort((a, b) => a.score! - b.score!)
    .map((x) => x.id);
}
