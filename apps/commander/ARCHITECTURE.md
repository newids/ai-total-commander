# Commander AI (GPUI)

The desktop app. `crates/core` does everything on disk; this crate is the window. The behaviour
follows the Svelte app in `apps/desktop/src`.

| Path | Contents |
| --- | --- |
| `app.rs` | `Commander`: the state, panes, tabs, focus, key handling, running commands |
| `flow.rs` | From a plan to the queue, and recovery at startup. The only code that makes a job from a plan |
| `features/queue.rs`, `state/queue.rs` | Runs the jobs and shows them; which job may run when. The only code that calls `Engine::execute_until` or `undo_until` |
| `features/viewer/` | F3: `text`, `hex` and pictures. Reads through `cmdr_core::FileBytes`, only what is near the view |
| `commands.rs`, `keymap.rs` | The command registry; key chords as text |
| `features/*.rs` | One file per feature |
| `ui/` | `modal` (dialogs), `input`, `widgets`, `list` (virtualized), `scrollbar` (for views that hold only a part), `picker` (search and choose) |
| `dialogs/` | Dialogs of the operation flow |
| `views/` | Drawing of the main window |
| `state/` | `tab` (listing, sort, filter, selection), `preview` (plan preview), `saved` (settings), `layout`, `tree`, `file_preview` |
| `plan.rs`, `paths.rs`, `matching.rs`, `sort.rs`, `format.rs` | Logic without a window, unit tested |
| `i18n.rs`, `icons.rs` | Texts, icons |
| `theme.rs`, `theme/load.rs`, `../themes/*.json` | The palette in use; reading colour themes; the built-in ones |

Settings (`ui.json`) and the journal are in `dev.commanderai.gpui` in the user's application data
folder. `COMMANDER_DATA_DIR` overrides that for tests.

## Modular panes

`UI_UX_설계계획.md` in the repository root is the design, `UI_UX_프로토타입_검토.md` what trying a
prototype showed. A new installation starts with one list and the preview. `Layout::modular` is off
only for people who chose the two panes of before (`layout.classic`).

`Layout` is what the person asked for, `Shown` what the window has room for. `Forced` marks panes
opened by hand although they would fold; `measure_panes` drops a mark once it makes no difference.

- `state/layout.rs`: the saved `Layout` and the rules for what fits (`Layout::shown`), unit tested.
- `features/layout.rs`: the commands, `Panels` (what is not saved), and `Commander::follow`, which
  runs after every change and brings the tree, the preview and the linked list up to date.
- `state/tree.rs`, `state/file_preview.rs`: the folder tree and the file preview. `Commander::preview`
  and `state/preview.rs` are the *plan* preview.
- `views/nav.rs`, `views/preview_pane.rs`: drawing. `views/mod.rs` puts the panes together.
- The second place shows one of two lists: the independent one, or the linked one
  (`is_linked(side)`), which shows the folder under the cursor of the first. Meanwhile the
  independent list waits in `panels.parked`, and that is what gets saved.
- Never send files to `other()` without `has_target()`: the other list may be hidden or linked.
  `transfer` then asks for the folder.
- In the tree view a tab's entries include those of opened folders, so `targets()` may span folders.
  A feature that needs one folder calls `one_folder`.

## Archives and search

- `list_dir` and the preview functions of the core accept paths that lead into a ZIP file. The list
  then has `Listing::archive` (`Tab::archive()`). Nothing else understands such paths: use
  `tree_folder()` where a real folder is needed.
- `OpKind::Extract` and `OpKind::Pack` go through `submit` like every other operation. Extraction is
  one operation per item, packing one per archive; both can be undone.
- Commands that would change something are refused inside an archive, in `run`, by the list
  `features/archive.rs::REFUSED`. Add new changing commands there.
- `features/search.rs` runs `cmdr_core::search` on a background thread and takes over new results
  every 100 ms. They are sorted at the end, unless the person has moved the cursor by then. The
  dialog stays in `Commander::search`, so its results are there when it is opened again.

## Comparing folders

- `cmdr_core::compare` walks two folders and returns pairs; it changes nothing. A folder on one side only
  is one pair, a stopped comparison returns nothing, and a folder that cannot be read is `Unknown`
  rather than empty.
- `state/compare.rs` proposes an action for each pair and turns the chosen ones into operations: the
  old item goes to the trash, then the new one is copied to its place. `features/compare.rs` is the
  dialog and hands the plan to `submit`.
