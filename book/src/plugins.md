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

## Keep your plugin list in config.toml

Add the repositories you trust to your [user configuration](./editor.md).
Use the repository name without `.ms` as the table name.

```toml
[plugins.github]
source = "mitos-editor/github.ms"
version = "v0.1.0"

[plugins.go]
source = "mitos-editor/go.ms"
```

Run `ms --sync-plugins` on each computer. In this example, Mitos installs
the GitHub plugin at `v0.1.0`, even if you have a newer release. It installs
the latest Go plugin only if it's missing.

To pin a plugin, copy the exact release tag from GitHub, including any
leading `v`. Change `version` and run sync again to switch releases.
If a name is taken by a different source, Mitos asks you to check it first.
Opening a project never installs plugins.

## Configure a plugin

Put a plugin's settings under `[plugins.<name>.config]` in your user
`config.toml`. For example, a plugin named `flash` could let you choose
its jump labels.

```toml
[plugins.flash.config]
labels = "asdfghjkl"
```

If you already have a `[plugins.flash]` table, you can write
`config.labels = "asdfghjkl"` there instead. Keep `source` and `version`
in `[plugins.flash]`. Each plugin sees only its own `config` table.

Run `:config-reload` to apply settings to new commands, hooks and pickers.

## Check or update a plugin

Run `:plugins` in Mitos and type a plugin name to find it. The preview
shows its commands, hooks, language features and any loading errors.
Press Enter to reload that plugin. If the reload fails, the previous
version keeps working. Restart Mitos to pick up themes, language settings
or syntax highlighting.

Run `ms --list-plugins` to see installed names, GitHub repositories and release
tags. Listing plugins doesn't run them. To check for loading errors and see
what a plugin provides, run `ms --inspect-plugin github`.

Run `ms --update-plugin github` to install the pinned release. Remove
`version` first to get the latest release. For a local archive or an
older installation with an unknown source, run
`ms --install-plugin` again with a new archive or repository name.
If the update fails, Mitos keeps the previous installation.

If Mitos is open, run `:plugin-reload` to reload all plugins, or
`:plugin-reload github` to reload just the GitHub plugin.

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

Remove the plugin's entry from your config so sync won't reinstall it.
Run `ms --uninstall-plugin github`. If you've added files to the plugin
directory, move them elsewhere first.

Remove any shortcuts that use the plugin and choose another theme if needed.
Run `:plugin-reload` to remove its features, or restart Mitos to
remove its themes and languages too.
