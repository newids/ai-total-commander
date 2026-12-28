import type { CommandId } from './commands';

/** The only place shortcuts are defined. The first chord of each command is the one shown in the UI. */
export const keymap: Partial<Record<CommandId, string[]>> = {
  'cursor.up': ['ArrowUp'],
  'cursor.down': ['ArrowDown'],
  'cursor.pageUp': ['PageUp'],
  'cursor.pageDown': ['PageDown'],
  'cursor.home': ['Home'],
  'cursor.end': ['End'],
  'nav.open': ['Enter'],
  'nav.parent': ['Backspace'],
  'nav.refresh': ['Ctrl+R'],
  'nav.path': ['Ctrl+L'],
  'nav.rootsLeft': ['Alt+F1'],
  'nav.rootsRight': ['Alt+F2'],
  'pane.switch': ['Tab'],
  'tab.new': ['Ctrl+T'],
  'tab.close': ['Ctrl+W'],
  'tab.next': ['Ctrl+Tab'],
  'select.toggle': ['Space'],
  'select.toggleDown': ['Insert', 'Shift+ArrowDown'],
  'select.toggleUp': ['Shift+ArrowUp'],
  'select.all': ['Ctrl+A'],
  'select.add': ['NumpadAdd', 'Ctrl+Shift+A'],
  'select.remove': ['NumpadSubtract'],
  'select.invert': ['NumpadMultiply'],
  'file.view': ['F3'],
  'file.copy': ['F5'],
  'file.move': ['F6'],
  'file.rename': ['F2', 'Shift+F6'],
  'file.mkdir': ['F7'],
  'file.trash': ['F8', 'Delete'],
  'file.multiRename': ['Ctrl+M'],
  'edit.undo': ['Ctrl+Z'],
  'app.palette': ['Ctrl+Shift+P'],
  'app.cmdline': ['Ctrl+E'],
  'app.escape': ['Escape'],
  'view.history': ['Ctrl+H'],
};

const isMac = /Mac/.test(navigator.userAgent);

/** Letters come from the physical key when the layout yields a non-Latin one (Korean on macOS). */
export function chordOf(e: KeyboardEvent): string {
  let key = e.key;
  if (/^Numpad(Add|Subtract|Multiply)$/.test(e.code)) key = e.code;
  else if (key === ' ') key = 'Space';
  else if (/^[a-z]$/i.test(key)) key = key.toUpperCase();
  else if (e.code.startsWith('Key')) key = e.code.slice(3);
  const ctrl = e.ctrlKey || (isMac && e.metaKey);
  return (ctrl ? 'Ctrl+' : '') + (e.altKey ? 'Alt+' : '') + (e.shiftKey ? 'Shift+' : '') + key;
}

export const byChord = new Map(
  Object.entries(keymap).flatMap(([id, chords]) => chords.map((c) => [c, id as CommandId] as const)),
);

const LABELS: Record<string, string> = {
  ArrowUp: '↑', ArrowDown: '↓', PageUp: 'PgUp', PageDown: 'PgDn', Escape: 'Esc', Delete: 'Del',
  NumpadAdd: 'Num +', NumpadSubtract: 'Num -', NumpadMultiply: 'Num *',
};
export const chordLabel = (c: string) => c.replace(/[A-Za-z]+\d*$/, (k) => LABELS[k] ?? k);
export const shortcut = (id: CommandId) => (keymap[id] ?? []).map(chordLabel).join(' / ');

/** Webview shortcuts that would reload, print, search or open browser UI. */
export const isBrowserShortcut = (chord: string) =>
  /^(Ctrl\+|Shift\+|Alt\+)*F([1-9]|10)$/.test(chord) ? chord !== 'Alt+F4' : /^Ctrl\+(Shift\+)?([DFGHJKLMNOPRSTUW]|Tab|[-+=0])$/.test(chord);
