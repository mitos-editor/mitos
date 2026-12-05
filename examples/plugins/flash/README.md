# Flash-style motions

Open Mitos in the Flash source directory and run `:plugin-dev .`. Run
`:flash.forward` or map the commands in your user configuration.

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

For a distributable build, package
`target/wasm32-unknown-unknown/release/mitos_flash.wasm` using
`wasm-tools component new <core.wasm> -o plugin.wasm`.