- The engine keeps the two together. A trash operation whose replacement has a conflict does not run
  (`not_replaced`), an item whose replacement fails is restored, and the preview excludes both or none.

## Keys of the person

- `commands::custom_keys` maps chords to command ids and goes before the keys in the registry. It is
  saved as `keys` in `ui.json`. Ask `Command::chords` or `shortcut` for the keys to show, never
  `Command::keys`. Texts name a key as `{command.id}` and go through `commands::with_keys`.
- `state/wincmd.rs` reads wincmd.ini: the sections, other files they are kept in, the names of keys and
  commands, and the directory menu. It is pure apart from reading and has the tests.
  `features/wincmd.rs` is the dialog. The names of commands were checked against published copies of
  TOTALCMD.INC; those without an exact counterpart are left out.

## Colour themes

A theme is a VS Code colour theme file. `theme/load.rs` maps its keys to the twenty colours of
`Palette`, derives what is missing and corrects what would be unreadable; keys `commander.*` are
exact. The settings hold one theme for light and one for dark (`themes`) and which is due (`theme`).
`Commander::apply_theme` is the only place that changes the palette; `theme_try` is the theme under
the cursor of the dialog. User files are in `themes` in the data folder, read again when the window
becomes active. A test checks the contrast of every built-in theme.

## AI

`crates/ai` has no window and no access to files beyond checking which folders exist.

- `address.rs`: where a request may go. https, or http on this computer and the local network; a key
  never over http to another computer; offline mode means this computer only. `Client` checks this
  for every request.
- `client.rs`, `wire.rs`: one blocking call for all providers: streaming, cancelling, two retries for
  429 and 5xx, no redirects. Plain HTTP and not the SDKs of the providers, so that these rules hold
  for all of them in one place.
- `keys.rs`: the credential store of the system. A key belongs to an origin, so changing the address
  never sends it elsewhere.
- `tidy.rs`: a tidy-up plan. Items are numbered, and the answer refers to the numbers. It
  becomes a plan with origin `Ai` whose scope is the open folders; the engine checks it like any other.
- `select.rs`: a sentence becomes `Conditions`. Only the sentence and the date are sent, no names.
- `rename.rs`: a sentence and up to 20 names become a `Rule` for the multi-rename dialog.
- `documents.rs`: a question or a summary about up to 10 selected documents, whose text is sent. The
  document markers carry a random code; quotes are compared with the text that was sent.
- `log.rs`: what was sent when, without contents.

In the app: `state/ai.rs` (settings, error texts), `features/ai.rs` (the flow), `dialogs/ai_settings.rs`,
`dialogs/ai_ask.rs` (the request), `dialogs/ai_send.rs` (consent, waiting). No model is built in as a default: the person picks one from
the list of the provider. To add a task, add it to `Task`, `Work` and `Answer` in `features/ai.rs`:
a `Request` with a schema, what is sent in words (`Work::facts`), and where the answer is shown.
Nothing may be sent without `ConsentDialog` or change files without `submit`.

Conditions (`state/conditions.rs`, `features/conditions.rs`) work without AI. `Tab::only` is a filter
beside the quick filter; both apply together, and it ends when the tab goes to another folder.

## Finding by meaning

`crates/index` keeps `meaning.db`: the folders a person added, the passages of their documents and one
vector for each passage. It has no window. `Index::scan` reads and sends nothing; `Index::send` sends
through `Client::embed`; `Index::search` compares in one pass over all vectors. Each vector carries the
name of its server and model (`embed::space`), because vectors of different models cannot be compared.
A model that runs inside the app later only has to produce vectors under a name of its own.

`features/meaning.rs` has the search dialog and the job (scan, consent, send), which goes on when the
dialogs are closed. `dialogs/index_folders.rs` manages the folders. This and questions
about documents are the only features that send the contents of files. Unless the server is on this computer, `ConsentDialog` comes before every
transfer, and only while the folder dialog is in front.

Parsers of document formats may panic or never end, and the release build aborts on a panic. So
`state/reader.rs` starts the app itself with `--read-text FILE`, which `main` handles before any window
opens. Add a format in `crates/index/src/read.rs`.

## Rules

`state/rules.rs` has the format (`rules.json`), running (`sort`) and making steps from a plan
(`from_plan`). No AI takes part. A rule only makes a plan with origin `User`, which is always shown in
the preview. Rename presets are the `Spec` of the multi-rename dialog and open that dialog.

