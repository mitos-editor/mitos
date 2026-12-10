# Write a plugin

> [!WARNING]
> Plugins are experimental. Changes to the plugin API or package format may
> break existing plugins.

A Mitos plugin is a directory with a `plugin.toml` file. Add `plugin.wasm` if
the plugin runs code. A package that only adds editor assets can ship the
manifest and those files.

## Add a command

Start with a directory named for your plugin. In a directory called
`text-tools`, this `plugin.toml` registers `:text-tools.wrap`.

```toml
api-version = 1

[commands.wrap]
description = "Wrap each selection in delimiters."
selections = true
```

Package and command names start with a lowercase ASCII letter and can also
contain digits and hyphens. The description appears in command help. To show a
command only in certain files, set `language`, `file-suffix`, or both in its
`[commands.<name>.when]` table.

Use the [plugin WIT interface](https://github.com/mitos-editor/mitos/blob/main/crates/plugins/wit/plugin.wit)
to generate bindings and build a WebAssembly component. This example exports
`commands` from the `plugin` world. The component receives the command name,
its arguments, and, with `selections = true`, the nonempty selections in
document order. It can return a status message and one replacement per
selection. Mitos applies the replacements together so the user can undo them
in one step.

## Try it locally

For a Rust plugin, define a `cdylib` target in `Cargo.toml` and install the
build target with `rustup target add wasm32-unknown-unknown`. Open Mitos in the
plugin's workspace, approve it with `:workspace-trust`, then run
`:plugin-dev .`. This builds and loads the command for the current session.
Run it again after editing the source. If the build fails, you can still use
the previous build.

If you already have a component, put it in the package as `plugin.wasm` and
place the package in the `plugins/` folder in your
[Mitos configuration directory](./editor.md). Run `:plugin-reload text-tools`
to load just that package. If your compiler produces a core WebAssembly module
with WIT metadata, turn it into a component with `wasm-tools component new`.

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

Set `buffer = true` and export `buffer-commands` to work with the whole
document. Mitos passes up to 256 KiB of text plus the language and filename
when available. A buffer command can return text edits or diagnostics for
that text. Mitos applies edits as one undo step if the same view, text, and
selection are still active.

To check a document automatically, add `on = ["document-open", "post-save"]`
to the command and set `when.language` to the language to check. You can
subscribe to either event on its own. Automatic runs can report diagnostics.
A user must invoke a command explicitly for it to edit text. To clear findings
from an earlier run, return an empty diagnostics batch.

## Run a tool

Declare the executable and arguments in `[commands.<name>.process]`. Mitos
runs the tool from the saved file's directory in a trusted workspace. Export
`tool-results` to turn the tool's output into a status message and diagnostics
for files. File paths in those diagnostics are relative to the tool's working
directory.

For a command like “run the test under the cursor,” add a
`[commands.<name>.runnable]` table with a syntax tag `kind` and a `name`
regular expression. Use `${runnable}` as a placeholder in the arguments.
Mitos substitutes the name of the innermost matching tag around the cursor.
A tool without a runnable can also run on document-open or post-save.

## Share your plugin

Put the manifest, the component if needed, and any declared assets in a
directory named after the package. Run this from your terminal.

```sh
ms --package-plugin path/to/text-tools text-tools.tar.gz
```

Attach the archive to a release and link to it from your plugin's README.
Include the commands or themes it adds and any programs users need to
install. Users can follow the [installation guide](./plugins.md) to add or
update it.
