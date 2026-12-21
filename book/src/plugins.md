# Plugins

Plugins add commands, themes, and language support to Mitos. To build your
own, start with [Write a plugin](./writing-plugins.md).

> [!WARNING]
> Plugins are experimental. After updating Mitos, you may need to update
> your plugins too.

## Install or update a plugin

Only install plugins from authors you trust. To install the latest public
release of a plugin from GitHub, use its repository name. For example,
these commands install the [GitHub pickers](https://github.com/mitos-editor/github.ms)
and [Go tests](https://github.com/mitos-editor/go.ms).

```sh
ms --install-plugin mitos-editor/github.ms
ms --install-plugin mitos-editor/go.ms
```

You can also install a local archive, such as the
[tutorial plugin](./writing-plugins.md).

```sh
ms --install-plugin text-tools.tar.gz
```

To update a plugin, run the same command again with the repository name or
the new archive. If the update is [incompatible](./plugin-api.md#compatibility),
Mitos keeps the previous version.

If Mitos is open, run `:plugin-reload` to load new commands and hooks, or
`:plugin-reload github` to reload just the GitHub plugin. Restart Mitos to pick up themes,
language settings, or syntax highlighting.

## Run a command

Mitos loads plugins in the background when it starts. Each plugin's commands
appear as soon as it finishes loading. Press `Space ?` to search the command
palette or type the plugin name followed by a dot, such as `:github.`.

With the tutorial plugin installed, select a word with `miw` and run
`:text-tools.wrap` to put brackets around it. Press `u` to undo.

To [bind the command to a key](./remapping.md), run `:config-open` and add
this binding to `config.toml`.

```toml
[keys.normal]
F6 = ":text-tools.wrap"
```

Save the file and run `:config-reload`. In normal mode, `F6` now wraps each
selection. You can also give the command a [shorter name](./custom-commands.md)
such as `:wrap`.

Commands that run external programs require a saved file and a
[trusted workspace](./workspace-trust.md). Check the plugin's instructions
for any programs you need to install.

## Use a theme or language

Run `:theme <name>` to try a theme. To keep it, set `theme` in
[`config.toml`](./themes.md). Mitos applies language settings when you open
a matching file. You may need to install a language server separately.

## Remove a plugin

Delete its folder from `plugins/` in your [configuration directory](./editor.md).
For `text-tools`, the default path is `~/.config/mitos/plugins/text-tools/` on
Linux and macOS or `%AppData%\mitos\plugins\text-tools\` on Windows.

Remove any shortcuts that use the plugin and choose another theme if needed.
Run `:plugin-reload` to remove its commands and hooks, or restart Mitos to
remove its themes and languages too.
