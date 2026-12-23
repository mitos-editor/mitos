# Mitos in Rex

Run `ms` in a Rex terminal to see long-running commands in the tab's
[program status](https://www.superlogical.com/rex/docs/build/program-status).
When a debug adapter requests an external terminal, Mitos uses the Rex CLI
to split the editor's pane. Both features work without a plugin.
See [Resume with Rex](./sessions.md#resume-with-rex) for restoring a layout.

## Add a navigator

The optional navigator shows buffers, diagnostics and the quicklist beside
the editor. It uses the experimental Lua block API in Rex Server 1.1.
The block draws its own interface. Each request runs a short-lived
[`ms --remote` client](./remote.md) on the block's host.

From a Mitos checkout, copy the two Lua files into your Rex configuration
directory. For the default location on macOS and Linux, run the following
in Fish.

```fish
mkdir -p ~/.config/rex
and mkdir ~/.config/rex/mitos
and cp contrib/rex/{init,navigator}.lua ~/.config/rex/mitos/
```

Add this line to the server's `init.lua` alongside the `mitos` directory.

```lua
require("mitos.init")
```

The server needs to find the same version of `ms` as the editor. If the
server's `PATH` differs from your shell's, set `ms` at the top of
`mitos/navigator.lua` to the absolute path of your executable.
Run `rex config check` and `rex config reload`. Look for
`computer.mitos.navigator` in `rex block types`.

## Browse an editor

Start Mitos in one Rex pane.

```fish
ms --listen work
```

From another pane on the same host, create a navigator for that editor.

```fish
set nav (rex block new computer.mitos.navigator '{"listener":"work"}')
```

Use **b** for buffers, **d** for diagnostics and **q** for the quicklist.
Move with **j** and **k** or the arrow keys. Press **Enter** or click a row
to visit it. The list refreshes on focus. Press **r** to refresh it manually.
If a diagnostic or quicklist entry changed, refresh before trying again.

To open a file from a Rex filesystem browser, select it and run **Open
selected file in Mitos** from the command palette. The action requires
exactly one navigator in the same window on the browser's host. It does
not transfer files across hosts or change your key bindings.

## Call methods from scripts

Use the block ID returned by `rex block new` to target the navigator.

```fish
rex block call -b $nav buffers
rex block call -b $nav open '{"path":"/tmp/example.txt","line":2}'
rex block call -b $nav selection
rex block inspect $nav
```

The methods follow the [editor requests](./remote.md#send-structured-requests).
Use absolute paths on the editor's host for `open` and `set_quicklist`.
Anyone who can call the block can query the listening editor. Selected
text requires both `ms --listen work --share-selection` and a request
with `"text": true`. The navigator keeps its lists in memory and never
requests selection text for display.

A restored editor needs a new opt-in to listen. If the listener is
unavailable, restart Mitos with the same name and press **r**.
