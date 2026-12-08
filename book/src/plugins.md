# WASM plugins

Plugins can add WebAssembly commands, tool result analyzers, and interactive
motions. Packages can also contribute themes, language definitions, Tree-sitter
queries, and language server settings. The plugin API is experimental.

## Write a plugin

Compile a component that exports the `commands` interface from
`crates/plugins/wit/plugin.wit`. Use your language's WIT bindings generator.
For core modules carrying WIT metadata, `cargo xtask plugin-pack` and
`wasm-tools component new` produce a component.

A command package contains `plugin.wasm` and a `plugin.toml` like this one.

```toml
api-version = 1

[commands.wrap]
description = "Wrap each selection in delimiters."
selections = true
```

Install the package in the `plugins` directory under your [user configuration
directory](./editor.md) and run `:plugin-reload`. For a directory named
`text-tools`, the command below appears as `:text-tools.wrap` in completion
and the command palette.

The directory prefixes every command name. Directory and command names start
with a lowercase ASCII letter and use lowercase ASCII letters, digits, or
hyphens. `description` supplies the command's help text.

The component's `run` function receives a request with the command's local name,
the arguments parsed using Mitos's [command line syntax](./command-line.md),
and the nonempty selections in document order when `selections = true`.

| Response field | Effect |
| --- | --- |
| `status` | Display a UTF-8 string in the status bar. |
| `replace-selections` | With `selections = true`, return the replacement strings concatenated in `text`, with one UTF-8 byte length per selection in `byte-lengths`. A zero length deletes that selection. |

All replacements are part of one undo group and use the document's line
endings. A guest error, invalid result, or a change to the originating view,
document revision, or selection prevents the edit from being applied.

## Edit a document

Set `buffer = true` on a command and export `buffer-commands` from the
`buffer-plugin` world. The command receives up to 256 KiB of text from the current
document, plus its language and filename when available. Larger documents return
an error before the guest runs. A buffer command uses this snapshot in place of
`selections = true` or a declared process.

Return an edit batch for insertions, replacements, or deletions anywhere in the
snapshot. Use ascending, nonoverlapping half-open ranges in Unicode scalar
offsets. Concatenate the replacement strings and give each edit its UTF-8 byte
length. Use a zero-width range to insert and a zero byte length to delete.
Mitos validates the entire batch before applying it as one undo group with the
document's line endings. Changing the originating view, text, or selection
invalidates a pending result.

## Contribute editor assets

An asset package can use the same `plugin.toml` without shipping a Wasm component.

```toml
api-version = 1

[contributes]
themes = true
languages = true
```

- `themes = true` contributes the TOML themes in `themes/`. Select an installed
  theme using its filename stem in your editor configuration.
- `languages = true` contributes `[[language]]` and `[language-server.<name>]`
  entries from the package's `languages.toml`. Tree-sitter queries go in
  `queries/<language>/` and can use query inheritance. Set `grammar` to an
  existing grammar. Mitos uses the usual language server configuration,
  executable lookup, and workspace trust rules.
- A package can declare both assets and commands. Restart Mitos after installing,
  updating, or removing assets. Use `:plugin-reload` to reload commands.

Language settings merge from built-in defaults, packages, user configuration,
and trusted workspace configuration. The regular theme and query search paths
take priority over package paths. If packages contribute the same name, the
alphabetically first package takes precedence.

## Publish and install a plugin

1. Prepare a directory named for your package. Add `plugin.toml`, any declared
   themes or language files, and `plugin.wasm` if it provides commands.
2. Run `ms --package-plugin path/to/my-plugin my-plugin.tar.gz` and attach the
   resulting archive to a GitHub Release. The archive contains runtime files
   and can be used on any platform supported by the plugin.
3. Download the release archive and run `ms --install-plugin my-plugin.tar.gz`.
   Mitos validates the archive and installs it under the user configuration
   directory. Installing a new archive for the same package updates it.
4. Restart Mitos to pick up asset contributions. For commands, you can run
   `:plugin-reload` in an open editor.

## Develop a plugin

Keep the guest's `Cargo.toml`, `plugin.toml`, and WIT bindings in your plugin
repository. A Rust guest builds as a `cdylib` for `wasm32-unknown-unknown`.
Run `rustup target add wasm32-unknown-unknown` once.

Trust the source workspace with `:workspace-trust`, then run
`:plugin-dev <directory> [package-name]`. Mitos builds, packages, and validates
the guest and loads it into the current session. Run the same command after
editing the source. A failed build leaves the running package available.
The directory name is used unless you pass a package name.

For an installed command package, `:plugin-reload <package-name>` validates and
replaces that package. Other packages keep their instances.

## Context and runnable tools

Use `[commands.<name>.when]` to limit a command to a document language
(`language`, the name from `languages.toml`) and/or a filename suffix
(`file-suffix`). Matching commands appear in completion and the command
palette. Keybindings use the same conditions when invoked.

Tools declare a fixed executable and argument list in
`[commands.<name>.process]`. Mitos runs the executable without a shell in the
saved file's directory after checking workspace trust. It passes bounded
output to the component's `tool-results` interface.

A tool can declare `[commands.<name>.runnable]` with a syntax tag `kind`
(such as `"function"`) and a `name` regular expression. Mitos selects the
innermost matching tag enclosing the cursor and replaces `${runnable}` in
the declared argument list with the tag's name. Mitos expands arguments
individually and leaves their quoting to the process API. An invocation
outside a matching tag reports an error.

Tool diagnostics refer to files in the tool's directory. Use one-based lines
and optional one-based UTF-8 byte columns.

## Report diagnostics

Buffer commands can report diagnostics against their snapshot using half-open
Unicode scalar offsets. A tool analyzer supplies file locations instead. Both
use the WIT `diagnostics` interface and can report errors, warnings, information,
or hints. Use an empty batch to clear that command's previous findings. Omitting
the optional batch on a buffer command leaves its findings in place. A buffer
command can return edits or diagnostics for a given snapshot.

For each batch entry append the filename, if present, followed by its message
to the shared UTF-8 string. Supply the individual byte lengths in the entry.

## Observe document events

A buffer command or a tool without a runnable can subscribe to
`on = ["document-open", "post-save"]` in its manifest entry. Set `when.language`
to select a language. `when.file-suffix` can narrow it further. Document-open
runs when a file is first loaded. Post-save runs after a successful write when
the open buffer still matches what was written.

On an event, a buffer command receives the event name alongside the snapshot
and can report diagnostics. Edits are allowed only on explicit invocations.
A tool uses the event's file and still requires a trusted workspace. Event
runs happen in the background without setting the status bar. Pending runs
for the same document, command, and event coalesce. The queue is bounded and
discards older pending work when full.

## Motions

A `[commands.<name>.motion]` table selects the `motions` interface.
The guest receives the logical viewport, cursor position, label alphabet,
query, and next key, and returns a preview, a jump, a line motion, or cancel.
Use Unicode character offsets. Mitos owns the motion session and clears labels
when it ends or the view changes.

## Loading and limits

Mitos discovers manifests only in the user configuration directory. At
startup, it reports malformed manifests and loads the valid ones. When first
invoked, a worker compiles the component. Subsequent invocations reuse its
instance. `:plugin-reload` without arguments rescans the installed packages and
replaces the full catalog, including any session-only development packages. If a manifest is invalid, the command keeps the previous
catalog and its active instances. A trap resets the affected instance.

The host runs components with Wasmtime and enforces limits on guest memory,
execution fuel, text sizes, and the number of pending invocations. The command
interface has no WASI imports. Guest code runs on blocking workers. Native
compilation can finish in the background after a reload and its result is
discarded.