## Agents of other programs

`crates/mcp` is an MCP server over stdio; `main` starts it for `--mcp` before any window opens. It is a
process of the agent, and has no tool that changes files. It and the app share the folder `mcp` in the
data folder: `settings.json` (written by the app), `plans/ID.json` (by the server) and `plans/ID.state`
(by the app), and `record.jsonl`. `guard.rs` is the only way from a path of an agent to a file.

`features/agents.rs` looks for new plans every second while a folder is connected. `app.lock` decides
which window does. The engine checks a plan before the person sees it. A plan never opens by itself,
because a key meant for the list could approve it. `queue.rs` reports the result to the agent.

## Features

A feature owns its file in `src/features/` and exports `COMMANDS`. The registry already includes
all of them; the keys, the F-key bar, the command line and the palette read the registry.

```rust
pub const COMMANDS: &[Command] =
    &[Command::new("file.view", ("보기", "View"), &["F3"], open)];

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) { ... }
```

`.list()`: only while the file list has the focus. `.safe()`: also during a plan preview. `.dev()`:
found only by typing. To add a feature, add its module to `features/mod.rs` and its `COMMANDS`
to the list in `commands.rs`.

### What `Commander` offers

- State: `tab()`, `tab_mut()`, `panes[side]`, `active`, `other()`. On a tab: `path`, `listing`,
  `entries()`, `current()` (under the cursor), `targets()` (selection, or the entry under the cursor).
- `say(text, bad, cx)` writes to the status line. `cursor_to(name, cx)`.
- `refresh(side, focus_name, cx)`, `refresh_all(focus_name, cx)`, `load(side, path, focus_name, cx)`
  return tasks: `.detach()` or await them, because dropping one cancels it.
- `submit(plan, Submit { preview, side, on_cancel, note }, window, cx)` runs a plan through the standard
  flow: validate, preview or confirm, put it in the queue, which runs it, reports and reloads. Build plans with
  `plan::{op, user_plan, describe}`.
- `validate(&plan, cx)`, `history(limit, cx)`, `undo(batch, window, cx)`, `ask(...)`.
- `engine()` gives the `Arc<Engine>`. Read with it; change files only through `submit` and `undo`.
- `run(id, window, cx)` runs a command. `commands::search(query, literal)` finds them.
- Background work: `cx.background_spawn(async move { ... })`, then `cx.spawn_in(window, ...)` to
  await it and update the entity.

### Dialogs

Implement `ui::modal::Modal` and `EventEmitter<DismissEvent>`, then
`app.open_modal(window, cx, |window, cx| MyDialog::new(..))`.

- `frame` (title, width, height, side), `stops` (Tab order), `body`, `footer`, `key`.
- The host keeps the focus inside, handles Tab, Escape and the close button, and gives the focus
  back. A dialog closes itself with `cx.emit(DismissEvent)`.
- `key` gets what the focused field or button left over. Return true only for keys you used:
  stopping any other key loses the character it types.
- A text input swallows the Enter or Escape that ends an input-method composition, so `key` never
  sees those. Do not handle Enter in `capture_key_down`.
- To reach the app from a dialog: `Commander::handle(cx).update(cx, |app, cx| ...)`. Not in the
  closure given to `open_modal`, where the app is already borrowed: pass data in instead.
- To close and then act on the app, emit `DismissEvent` first and act in `window.defer`.

### Parts

- `TextInput::new(label_key, placeholder_key, window, cx)`; `text()`, `set_text()`, `focus`. It emits
  `InputChanged`, also during a composition. Draw it with `widgets::field(&input, window, cx)`.
- `button`, `checkbox` (they need a `FocusHandle` that is also in `stops`), `icon_button`, `cut`.
- `virtual_list(id, count, &list_state, rows)` with a `ListState` kept in the dialog; every row is
  `ROW` high. `ListState::reveal(ix)`, `page_rows()`.
- `Picker::new(title, placeholder_key, search, pick, window, cx)`: a search field over a list.

### Texts and colours

`t("key")`, `tf("key", &[("n", 3.into())])`; a test fails for keys that are not in the table. The
texts of the Svelte dialogs are there already. For new texts of one feature use
`pick("한국어", "English")` in its file. Colours come from `theme()`; read them while drawing, because
the theme can change.
