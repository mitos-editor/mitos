# Plugin API

> [!WARNING]
> The plugin API is experimental. Changes may require rebuilding plugins.

The Rust SDK lets you write one `setup` function. Use `editor.command` to
register commands and `editor.on` to subscribe to events. Mitos calls your
handlers later with a context you can use to read or edit text, run tools,
and report diagnostics. See the [plugin authoring guide](./writing-plugins.md)
for examples.

| Callback | Rust context | Available operations |
| --- | --- | --- |
| `editor.command` | `CommandContext` | Read the document, run tools, report diagnostics, inspect syntax, edit text, change selections, show a message and open a picker |
| `editor.on` | `DocumentContext` | Read the triggering document, run tools and report diagnostics |
| `editor.on_workspace_open` | `WorkspaceContext` | Start background processes |
| `editor.picker` | `PickerContext` | Run tools in the workspace and return rows or an action |

All callbacks can read the workspace root. The current component interface is
`mitos:plugin@0.2.0`. Rebuild and reinstall components written for the previous
interface. The package manifest still uses `api-version = 1`.

If you are building without the Rust SDK, generate bindings for `plugin` from
the [WIT file](https://github.com/mitos-editor/mitos/blob/main/crates/plugin-sdk/wit/plugin.wit).
This is the single WebAssembly contract, also called a *world*. The reference
below lists the functions Mitos provides and the entry points it calls.

{{#include generated/plugin-api.md}}
