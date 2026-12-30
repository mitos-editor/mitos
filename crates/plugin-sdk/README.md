# mitos-plugin

Write [Mitos](https://github.com/mitos-editor/mitos) editor plugins in Rust.
The API is experimental. Use the SDK that matches your editor build.

```rust,ignore
use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("wrap", "Wrap each selection in brackets", |ctx, _| {
        ctx.selection().transform(|text| format!("[{text}]"))
    });
}

mitos_plugin::export!(setup);
```

[Write a plugin](https://github.com/mitos-editor/mitos/blob/main/book/src/writing-plugins.md)
walks you through building, testing and sharing the command.

Using another language? The crate includes the WebAssembly interface in
`wit/plugin.wit`. Use that file to generate bindings for the `plugin` world.
