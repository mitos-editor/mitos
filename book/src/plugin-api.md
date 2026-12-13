# Plugin API

> [!WARNING]
> The plugin API is experimental. Changes may require rebuilding plugins.

The Rust SDK lets you write one `setup` function. Use `editor.command` to
register commands and `editor.on` to subscribe to events. Mitos calls your
handlers later with a context you can use to read or edit text, run tools,
and report diagnostics. See the [plugin authoring guide](./writing-plugins.md)
for examples.

If you are building without the Rust SDK, generate bindings for `plugin` from
the [WIT file](https://github.com/mitos-editor/mitos/blob/main/crates/plugin-sdk/wit/plugin.wit).
This is the single WebAssembly contract, also called a *world*. The reference
below lists the functions Mitos provides and the entry points it calls.

{{#include generated/plugin-api.md}}
