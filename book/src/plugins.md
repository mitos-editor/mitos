# WASM plugins

WebAssembly plugins can add commands that display a status message, transform
selected text, or do both. The plugin API is experimental.

## Try the example

The repository includes a Rust guest in `examples/plugins/text-tools`. From the
repository root, build the guest and package it as a WebAssembly component.

```sh
rustup target add wasm32-unknown-unknown
cargo build --locked --release --target wasm32-unknown-unknown \
  --manifest-path examples/plugins/text-tools/Cargo.toml
cargo xtask plugin-pack \
  examples/plugins/text-tools/target/wasm32-unknown-unknown/release/mitos_text_tools.wasm \
  examples/plugins/text-tools/target/plugin.wasm
```

Copy the example's `plugin.toml` and the generated `target/plugin.wasm` to
`plugins/text-tools` inside your [user configuration directory](./editor.md).
Run `:plugin-reload`, select some text, and run `:text-tools.wrap '(' ')'`.

The command also appears in `:` completion and the command palette. To bind it
to a key, add an entry to your existing `[keys.normal]` table in `config.toml`.

```toml
[keys.normal]
"C-g" = ":text-tools.wrap '(' ')'"
```

## Write a plugin

Compile a component that exports the `commands` interface from
`crates/plugins/wit/plugin.wit`. Use your language's WIT bindings generator.
For core modules carrying WIT metadata, `cargo xtask plugin-pack` and
`wasm-tools component new` produce a component.

Each package directory contains `plugin.wasm` and a `plugin.toml` like this one.

```toml
api-version = 1

[commands.wrap]
description = "Wrap each selection in delimiters."
selections = true
```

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
