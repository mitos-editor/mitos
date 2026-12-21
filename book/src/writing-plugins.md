# Write a plugin

Build a command that wraps each selection in brackets. You'll try it in
Mitos, change it, and package it so you can use it in other projects.

If you only want to [share a theme or language](#share-a-theme-or-language),
you can skip the Rust setup.

> [!WARNING]
> The plugin API is experimental. Run `ms --health --summary` to see
> which [plugin API version](./plugin-api.md#compatibility) your editor supports.

## Create the project

This example uses [Mitos](./install.md) and [Rust](https://www.rust-lang.org/tools/install)
with `rustup`. Run these commands in your terminal.

```sh
rustup target add wasm32-unknown-unknown
cargo new --lib text-tools
cd text-tools
```

Mitos uses the directory name as the plugin name. Start plugin and command
names with a lowercase letter. Use only lowercase ASCII letters, digits,
and hyphens.

Create `plugin.toml` next to `Cargo.toml`. This number tells Mitos how to
read the file. It stays the same when you update the SDK.

```toml
manifest-version = 1
```

Run `ms --version` and copy the commit ID in parentheses. In `Cargo.toml`,
keep the `[package]` section and replace the empty `[dependencies]` section
with the following. Substitute the commit ID for `COMMIT` to use the same
version of the SDK as your editor.

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
mitos-plugin = { git = "https://github.com/mitos-editor/mitos", rev = "COMMIT" }
```

If `ms --version` shows no commit ID or you [built Mitos from source](./building-from-source.md),
you can use a local copy of the matching Mitos source code. If `mitos`
and `text-tools` are side by side, replace the `mitos-plugin` line with this one.

```toml
mitos-plugin = { path = "../mitos/crates/plugin-sdk" }
```

## Add a command

Replace the contents of `src/lib.rs` with this code.

```rust,ignore
use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("wrap", "Wrap each selection in brackets", |ctx, _| {
        ctx.transform_selections(|text| format!("[{text}]"))
    });
}

mitos_plugin::export!(setup);
```

`export!` tells Mitos to call `setup` when it loads your plugin.
`editor.command` gives the command a name, a description for the command
palette, and a function to run. Mitos adds the plugin name, so `wrap` becomes
`:text-tools.wrap`.

`transform_selections` calls `|text| format!("[{text}]")` for each nonempty
selection. The returned string replaces the selected text.

## Try it in Mitos

Save your files and run `ms sample.txt` from the `text-tools` directory.

1. Run `:workspace-trust` to allow Mitos to build the plugin with Cargo.
   Only [trust a project](./workspace-trust.md) whose code you have reviewed.
2. Run `:plugin-dev .` and wait for Mitos to report that it loaded `text-tools`.
   The first build can take a while.
3. Press `i`, type `hello`, then press `Esc`. Press `gh` to move to the
   start of the line, then `miw` to select the word.
4. Run `:text-tools.wrap`. You should see `[hello]`. Press `u` to undo.

To try several selections, press `o` to start a new line, type `red green blue`,
and press `Esc`. Select the line with `x`, press `s`, type `\w+`, and press
`Enter`. Run `:text-tools.wrap` to get `[red] [green] [blue]`. One `u` undoes
all three replacements.

## Change the command

Run `:open src/lib.rs`. Change `format!("[{text}]")` to
`format!("({text})")`, save the file, and run `:plugin-dev .` again. Switch
back to `sample.txt` with `Space b` and try the command. It now wraps words
in parentheses. To follow the remaining examples, change it back to brackets
and save.

`:plugin-dev` loads the plugin for this session. If a build fails, the last
successful build stays available. Run `:plugin-reload` to return to your
installed plugins.

To try the plugin in another project, run `:plugin-dev /path/to/text-tools`
there. The project containing the source must be trusted.

See [Plugin examples](./plugin-examples.md) to add arguments, check a file
when it's saved, or open a picker.

## Share your plugin

To use the command after restarting Mitos or share it with someone else,
build an archive. You'll need `wasm-tools` for this step. If you don't have
it, run `cargo install wasm-tools --locked`.

Run these commands from the `text-tools` directory.

```sh
cargo build --release --target wasm32-unknown-unknown
wasm-tools component new target/wasm32-unknown-unknown/release/text_tools.wasm -o plugin.wasm
ms --package-plugin . text-tools.tar.gz
```

Cargo uses an underscore in `text_tools.wasm`. The second command turns that
file into the `plugin.wasm` Mitos expects. The archive contains `plugin.toml`
and `plugin.wasm`. Choose a new archive name if `text-tools.tar.gz` already
exists.

[Install the archive](./plugins.md#install-or-update-a-plugin) and try the
command in a new session. When you publish the archive, tell users which
commands it adds and which external programs they need.

## Share a theme or language

A plugin can provide themes or language support without any Rust code.
For example, to share a [theme](./themes.md#creating-a-theme), create this
directory.

```text
my-themes/
  plugin.toml
  themes/
    dusk.toml
```

In `themes/dusk.toml`, start with the `onedark` theme and give the status
line a purple background.

```toml
inherits = "onedark"
"ui.statusline" = { fg = "#ffffff", bg = "#563c73" }
```

In `plugin.toml`, tell Mitos to look for themes.

```toml
manifest-version = 1

[contributes]
themes = true
```

Run these commands from the directory containing `my-themes`.

```sh
ms --package-plugin my-themes my-themes.tar.gz
ms --install-plugin my-themes.tar.gz
```

Restart Mitos and run `:theme dusk`.

For [language support](./languages.md), set `languages = true` under
`[contributes]` and put `languages.toml` next to `plugin.toml`. Omit
`themes = true` if you have no themes. You can include language definitions,
language servers, and `queries/<language>/*.scm` files for a grammar Mitos
already supports. Leave formatter and debugger settings to the user.

Your own themes and queries take precedence over a plugin's. User and trusted
workspace language settings can override a plugin's defaults.
