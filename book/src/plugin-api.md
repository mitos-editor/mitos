# Plugin API

> [!WARNING]
> The plugin API is experimental. Changes may require rebuilding plugins.

The WebAssembly interface defines what a plugin exports and what it can call in
Mitos. A component chooses a *world*, which lists the interfaces it imports
from Mitos and the callbacks it exports.

Use the [plugin authoring guide](./writing-plugins.md) to build your first plugin
with the Rust SDK. The callback context exposes the host calls as methods,
such as `ctx.replace_selection()` and `ctx.run_process()`. Rust names the
`workspace-open` event `WorkspaceOpen`. Other languages can generate bindings
from the [WIT file](https://github.com/mitos-editor/mitos/blob/main/crates/plugin-sdk/wit/plugin.wit).

{{#include generated/plugin-api.md}}
