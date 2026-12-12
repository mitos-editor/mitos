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

Generate bindings from the [plugin WIT interface](https://github.com/mitos-editor/mitos/blob/main/crates/plugins/wit/plugin.wit)
and build a WebAssembly component. For a text command, use the `plugin` world.

Implement the component's `registration.register` hook. Mitos calls it when
preparing the package. Call `register-command` once for each command you
want to add. This Rust example registers `:text-tools.wrap`.

```rust,ignore
use exports::mitos::plugin::registration;
use mitos::plugin::command_registry::{register_command, Action, Command};

impl registration::Guest for TextTools {
    fn register() {
        register_command(&Command {
            name: "wrap".into(),
            description: "Wrap each selection in delimiters.".into(),
            action: Action::Selections,
            when: None,
            on: vec![],
        });
    }
}
```

Use `plain` for a command that needs no text. Package and command names start
with a lowercase ASCII letter and can also contain digits and hyphens.

Use the command's `when` field to control where it appears. Supply a language,
a filename suffix, or both. Mitos uses the description and these conditions
for command help and completion.

Implement the `commands.run` callback to handle the command. It receives the
command name, its arguments, and, for the `selections` action, the nonempty
selections in document order. It can return a status message and one
replacement per selection. Mitos applies the replacements together so the
user can undo them in one step.

## Try it locally

For a Rust plugin, define a `cdylib` target in `Cargo.toml` and install the
build target with `rustup target add wasm32-unknown-unknown`. Open Mitos in the
plugin's workspace, approve it with `:workspace-trust`, then run
`:plugin-dev .`. Mitos builds the component and loads the commands it
registers into the current session. Run it again after editing the source. If
the build fails, you can still use the previous build.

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

## Edit or check a document

Use the `buffer` action and export `buffer-commands` to work with the whole
document. Mitos passes up to 256 KiB of text plus the language and filename
when available. A buffer command can return text edits or diagnostics for
that text. Mitos applies edits as one undo step if the same view, text, and
selection are still active.

To check a document automatically, list `document-open`, `post-save`, or both
in the command's `on` field and set its language in `when`. Automatic runs can
report diagnostics. A user must invoke a command explicitly for it to edit
text. To clear findings from an earlier run, return an empty diagnostics batch.

## Run a tool

Register the command with the `tool` action and use the `tool-plugin` world.
Implement `tool-commands.run` to decide what to run. Mitos passes the command
name and any arguments the user supplied.

Call the host's `run-process` function with an executable on `PATH` and an
argument list. Mitos runs it directly from the saved file's directory in a
trusted workspace and returns the exit code and captured output. The editor
limits output and run time. Return a status message and any diagnostics.
File paths in diagnostics are relative to the tool's working directory.

For a command like “run the test under the cursor,” call `find-runnable` with
a syntax tag kind and a name pattern. Use the returned name to build the
process arguments. Tool commands can also run on document-open or post-save.
Those events have no cursor context.

## Share your plugin

Put the manifest, the component if needed, and any declared assets in a
directory named after the package. Run this from your terminal.

```sh
ms --package-plugin path/to/text-tools text-tools.tar.gz
```

Attach the archive to a release and link to it from your plugin's README.
Include the commands or themes it adds and any programs users need to
install. Users can follow the [installation guide](./plugins.md) to add or
update it. The installer runs the registration hook and validates the commands
once, so Mitos can show the commands at startup and load the component when
it has work to do.
