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

The callback receives the command arguments and can ask Mitos for the current
selections or document. Use `ctx.buffer_info()` to check the language or
filename before reading text with `ctx.buffer_text()`. Mitos applies selection
replacements as one undo step if the command succeeds and the original view,
text, and selections are still current.

Mitos runs `setup` when it prepares your package and when it creates a new live
instance. Register the same commands and hooks each time. The editor uses
those registrations to show the commands before it loads the component.
Callbacks can change state they capture from `setup`. That state lasts for the
life of the current plugin instance.

See the [plugin API reference](./plugin-api.md) for the available calls, types,
and events. Other languages can generate bindings directly from WIT.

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

Add event callbacks in `setup` with `editor.on`. Check the document in the
callback if a hook applies to a particular language.

```rust,ignore
use mitos_plugin::{Diagnostic, Event, Location, Plugin, Range, Severity};

fn setup(editor: &mut Plugin) {
    editor.on([Event::DocumentOpen, Event::PostSave], |ctx, _event| {
        let Some(info) = ctx.buffer_info() else {
            return Ok(());
        };
        if info.language.as_deref() != Some("json") {
            return Ok(());
        }
        let Ok(text) = ctx.buffer_text() else {
            return Ok(());
        };
        if !text.is_empty() && text.trim().is_empty() {
            return ctx.set_diagnostics(&[Diagnostic {
                location: Location::Document(Range { start: 0, end: 0 }),
                severity: Severity::Warning,
                message: "Expected a JSON value".into(),
            }]);
        }
        ctx.set_diagnostics(&[])
    });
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

For a command like “run the test under the cursor,” call `ctx.find_runnable`
with a syntax tag kind and a name pattern. Use the returned name to build the
process arguments.

### Start a background process

Register a `WorkspaceOpen` hook with `editor.on`, then use
`ctx.spawn_process` with the executable followed by its arguments to queue
a program to start from the workspace root.
Mitos starts it after the callback succeeds and the workspace is trusted.
Mitos stops its child process when you leave the workspace, revoke its
execution trust, reload the plugin, or exit the editor.

Mitos discards stdout and stderr from background processes. Use `run_process`
when your callback needs to read a tool's output.

## Open a picker

Define the search and selection callbacks with `editor.picker` during setup.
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
                .map(|note| PickerItem {
                    id: note.into(),
                    label: note.into(),
                    details: Vec::new(),
                })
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
selection callback. Return a status message, an HTTP or HTTPS link to open in
the browser, or `None` to close the picker.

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
