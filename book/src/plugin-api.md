# Plugin API

For a working Rust project, start with [Write a plugin](./writing-plugins.md).
See [Plugin examples](./plugin-examples.md) for commands, file checks, pickers,
and external tools.

## Compatibility

Run `ms --health --summary` and look for **plugin API**. The Rust SDK
(`mitos-plugin`) and the WebAssembly interface (WIT) share that version.
The editor has its own version.

While the API is experimental, patch releases keep the same interface.
For example, a plugin built with SDK `0.2.1` works with API `0.2.0` and
vice versa. A change from `0.2` to `0.3` requires a new build. Update your
[SDK dependency](./writing-plugins.md#create-the-project) or regenerate
bindings from the matching WIT file, then rebuild and reinstall the plugin.

`manifest-version = 1` describes the format of `plugin.toml`. Keep it when
you update the SDK. Mitos also accepts the earlier spelling `api-version = 1`.
Plugins that only provide themes or language definitions don't need to match
the WebAssembly API version.

## Rust callbacks

Use `setup` to tell Mitos which commands and hooks your plugin provides.
Register the same names each time. Read the document, run tools, or edit text
in the functions that Mitos calls later. Each function receives a context
(`ctx`) with the operations it can use.

| Register with | Context | What you can do |
| --- | --- | --- |
| `editor.command` | `&CommandContext` | Read and edit text, change selections, inspect syntax, run tools, report diagnostics, show a message, or open a picker |
| `editor.on` | `&DocumentContext` | Read the file being opened or saved, run tools, or report diagnostics |
| `editor.on_workspace_open` | `&WorkspaceContext` | Start a background process |
| `editor.picker` | `&PickerContext` | Run tools, return matching rows, or choose an action |

All four can call `ctx.workspace_root()?`. Run `cargo doc --open` in your
Rust project to browse the SDK.

Use a unique name for each command and hook. A hook can listen to several
events, for example `[Event::DocumentOpen, Event::PostSave]`. Use `.name("check")`
to give it a stable name and `.language("json")` to limit it to one language.
Keep hooks short. Mitos may combine or skip events if it falls behind.
If a command reports that the plugin is busy, try again when the hook finishes.

## Command arguments

| Method | Effect |
| --- | --- |
| `.required("name")` | Require one positional argument |
| `.optional("name")` | Accept another argument after the required ones |
| `.required(("path", Completion::File))` | Complete file paths for this argument |
| `.flag("verbose")` | Accept `--verbose` and expose it through `ctx.flag("verbose")` |
| `ctx.count()`, `ctx.register()` | Read the count or register supplied with a keybinding, or `None` if omitted |

Use `Completion::File`, `Completion::Directory`, or `Completion::Buffer` with
either `required` or `optional`. With no positional arguments declared, Mitos
accepts any number. The second argument to a command, `args`, contains the
positional values in order.

## Text and selections

Reads see the text and selections from the start of the command or hook.
Use **one** of `edit`, `set_selection`, `replace_selections`,
`transform_selections`, or `set_diagnostics` per call. A second change returns
an error. Use `?` to pass the error back to Mitos and discard the pending
change. A command can also open one picker and call `ctx.message`. Only the
last message appears.

Mitos applies edits after the command succeeds, provided you're still in the
same view with the same document, text, and selections.

| Method | Result |
| --- | --- |
| `ctx.buffer_info()` | Language and file name, when known |
| `ctx.buffer_text()?` | The whole document, up to 256 KiB |
| `ctx.selection()?` | All ranges in document order, including empty cursors, and the zero-based `primary` index |
| `ctx.cursor()?` | The primary cursor's character offset |
| `ctx.selected_texts()?` | Text of each nonempty selection |
| `ctx.transform_selections(f)` | Apply `f` to each nonempty selection |
| `ctx.replace_selections(&texts)` | Replace each nonempty selection with the corresponding string |
| `ctx.set_selection(&selection)` | Set the ranges and choose the primary one |
| `ctx.edit(&edits)` | Apply a list of `TextEdit` values in one undo step |

Offsets count Unicode scalar values from zero. The end of a text range is
exclusive. For example, `1..2` in `aéz` covers `é`. An empty edit range inserts
text. An empty replacement deletes the range.

A selection has an `anchor` and a `head`. If the head comes first, the
selection runs backward. Equal offsets place a cursor. As in normal editing,
a block cursor covers the next grapheme when one exists. Put selection ends
on grapheme boundaries so you don't split a character such as an accented
letter.

Supply up to 1,024 non-overlapping ranges or edits in document order. The
limit for selected text or replacement text is 256 KiB in total.

## Inspect syntax

`ctx.tag_at_cursor("function", "^Test")?` finds the innermost matching
function around the cursor. The second argument is a regular expression
matched against the name. A match gives you the `name`, `kind`, and `range`.

`ctx.syntax_path(ctx.cursor()?)?` returns up to 64 named syntax nodes at the
cursor, starting with the innermost. Each has a `kind` and a `range`.
Without syntax information the tag lookup returns `None` and the path is
empty.

## Diagnostics

Use `Diagnostic::error`, `warning`, `info`, or `hint` with a document range and
a message. `ctx.set_diagnostics(&findings)` replaces the previous results for
that command or hook. Pass `&[]` to clear them. Report up to 256 findings at
once, all using document ranges or all using file positions.

After [running a tool](./plugin-examples.md#run-a-tool), use `Location::File`
with a `FilePosition` for saved files in the tool's working directory. Supply
the file name, a one-based line number, and optionally a one-based UTF-8 byte
column. These findings appear in workspace diagnostics even for unopened files.
Mitos skips symbolic links, unsaved edits, and files modified at or after
the start of the check.

## Pickers

Use `ctx.pick` for a [fixed list](./plugin-examples.md#open-a-picker) or
`editor.picker` and `ctx.open_picker` for [live search](./plugin-examples.md#search-as-the-user-types).
Pass up to 256 rows with unique IDs. To display extra information, add up to
six `PickerDetail` labels per row. Include the meaning in the label text so
the row makes sense without colour.

| Action | Result |
| --- | --- |
| `PickerAction::Message(text)` | Show a status message |
| `PickerAction::open_file(path, line)` | Open a workspace file, optionally at a one-based line |
| `PickerAction::OpenUrl(url)` | Open an HTTP or HTTPS link without credentials in the browser |

## External programs

[Trust the workspace](./workspace-trust.md) before running a program. Use
`ctx.run_process` for a command, document hook, or picker. Mitos captures
up to 512 KiB each from standard output and standard error. Exceeding either
limit returns an error. To ignore a stream, use `ctx.run_process_with` and
set the corresponding field in `ProcessOptions` to `OutputMode::Discard`.

To start a watcher in the workspace root, register a workspace hook in `setup`.

```rust,ignore
editor.on_workspace_open("watch", |ctx| ctx.spawn_process(&["my-watcher"]));
```

Replace `my-watcher` with an executable on `PATH`. Mitos runs the hook when
you open a workspace, reload the plugin, or change workspace trust. The
watcher starts only in a trusted workspace. Mitos discards its output and
stops it when you leave the workspace, revoke trust, reload the plugin, or
exit the editor.

## WebAssembly reference

If you're using a language other than Rust, generate bindings from the
[interface file](https://github.com/mitos-editor/mitos/blob/main/crates/plugin-sdk/wit/plugin.wit).
Use the file from the same revision as your editor. Expand an entry below
to see its signature or fields.

{{#include generated/plugin-api.md}}
