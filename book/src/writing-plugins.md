# Write a plugin

> [!WARNING]
> Plugins are experimental. Changes to the plugin API or package format may
> break existing plugins.

A Mitos plugin is a directory with a `plugin.toml` file. Add `plugin.wasm` if
the plugin runs code. A package that only adds editor assets can ship the
manifest and those files.

## Add a command

Start with a directory named for your plugin. In a directory called
`text-tools`, create a `plugin.toml` with `api-version = 1`.

For Rust, add the `mitos-plugin` dependency to your `Cargo.toml`.

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
mitos-plugin = { git = "https://github.com/mitos-editor/mitos" }
```

Pin the dependency to the Mitos revision you are targeting once you have a
working build. This plugin adds `:text-tools.wrap` and wraps the selected
text in brackets.

```rust,ignore
use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("wrap", "Wrap each selection in brackets", |ctx, _args| {
        ctx.transform_selections(|text| format!("[{text}]"))
    });
}

mitos_plugin::export!(setup);
```

Package and command names start with a lowercase ASCII letter and can also
contain digits and hyphens.

The callback receives a `CommandContext` and the positional arguments. Use
`ctx.buffer_info()` to check the language or filename before reading text with
`ctx.buffer_text()`. Mitos only applies edits if the callback succeeds and the
original view, document, and selections are still current.

Mitos runs `setup` when it prepares your package and when it creates a new live
instance. Register the same commands and hooks each time. The editor uses
those registrations to show the commands before it loads the component.
Callbacks can change state they capture from `setup`. That state lasts for the
life of the current plugin instance.

See the [plugin API reference](./plugin-api.md) for the available calls, types,
and events. Other languages can generate bindings directly from WIT.

### Arguments and flags

Declare arguments on the command to get validation, command help and native
completion. This command accepts a file and an optional label. Try
`:text-tools.describe README.md intro --verbose`.

```rust,ignore
use mitos_plugin::{Completion, Plugin};

fn setup(editor: &mut Plugin) {
    editor.command("describe", "Show a file label", |ctx, args| {
        let label = args.get(1).unwrap_or(&args[0]);
        if ctx.flag("verbose") {
            return ctx.message(&format!("{label} ({})", args[0]));
        }
        ctx.message(label)
    })
    .required(("file", Completion::File))
    .optional("label")
    .flag("verbose");
}

mitos_plugin::export!(setup);
```

Each positional takes a name or a name paired with `Completion::File`,
`Completion::Directory`, or `Completion::Buffer`. With no positional declarations
a command accepts any number of arguments. Use `--` before a positional that
starts with a hyphen. Keybindings can also supply `ctx.count()` and
`ctx.register()`. Both return `None` when omitted.

### Work with a snapshot

Every read sees the document as it was when the callback started. Queue one
document operation per callback. A second operation returns an error, including
when you combine an edit with `set_diagnostics`. Propagate errors with `?` to
discard the whole batch. You can also show a message and open a picker.

- `ctx.selection()?` returns all ranges in document order and a zero-based
  `primary` index. Each range has an `anchor` and `head`. Equal endpoints mark
  an empty cursor. `ctx.cursor()?` gives the primary cursor's character offset,
  including for backward selections and multi-character graphemes.
- `ctx.set_selection(&selection)` sets ordered disjoint ranges on grapheme
  boundaries. Mitos applies its usual block cursor rules, expanding an empty
  cursor to the next grapheme when one exists.
- `ctx.selected_texts()?`, `ctx.replace_selections(&texts)` and
  `ctx.transform_selections(...)` work with nonempty ranges only.
- `ctx.edit(&edits)` applies ordered, non-overlapping edits in one undo step.
  Use an empty range to insert and empty text to delete. Supply up to 1024
  edits with up to 256 KiB of replacement text in total.

Offsets count Unicode scalar values from zero. The end of each range is
exclusive. This example surrounds the whole document using two insertions
at offsets in the original text.

```rust,ignore
use mitos_plugin::{Plugin, TextEdit};

fn setup(editor: &mut Plugin) {
    editor.command("bracket", "Bracket the document", |ctx, _| {
        let end = ctx.buffer_text()?.chars().count() as u32;
        ctx.edit(&[TextEdit::new(0..0, "["), TextEdit::new(end..end, "]")])
    });
}

mitos_plugin::export!(setup);
```

## Try it locally

For a Rust plugin, define a `cdylib` target in `Cargo.toml` and install the
build target with `rustup target add wasm32-unknown-unknown`. Open Mitos in the
plugin's workspace, approve it with `:workspace-trust`, then run
`:plugin-dev .`. Mitos builds the plugin and loads its commands and hooks in
the current session. Run the command again after editing the source. If the
build fails, you can still use the previous build.

If you build the component yourself, save it as `plugin.wasm` and
[package and install it](#share-your-plugin). If your compiler produces a core
WebAssembly module with WIT metadata, turn it into a component with
`wasm-tools component new`.

## Add themes or language support

Declare the assets your package ships in `[contributes]` in `plugin.toml`.

```toml
api-version = 1

[contributes]
themes = true
languages = true
```

- Put [theme TOML files](./themes.md) in `themes/`. Users select a theme
  by its filename without `.toml`.
- Put [language definitions and server settings](./languages.md) in
  `languages.toml` and Tree-sitter queries in `queries/<language>/`. Use a
  grammar Mitos already has. Tell users how to install any server executable.

Users' own theme and query files take precedence. User and trusted workspace
language settings can override a package's defaults. Restart Mitos to try
asset changes.

## React to editor events

Use `editor.on` for document events. A language filter runs before the hook
enters the queue. Give the hook a name to keep its diagnostic source stable
when you reorder registrations.

```rust,ignore
use mitos_plugin::{Diagnostic, Event, Plugin};

