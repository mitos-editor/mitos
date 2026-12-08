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

fn init(editor: &mut Plugin) {
    editor.command("wrap", "Wrap each selection in brackets", |ctx, _args| {
        let selections = ctx.selections()?;
        for (index, text) in selections.iter().enumerate() {
            ctx.replace_selection(index, &format!("[{text}]"))?;
        }
        ctx.message(&format!("Wrapped {} selections", selections.len()))
    });
}

mitos_plugin::export!(init);
```

Package and command names start with a lowercase ASCII letter and can also
contain digits and hyphens.

The callback receives the command arguments and can ask Mitos for the current
selections or a snapshot of the document. If a command requires a particular
language or filename, check it in the callback. Mitos applies replacements
together as one undo step if the command succeeds and the original view, text,
and selections are still current.

Mitos runs `init` when it prepares your package and when it creates a new live
instance. Register the same commands and hooks each time. The editor uses
those registrations to show the commands before it loads the component.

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

Add event callbacks in `init` with `editor.on`. Check the document in the
callback if a hook applies to a particular language.

```rust,ignore
use mitos_plugin::{Diagnostic, Event, Location, Plugin, Range, Severity};

fn init(editor: &mut Plugin) {
    editor.on([Event::DocumentOpen, Event::PostSave], |ctx, _event| {
        let Ok(buffer) = ctx.buffer() else {
            return Ok(());
        };
        if buffer.language.as_deref() != Some("json") {
            return Ok(());
        }
        if !buffer.text.is_empty() && buffer.text.trim().is_empty() {
            return ctx.report_diagnostic(&Diagnostic {
                location: Location::Document(Range { start: 0, end: 0 }),
                severity: Severity::Warning,
                message: "Expected a JSON value".into(),
            });
        }
        ctx.clear_diagnostics()
    });
}

mitos_plugin::export!(init);
```

Document hooks can read up to 256 KiB of text and report diagnostics. A hook
attached to several events uses the same diagnostic source for all of them.

Hooks run in a limited queue. Repeated notifications may be combined, and Mitos
may drop pending notifications when the queue is full. Keep hooks short. If a
plugin is already running a callback, a command from that plugin can report
that it is busy. Run the command again when the callback finishes.

## Run a tool

In a command or document hook, call `ctx.run_process` with an executable on
`PATH` and its arguments. Mitos runs it directly from the saved file's
directory in a trusted workspace and returns the exit code and captured
output. To annotate the tool's findings, report file positions relative to
the directory it ran in. Report either document ranges or file positions
in each run.

For a command like “run the test under the cursor,” call `ctx.find_runnable`
with a syntax tag kind and a name pattern. Use the returned name to build the
process arguments.

### Start a background process

Register a `WorkspaceOpen` hook with `editor.on`, then use
`ctx.spawn_process` to queue a program to start from the workspace root.
Mitos starts it after the callback succeeds and the workspace is trusted.
Mitos stops its child process when you leave the workspace, revoke its
execution trust, reload the plugin, or exit the editor.

Mitos limits concurrent processes and captured output. Use `run_process`
when your callback needs to read a tool's output.

## Add a motion

Use the `motion-plugin` world. Call `register-motion` in the registration
hook and implement the `motions.step` callback. A motion can show jump labels, respond as the user types, and move the cursor
or extend the selection. Positions use Unicode character offsets. Mitos
clears the labels when the motion ends or the user changes views.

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
