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
`crates/plugins/wit/v0.1.0/plugin.wit` using your language's WIT bindings
generator. For core modules carrying WIT metadata, `cargo xtask plugin-pack`
builds the component and writes its API version.

Each package directory contains `plugin.wasm` and a `plugin.toml` like this one.

```toml
schema-version = 1
version = "1.2.0"

[commands.wrap]
description = "Wrap each selection in delimiters."
selections = true
```

- `schema-version` selects the format of `plugin.toml`. Use `1`.
- `version` is the package's own SemVer release. It can change independently
  of the manifest schema and WIT contract.
- The component carries its WIT API version in a top-level
  `mitos:api-version` WebAssembly custom section. The section payload is the
  UTF-8 SemVer string from the exported `mitos:plugin` WIT package, currently
  `0.1.0`. Packagers that produce components directly must write the same
  section. Mitos selects its bindings from this value.

Existing packages with `api-version = 1` still load untagged components as
WIT API `0.1.0`. To migrate, repack the same guest and replace that manifest
field with `schema-version` and `version`.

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

## Go test diagnostics

The `examples/plugins/go-tests` guest runs the current Go package and annotates
failing assertions, subtests, and build errors with source locations. Build and
package it using the same commands as the earlier example, replacing
`text-tools` with `go-tests` and `mitos_text_tools.wasm` with
`mitos_go_tests.wasm`. Install `plugin.toml` and `plugin.wasm` under
`plugins/go` in your user configuration directory.

Open a saved file in the Go package, [trust the workspace](./workspace-trust.md),
and run `:go.test`. The command runs `go test -json -count=1 -timeout=90s .`
in the file's directory. Mitos shows findings through its regular diagnostics
UI. Set `editor.diagnostics.inline.other-lines` to `"error"` to show failure
messages away from the cursor. Findings for other files in the package appear
when you open them, provided their saved contents are still current. Edits
clear that buffer's test findings. The next run or plugin reload clears the
previous report.

Tool plugins declare a fixed executable and argument list in
`[commands.<name>.process]`. Mitos runs the tool without a shell in the saved
file's directory and passes bounded output to the component's `tool-results`
interface. Diagnostic locations use one-based lines and optional one-based
UTF-8 byte columns. Each location must refer to a file in the tool's directory.

## Flash-style motions

The `examples/plugins/flash` guest extends the selection to labelled character
matches on the screen. Build and install it as `plugins/flash` using the example
build steps above. Use `flash` in place of `text-tools` and package
`mitos_flash.wasm`.

```toml
[keys.normal]
f = ":flash.forward"
F = ":flash.backward"
t = ":flash.forward-till"
T = ":flash.backward-till"
```

Add the same mappings to `[keys.select]` to use them in select mode. Type a
search character, then select a label or type another search character to
refine the matches. Backspace removes the last search character. Enter runs
the corresponding line-edge motion, and Escape cancels. With multiple
selections, the command uses the matching built-in character motion.

A command with a `[commands.<name>.motion]` table uses the WIT `motions`
interface. The host supplies the logical viewport lines, cursor position,
label alphabet, and key input. Use character offsets for labels and jump
targets. Mitos applies the motion to the originating selection and clears
labels when the session ends or the view changes.
