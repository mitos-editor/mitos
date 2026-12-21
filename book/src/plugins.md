# Plugins

Plugins add commands, themes, and language support to Mitos. Some also check
your files when you open or save them. To make your own, start with
[Write a plugin](./writing-plugins.md).

> [!WARNING]
> Plugins are experimental. After updating Mitos, you may need a newer
> version of a plugin.

## Install or update a plugin

Download the plugin's `.tar.gz` archive from a source you trust. In your
terminal, run `ms --install-plugin` with the path to the archive. This
example installs the `text-tools` plugin from the [tutorial](./writing-plugins.md).

```sh
ms --install-plugin text-tools.tar.gz
```

You should see `Installed plugin text-tools`. Installing another archive with
the same plugin name replaces the previous version.

If Mitos reports an incompatible plugin, check **plugin API** in
`ms --health --summary` and download a [compatible release](./plugin-api.md#compatibility).
If Mitos rejects an incompatible update, the previous version stays installed.

If Mitos is already open, run `:plugin-reload text-tools` to load its commands
and hooks. Use `:plugin-reload` to reload all installed plugins. Restart Mitos
to pick up changes to themes, languages, or syntax highlighting.

## Run a command

Type `:text-tools.` to see the plugin's commands, or press `Space ?` to search
the command palette. Command names start with the plugin name followed by a
dot. For example, select a word with `miw` and run `:text-tools.wrap` to put
brackets around it. Press `u` to undo the change.

To [bind the command to a key](./remapping.md), run `:config-open` and add
the binding to `[keys.normal]` in `config.toml`.

```toml
[keys.normal]
F6 = ":text-tools.wrap"
```

Save the file and run `:config-reload`. Now pressing `F6` in normal mode wraps
each selection. You can also give the command a
[shorter name](./custom-commands.md) such as `:wrap`.

If a command runs an external program, install the program, save your changes,
and check [workspace trust](./workspace-trust.md). Only grant trust if you
are comfortable running programs in that project.

## Use a theme or language

Run `:theme <name>` to try an installed theme. To keep it, set `theme` in
[`config.toml`](./themes.md). Mitos uses installed language definitions when
you open a matching file. If the plugin configures a language server, follow
its instructions to install the server.

## Remove a plugin

Delete the plugin's folder from `plugins/` in your
[Mitos configuration directory](./editor.md). For example, the default path
for `text-tools` is `~/.config/mitos/plugins/text-tools/` on Linux and macOS
or `%AppData%\mitos\plugins\text-tools\` on Windows.

Remove any keybindings or shortcuts that use the plugin and choose another
theme if needed. Run `:plugin-reload` to remove its commands and hooks,
or restart Mitos to remove its themes and languages too.
