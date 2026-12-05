# Lua plugins

Lua plugins can add commands that display a status message, transform selected
text, or do both. The plugin API is experimental.

## Write a plugin

Create a `plugins/text-tools` directory inside your [user configuration
directory](./editor.md). Give it these two files.

**`plugin.toml`**

```toml
api-version = 1

[commands.wrap]
description = "Wrap each selection in delimiters."
selections = true
```

**`init.lua`**

```lua
return {
  wrap = function(ctx)
    local left = ctx.args[1] or "["
    local right = ctx.args[2] or "]"
    local replacements = {}
    for i, selection in ipairs(ctx.selections) do
      replacements[i] = left .. selection .. right
    end
    return { replace_selections = replacements }
  end,
}
```

Run `:plugin-reload`, select some text, and run `:text-tools.wrap '(' ')'`.
The command also appears in `:` completion and the command palette. To bind it
to a key, add an entry to your existing `[keys.normal]` table in `config.toml`.

```toml
[keys.normal]
"C-g" = ":text-tools.wrap '(' ')'"
```

The directory prefixes every command name. Directory and command names start
with a lowercase ASCII letter and use lowercase ASCII letters, digits, or
hyphens. `description` supplies the command's help text.

## Command API

Each manifest command has a matching function in the table returned by
`init.lua`. The function receives a table with `args`, a Lua array of arguments
parsed using Mitos's [command line syntax](./command-line.md). With
`selections = true`, it also receives `selections`, a Lua array of the nonempty
selections in document order. Both arrays start at index 1.

A command can return `nil` or a table with these fields.

| Field | Effect |
| --- | --- |
| `status` | Display a UTF-8 string in the status bar. |
| `replace_selections` | With `selections = true`, replace each nonempty selection with the corresponding UTF-8 string. Supply exactly one string per selection. An empty string deletes that selection. |

Mitos validates the result before applying an edit. All replacements are part
of one undo group and use the document's line endings. A Lua error or invalid
result leaves the document intact.

## Loading and limits

Mitos discovers manifests only in the user configuration directory. At
startup, it reports malformed manifests and loads the valid ones. It evaluates
`init.lua` on the first invocation and keeps that plugin's Lua state for
subsequent invocations. `:plugin-reload` rescans the directory and resets the
Lua states. If a manifest is invalid, the command reports the error and keeps
the previous catalog and its active Lua states.

Plugins use embedded Lua 5.4 with basic functions and the `math`, `string`,
`table`, and `utf8` libraries. This version supports single-file plugins and
has no standard-library access to files, processes, or the network. The Lua
environment runs in the editor process and is intended for code you trust.
Commands run synchronously with text, Lua heap, and Lua execution limits. A
long native library call can still block the editor until it returns.
