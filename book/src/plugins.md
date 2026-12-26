# Plugins

Plugins add commands, themes, and language support to Mitos. To build your
own, start with [Write a plugin](./writing-plugins.md).

> [!WARNING]
> Plugins are experimental. After updating Mitos, you may need to update
> your plugins too.

## Install or update a plugin

Only install plugins from authors you trust. To install the latest public
release from GitHub, use the repository name. Replace `OWNER/text-tools.ms`
with the plugin's GitHub owner and repository.

```sh
ms --install-plugin OWNER/text-tools.ms
```

You can also install a local archive, such as the one you build in
[Write a plugin](./writing-plugins.md).

```sh
ms --install-plugin text-tools.tar.gz
```

## Keep your plugin list in config.toml

Add the repositories you trust to your [user configuration](./editor.md).
Use the repository name without `.ms` as the table name.

```toml
[plugins.text-tools]
source = "OWNER/text-tools.ms"
version = "v1.2.0"
```

Run `ms --sync-plugins` on each computer. This example installs `v1.2.0`
even if you have a newer release. If you leave out `version`, sync installs
the latest release only when the plugin is missing.

To pin a plugin, copy the exact release tag from GitHub, including any
leading `v`. Change `version` and run sync again to switch releases.
If a name is taken by a different source, Mitos asks you to check it first.
Opening a project never installs plugins.

## Configure a plugin

Put a plugin's settings under `[plugins.<name>.config]` in your user
`config.toml`. If you add the [settings example](./plugin-api.md#read-settings)
to `text-tools`, this setting changes the labels shown by `:text-tools.labels`.

```toml
[plugins.text-tools.config]
labels = "hjkl"
```

You can also write `config.labels = "hjkl"` under `[plugins.text-tools]`.
Keep `source` and `version` in that table. Each plugin sees only its own
`config` table.

Run `:config-reload` to apply settings to new commands, hooks and pickers.

## Check or update a plugin

Run `:plugins` in Mitos and type a plugin name to find it. The preview
shows its commands, hooks, language features and any loading errors.
Press Enter to reload that plugin. If the reload fails, the previous
version keeps working. Restart Mitos to pick up themes, language settings
or syntax highlighting.

Run `ms --list-plugins` to see installed names, GitHub repositories and release
tags. Listing plugins doesn't run them. To check for loading errors and see
what a plugin provides, run `ms --inspect-plugin text-tools`.

Run `ms --update-plugin text-tools` to install the pinned release. Remove
`version` first to get the latest release. For a local archive or an
older installation with an unknown source, run
`ms --install-plugin` again with a new archive or repository name.
If the update fails, Mitos keeps the previous installation.

If Mitos is open, run `:plugin-reload` to reload all plugins, or
`:plugin-reload text-tools` to reload just one plugin.

## Run a command

Mitos loads plugins in the background when it starts. Each plugin's commands
appear as soon as it finishes loading. Press `Space ?` to search the command
palette or type the plugin name followed by a dot, such as `:text-tools.`.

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
Run `ms --uninstall-plugin text-tools`. If you've added files to the plugin
directory, move them elsewhere first.

Remove any shortcuts that use the plugin and choose another theme if needed.
Run `:plugin-reload` to remove its features, or restart Mitos to
remove its themes and languages too.
