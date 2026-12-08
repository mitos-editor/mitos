# WASM plugins

Plugins can add WebAssembly commands and contribute themes, language definitions,
Tree-sitter queries, and language server settings. The plugin API is experimental.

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

## Loading and limits

Mitos discovers manifests only in the user configuration directory. At
startup, it reports malformed manifests and loads the valid ones. When first
invoked, a worker compiles the component. Subsequent invocations reuse its
instance. `:plugin-reload` rescans the directory and discards the old instances
and pending results. If a manifest is invalid, the command keeps the previous
catalog and its active instances. A trap resets the affected instance.

The host runs components with Wasmtime and enforces limits on guest memory,
execution fuel, text sizes, and the number of pending invocations. The command
interface has no WASI imports. Guest code runs on blocking workers. Native
compilation can finish in the background after a reload and its result is
discarded.
