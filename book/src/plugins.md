# Plugins

> [!WARNING]
> Plugins are experimental. Changes to the plugin API or package format may
> break existing plugins.

Plugins can add commands, motions, themes, and language support to Mitos. A
command might change selected text, run a test, or show problems in a file. A
motion can label matches so you can jump to one. Some plugins check files
automatically when you open or save them.

## Install a plugin

1. Download the plugin's `.tar.gz` release archive.
2. Run this in your terminal, using the name of the downloaded file.

   ```sh
   ms --install-plugin text-tools.tar.gz
   ```

3. If Mitos is open, run `:plugin-reload` to make its commands available.
   Restart Mitos to pick up themes, language settings, or syntax highlighting.

To update a plugin, install its new archive using the same command.

## Use a plugin

Plugin commands start with the package name. For example, a command called
`wrap` from the `text-tools` package runs as `:text-tools.wrap`. Type the
package name after `:` to see its available commands, or search for the command
in the palette (`Space ?`). A command may require a particular type of file.
Check the plugin's instructions for where to run it.

You can [bind a plugin command to a key](./remapping.md) by using its full name,
including the leading `:`, in your keymap.

To try an installed theme, run `:theme <name>`. To keep it, set `theme` in your
[configuration](./themes.md). Mitos applies installed language definitions to
matching files. If the plugin configures a language server, follow the plugin's
instructions to install the server executable.

Commands that run an external tool require a saved file and a
[trusted workspace](./workspace-trust.md). Check the plugin's instructions for
any tools it needs.

## Remove a plugin

Delete its folder from `plugins/` in your [Mitos configuration
directory](./editor.md). Run `:plugin-reload` to remove its commands from an
open session, or restart Mitos to remove its themes and language settings.
If you set a theme from the plugin in your configuration, choose another theme.

To build and share your own plugin, see [Write a plugin](./writing-plugins.md).
