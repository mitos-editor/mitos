# Plugins

Plugins add commands, motions, themes, and language support to Mitos. To build your
own, start with [Write a plugin](./writing-plugins.md).

> [!WARNING]
> Plugins are experimental. After updating Mitos, you may need to update
> your plugins too.

## Install or update a plugin

Install only plugins you trust. Plugins can read open documents even in
[untrusted workspaces](./workspace-trust.md).

To install the latest release from a public GitHub repository, run this
command in a terminal.

```sh
ms --install-plugin <owner>/<repository>
```

Replace `<owner>` with the GitHub user or organization and `<repository>`
with the full repository name, including `.ms`. For example, a plugin
from `octocat/text-tools.ms` installs as `text-tools`. The examples below
use this name.

If you have a local archive, pass its path instead.

```sh
ms --install-plugin text-tools.tar.gz
```

Both commands replace an existing plugin with the same name. If Mitos is
already open, run `:plugin-reload` to load commands and hooks. Restart Mitos
to pick up themes, language settings and syntax highlighting.

## Run a command

Mitos loads plugins in the background when it starts. Each plugin's commands
appear as soon as it finishes loading. Press `Space ?` to search the command
palette or type the plugin name followed by a dot, such as `:text-tools.`.

With the [tutorial plugin](./writing-plugins.md) installed, select a word
with `miw` and run `:text-tools.wrap` to put brackets around it. Press `u`
to undo.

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

## Keep your plugin list in config.toml

To install the same plugins on several computers, add them to your
[user configuration](./editor.md). For `octocat/text-tools.ms`, use
`[plugins.text-tools]` so the name matches the installed plugin.

```toml
[plugins.text-tools]
source = "octocat/text-tools.ms"
version = "v1.2.0"
```

Run `ms --sync-plugins` on each computer. Opening a project never installs
plugins.

- With `version`, sync installs that exact GitHub release, even if you
  already have a newer one. Copy the tag exactly, including any leading `v`.
- Without `version`, sync installs the latest release only if the plugin is
  missing. To update an installed plugin, use `ms --update-plugin text-tools`.

If the installed plugin came from a different or unknown source, sync stops.
Check the source with `ms --list-plugins` before replacing it with
`ms --install-plugin`.

## Configure a plugin

Run `:config-open` and add the settings listed in the plugin's documentation
under `[plugins.<name>.config]`. For example, if you added the
[labels command](./plugin-api.md#read-settings) to the tutorial plugin,
this makes `:text-tools.labels` display `hjkl`.

```toml
[plugins.text-tools.config]
labels = "hjkl"
```

Save the file and run `:config-reload`. You can configure a plugin installed
from an archive without setting `source` or `version`.

## Check or update a plugin

Run `:plugins` in Mitos and type a plugin name. The preview shows its
commands, hooks, language features and loading errors. Press Enter to
reload it. If the reload fails, the previous version keeps working.

From a terminal, run `ms --list-plugins` to see installed names, repositories
and release tags without running any plugins. To load one plugin and check
its features and errors, run `ms --inspect-plugin text-tools`.

For a GitHub installation, run `ms --update-plugin text-tools` to install
the latest release. If you pinned a version in `config.toml`, the update
uses that tag. Change or remove the pin before updating to another release.

For a local archive or an unknown source, run `ms --install-plugin` again
with the new archive or GitHub repository. If the update fails, Mitos keeps
the previous installation.

Run `:plugin-reload text-tools` in Mitos to reload just that plugin.

## Remove a plugin

Remove the plugin's entry from your config so sync won't reinstall it.
Run `ms --uninstall-plugin text-tools`. If you've added files to the plugin
directory, move them elsewhere first.

Remove any shortcuts that use the plugin and choose another theme if needed.
Run `:plugin-reload` to remove its features, or restart Mitos to
remove its themes and languages too.