fn setup(editor: &mut Plugin) {
    editor.on([Event::DocumentOpen, Event::PostSave], |ctx, _event| {
        if ctx.buffer_text()?.trim().is_empty() {
            return ctx.set_diagnostics(&[Diagnostic::warning(0..0, "Expected a JSON value")]);
        }
        ctx.set_diagnostics(&[])
    })
    .name("check-json")
    .language("json");
}

mitos_plugin::export!(setup);
```

Document hooks can read up to 256 KiB of text. `set_diagnostics` replaces the
previous findings for the command or hook. Pass an empty list when a check
finds nothing. A hook attached to several events shares its findings across
those events.

Hooks run in a limited queue. Repeated notifications may be combined, and Mitos
may drop pending notifications when the queue is full. Keep hooks short. If a
plugin is already running a callback, a command from that plugin can report
that it is busy. Run the command again when the callback finishes.

## Run a tool

In a command or document hook, call `ctx.run_process(&["go", "test", "."])`
with an executable on `PATH` followed by its arguments. Mitos runs it from
the saved file's directory in a trusted workspace and returns the exit code
and captured output. To annotate the tool's findings, pass positions for
saved files in that directory to `ctx.set_diagnostics`. Give the file name,
a one-based line and, optionally, a one-based UTF-8 byte column. Use one kind
of location per list, either document ranges or file positions.

File findings appear in workspace diagnostics even before you open the file.
Mitos checks only the files you report. It skips symbolic links, unsaved edits
and files whose modification time is at or after the start of the callback.

By default, `run_process` captures stdout and stderr with a limit of 512 KiB per
stream. Use `run_process_with` with `ProcessOptions` to discard a stream you do
not need. For example, set `stderr: OutputMode::Discard` to skip stderr while
keeping stdout. Discarded streams are returned as empty strings.

To run the test under the cursor, use `ctx.tag_at_cursor("function", "^Test")?`.
A match gives you its `name`, `kind` and character `range`. Use
`ctx.syntax_path(ctx.cursor()?)?` for the named syntax nodes at the cursor,
from innermost to outermost. Without syntax information the tag lookup returns
`None` and the path is empty.

### Start a background process

Register a named workspace hook with
`editor.on_workspace_open("watch", |ctx| ctx.spawn_process(&["my-watcher"]))`.
The process starts in the workspace root.
Mitos starts it after the callback succeeds and the workspace is trusted.
Mitos stops its child process when you leave the workspace, revoke its
execution trust, reload the plugin, or exit the editor.

Mitos discards stdout and stderr from background processes. Workspace hooks
can read the workspace root and queue background processes.

## Open a picker

For a fixed list use `ctx.pick`. Mitos filters the choices locally and applies
the selected action. File targets must be existing files inside the workspace.
Supply a relative path and optionally a one-based line number.

```rust,ignore
use mitos_plugin::{PickerAction, PickerItem, Plugin};

fn setup(editor: &mut Plugin) {
    editor.command("docs", "Jump to documentation", |ctx, _| {
        ctx.pick("Documentation", [
            (PickerItem::new("start", "Getting started"), PickerAction::open_file("README.md", None)),
            (PickerItem::new("faq", "FAQ"), PickerAction::open_file("docs/faq.md", Some(5))),
        ])
    });
}

mitos_plugin::export!(setup);
```

For dynamic results define search and selection callbacks with `editor.picker` during setup.
Open the picker from a command with `ctx.open_picker`.

```rust,ignore
use mitos_plugin::{PickerAction, PickerItem, Plugin};

fn setup(editor: &mut Plugin) {
    let picker = editor.picker(
        "notes",
        |_ctx, _args, query| {
            let query = query.to_lowercase();
            Ok(["Introduction", "Examples"]
                .into_iter()
                .filter(|note| note.to_lowercase().contains(&query))
                .map(|note| PickerItem::new(note, note))
                .collect())
        },
        |_ctx, _args, id| Ok(Some(PickerAction::Message(format!("Picked {id}")))),
    );
    editor.command("browse", "Browse notes", move |ctx, args| {
        ctx.open_picker(&picker, "Notes", args)
    });
}

mitos_plugin::export!(setup);
```

Mitos calls your search function with an empty query when the picker opens and
again after the user edits the search. Return the rows that fit the query.
Search runs off the editor thread, so you can call a tool while Mitos shows
its loading indicator. Picker tools run from the workspace root and require
workspace trust. Mitos cancels outstanding requests when the query changes or
the picker closes.

Use a unique ID for each row. Mitos passes the selected ID back to your
selection callback. Return a status message, a file target, an HTTP or HTTPS link
to open in the browser, or `None` to close the picker.

Use `PickerDetail` to add short labels to a row. A `PickerTone` such as
`Success` or `Warning` lets Mitos colour the label using the active theme.
Include the status in the label text so it also makes sense without colour.

## Share your plugin

Put the manifest, the component if needed, and any declared assets in a
directory named after the package. Run this from your terminal.

```sh
ms --package-plugin path/to/text-tools text-tools.tar.gz
```

Attach the archive to a release and link to it from your plugin's README.
Include the commands or themes it adds and any programs users need to
install. Users can follow the [installation guide](./plugins.md) to add or
update it. The installer records the commands and hooks so Mitos can load the
component when it has work to do.
