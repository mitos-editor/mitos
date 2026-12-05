# Flash-style motions

Add the Rust target with `rustup target add wasm32-unknown-unknown`. In Mitos,
run `:plugin-dev /path/to/mitos/examples/plugins/flash` to load the plugin for
this session. Mitos needs to trust the plugin source.

Try `:flash.forward` or add these bindings to `config.toml`.

```toml
[keys.normal]
f = ":flash.forward"
F = ":flash.backward"
t = ":flash.forward-till"
T = ":flash.backward-till"
```

Type a character, then type a matching label or more search characters.
Backspace removes the last character and Escape cancels the motion. Add the
same mappings under `[keys.select]` for select mode.

With multiple selections, these commands use the built-in character motions.
To install Flash permanently, follow the
[packaging guide](https://mitos.computer/docs/writing-plugins.html#share-your-plugin)
using `mitos_flash.wasm` as the build output.
