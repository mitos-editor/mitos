# Write a plugin

Write a command that wraps each selection in brackets, then try it in
Mitos. To [share a theme or language](#share-a-theme-or-language), you can
skip the Rust setup.

> [!WARNING]
> The plugin API is experimental. Use the
> [SDK for your version of Mitos](./plugin-api.md#compatibility).

## Create the project

This example uses [Mitos](./install.md) and [Rust](https://www.rust-lang.org/tools/install)
with `rustup`. Install the WebAssembly target once.

```sh
rustup target add wasm32-unknown-unknown
```

Choose one of the following commands to create `text-tools`.

**Released editor.** The generated `Cargo.toml` requests the
[published SDK](https://crates.io/crates/mitos-plugin) for the plugin API
shown by `ms --health --summary`.

```sh
ms --init-plugin text-tools
```

**Development build.** Use the SDK from the same checkout as the editor.
Run this from the directory containing the `mitos` checkout. Mitos writes the
SDK path into the new project's `Cargo.toml`.

```sh
ms --init-plugin text-tools --sdk-path mitos/crates/plugin-sdk
```

If you already created the project, [switch it to a local SDK](./plugin-api.md#use-a-local-sdk).

Both commands create `plugin.toml` and a Rust project with a sample command.
Open the project directory to continue.

```sh
cd text-tools
```

The directory name becomes the plugin name. Mitos drops a trailing `.ms`,
so `text-tools` and `text-tools.ms` both produce `text-tools`. Plugin and command
names start with a lowercase letter and can contain lowercase ASCII letters,
digits, and hyphens.

For other languages, see the [WebAssembly reference](./plugin-api.md#webassembly-reference).

## Add a command

Open `src/lib.rs`. The generated command looks like this.

```rust,ignore
use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("wrap", "Wrap each selection in brackets", |ctx, _| {
        ctx.selection().transform(|text| format!("[{text}]"))
    });
}

mitos_plugin::export!(setup);
```

Mitos calls `setup` to register the command. It adds the plugin name,
so `wrap` becomes `:text-tools.wrap`. When you run the command,
`ctx.selection().transform` replaces each nonempty selection with the string
your function returns.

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

Run `:open src/lib.rs` and change `format!("[{text}]")` to `format!("({text})")`.
Save and run `:plugin-dev .` again. Press `Space b`, choose `sample.txt`,
and run `:text-tools.wrap`. You should see parentheses around each selection.
Change the code back to brackets before packaging the example.

`:plugin-dev` lasts for one session. If a build fails, the previous build
keeps working. Run `:plugin-reload` to return to your installed plugins.

Callback logging requires a [local SDK](./plugin-api.md#use-a-local-sdk)
until the next SDK release. Start Mitos with `ms -v sample.txt`, add
`ctx.log("wrap called")?;` inside the command and rebuild with
`:plugin-dev .`. Run the command, then use `:log-open` to see the message.
Avoid logging private text or credentials.

To try the plugin in another project, run `:plugin-dev /path/to/text-tools`
there. The project containing the source must be [trusted](./workspace-trust.md).

See [Plugin examples](./plugin-examples.md) to add arguments, check a file
when it's saved, or open a picker.

## Share your plugin

To keep the command after a restart or share it with others, build an
archive. Install `wasm-tools` with `cargo install wasm-tools --locked`,
then run these commands from `text-tools`.

```sh
cargo build --release --target wasm32-unknown-unknown
wasm-tools component new target/wasm32-unknown-unknown/release/text_tools.wasm -o plugin.wasm
ms --package-plugin . text-tools.tar.gz
```

Cargo uses an underscore in `text_tools.wasm`. The second command converts
it to `plugin.wasm`. Mitos packages that file and `plugin.toml` together.
Choose a new archive name if `text-tools.tar.gz` already exists.

Run `ms --install-plugin text-tools.tar.gz` to install the archive locally.

To publish on GitHub, create a public repository named `text-tools.ms`.
Attach `text-tools.tar.gz` to each release. Mitos looks for that exact
filename. For example, if your GitHub username is `octocat`, users can
install the latest release with `ms --install-plugin octocat/text-tools.ms`.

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
