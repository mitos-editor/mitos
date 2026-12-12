# Write a plugin

> [!WARNING]
> Plugins are experimental. Changes to the plugin API or package format may
> break existing plugins.

A Mitos plugin is a directory with a `plugin.toml` file. Add `plugin.wasm` if
the plugin runs code. A package that only adds editor assets can ship the
manifest and those files.

## Add a command

Start with a directory named for your plugin. In a directory called
`text-tools`, create a `plugin.toml` with `api-version = 1`.

Generate bindings from the [plugin WIT interface](https://github.com/mitos-editor/mitos/blob/main/crates/plugins/wit/plugin.wit)
and build a WebAssembly component. For a text command, use the `plugin` world.

Mitos calls `registration.register` when it prepares your plugin. Register
each command with a name and a description. This Rust example adds
`:text-tools.wrap` and wraps the selected text in brackets.

```rust,ignore
wit_bindgen::generate!({ path: "wit", world: "plugin" });

use exports::mitos::plugin::{commands, registration};
use mitos::plugin::{
    registry::{register_command, Command},
    editor,
};

struct TextTools;

impl registration::Guest for TextTools {
    fn register() {
        register_command(&Command {
            name: "wrap".into(),
            description: "Wrap each selection in brackets.".into(),
            when: None,
        });
    }
}

impl commands::Guest for TextTools {
    fn run(name: String, _args: Vec<String>) -> Result<(), String> {
        if name != "wrap" {
            return Err(format!("Unknown command {name}"));
        }
        let selections = editor::selections()?;
        for (index, text) in selections.iter().enumerate() {
            editor::replace_selection(index as u32, &format!("[{text}]"))?;
        }
        editor::message(&format!("Wrapped {} selections", selections.len()))
    }
}

export!(TextTools);
```

Package and command names start with a lowercase ASCII letter and can also
contain digits and hyphens. Set `when` to a language, a filename suffix, or
both to limit where a command appears.

Mitos passes the command name and arguments to `commands.run`. Call
`editor.selections` when you need the nonempty selections, in document order.
`editor.buffer` gives you the text, language, and filename of the document when
you need more context. If your command succeeds and the editor still shows
the same text and selections, Mitos applies the replacements together as one
undo step.

## Try it locally

For a Rust plugin, define a `cdylib` target in `Cargo.toml` and install the
build target with `rustup target add wasm32-unknown-unknown`. Open Mitos in the
plugin's workspace, approve it with `:workspace-trust`, then run
`:plugin-dev .`. Mitos builds the plugin and loads its commands and hooks in
the current session. Run the command again after editing the source. If the
build fails, you can still use the previous build.

If you build the component yourself, save it as `plugin.wasm` and
[package and install it](#share-your-plugin). If your compiler produces a core
WebAssembly module with WIT metadata, turn it into a component with
`wasm-tools component new`.

## Add themes or language support

Declare the assets your package ships in `[contributes]` in `plugin.toml`.

```toml
api-version = 1

[contributes]
themes = true
languages = true
```

- Put [theme TOML files](./themes.md) in `themes/`. Users select a theme
  by its filename without `.toml`.
- Put [language definitions and server settings](./languages.md) in
  `languages.toml` and Tree-sitter queries in `queries/<language>/`. Use a
  grammar Mitos already has. Tell users how to install any server executable.

Users' own theme and query files take precedence. User and trusted workspace
language settings can override a package's defaults. Restart Mitos to try
asset changes.

## React to editor events

Register hooks with `register-hook` during `registration.register`. A hook has
a name, a list of events, and an optional `when` filter. Use the `hook-plugin`
world for hooks or `plugin-with-hooks` for a plugin with commands and hooks.

```rust,ignore
use mitos::plugin::registry::{register_hook, Event, Filter, Hook};

register_hook(&Hook {
    name: "check-json".into(),
    events: vec![Event::DocumentOpen, Event::PostSave],
    when: Some(Filter {
        language: Some("json".into()),
        file_suffix: None,
    }),
});
```

Mitos calls `hooks.handle` with the hook name and event. Use `editor.buffer`
to read the document that triggered it and `editor.report-diagnostic` to
annotate a character range. A buffer snapshot can hold up to 256 KiB of text. Hooks run in the background without access to
selections. Call `editor.clear-diagnostics` to remove findings from an earlier
run of the same hook.

## Run a tool

In a command or hook, call `process.run` with an executable on
`PATH` and an argument list. Mitos runs it directly from the saved file's
directory in a trusted workspace and returns the exit code and captured
output. The editor limits output and run time. To annotate the tool's
findings, report file positions relative to its working directory. Report
either document ranges or file positions in each run.

For a command like “run the test under the cursor,” call
`syntax.find-runnable` with a syntax tag kind and a name pattern. Use the
returned name to build the process arguments.

## Share your plugin

Put the manifest, the component if needed, and any declared assets in a
directory named after the package. Run this from your terminal.

```sh
ms --package-plugin path/to/text-tools text-tools.tar.gz
```

Attach the archive to a release and link to it from your plugin's README.
Include the commands or themes it adds and any programs users need to
install. Users can follow the [installation guide](./plugins.md) to add or
update it. The installer records the commands and hooks so Mitos can load the
component when it has work to do.
