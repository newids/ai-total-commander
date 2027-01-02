# Commander AI (GPUI)

The desktop app. `crates/core` does everything on disk; this crate is the window. The behaviour
follows the Svelte app in `apps/desktop/src`.

| Path | Contents |
| --- | --- |
| `app.rs` | `Commander`: the state, panes, tabs, focus, key handling, running commands |
| `flow.rs` | From a plan to its result, and recovery at startup. The only code that calls `Engine::execute_until` or `undo_until` |
| `commands.rs`, `keymap.rs` | The command registry; key chords as text |
| `features/*.rs` | One file per feature |
| `ui/` | `modal` (dialogs), `input`, `widgets`, `list` (virtualized), `picker` (search and choose) |
| `dialogs/` | Dialogs of the operation flow |
| `views/` | Drawing of the main window |
| `state/` | `tab` (listing, sort, filter, selection), `preview` (plan preview), `saved` (settings) |
| `plan.rs`, `paths.rs`, `matching.rs`, `sort.rs`, `format.rs` | Logic without a window, unit tested |
| `i18n.rs`, `theme.rs`, `icons.rs` | Texts, colours, icons |

Settings (`ui.json`) and the journal are in `dev.commanderai.gpui` in the user's application data
folder. `COMMANDER_DATA_DIR` overrides that for tests.

## Planned: modular panes

The next work replaces the fixed two panes by panes that can be shown and hidden. `UI_UX_설계계획.md`
in the repository root is the design; sections 3.5 and 9.1 of `Commander-AI-최종기획서.md` list the
open decisions and the order. None of it is built yet. What the present code assumes:

- `other()` is `1 - active`, and `flow.rs::transfer` sends files there even if that pane were hidden.
  With one visible list, F5 and F6 have to ask for the target folder first.
- `submit` with `preview`, and `features/multi_rename.rs`, draw the plan in the other pane. That slot
  has to open while a plan is shown.
- `Commander::preview` and `state/preview.rs` are the plan preview. Call the file preview something
  else, e.g. `file_preview`.
- `resizing` holds only a column. Pane edges need their own case.

## Features

A feature owns its file in `src/features/` and exports `COMMANDS`. The registry already includes
all four files; the keys, the F-key bar, the command line and the palette read the registry.

```rust
pub const COMMANDS: &[Command] =
    &[Command::new("file.view", ("보기", "View"), &["F3"], open)];

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) { ... }
```

`.list()`: only while the file list has the focus. `.safe()`: also during a plan preview. `.dev()`:
found only by typing. To add a fifth feature, add its module to `features/mod.rs` and its `COMMANDS`
to the list in `commands.rs`.

### What `Commander` offers

- State: `tab()`, `tab_mut()`, `panes[side]`, `active`, `other()`. On a tab: `path`, `listing`,
  `entries()`, `current()` (under the cursor), `targets()` (selection, or the entry under the cursor).
- `say(text, bad, cx)` writes to the status line. `cursor_to(name, cx)`.
- `refresh(side, focus_name, cx)`, `refresh_all(focus_name, cx)`, `load(side, path, focus_name, cx)`
  return tasks: `.detach()` or await them, because dropping one cancels it.
- `submit(plan, Submit { preview, side, on_cancel }, window, cx)` runs a plan through the standard
  flow: validate, preview or confirm, execute with progress, report, reload. Build plans with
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
