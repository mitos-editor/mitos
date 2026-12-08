# Plugin test components

Rebuild `text-tools.wasm` and `workspace-tools.wasm` when the plugin API changes.

1. For each plugin, copy the matching `.rs` file to `src/lib.rs` in a standalone
   Rust `cdylib`. Use `crates/plugin-sdk` as a path dependency for `mitos-plugin`.
2. Build for `wasm32-unknown-unknown` in release mode with `opt-level = "s"`,
   `lto = true` and `strip = true`. Use `--remap-path-prefix` to keep local
   paths out of the binaries.
3. From the Mitos checkout, run
   `cargo xtask plugin-pack <core.wasm> crates/plugins/tests/fixtures/<fixture>.wasm`.

The motion tests use `flash.wasm`. Build `examples/plugins/flash` with the
same settings and run `cargo xtask plugin-pack` on `mitos_flash.wasm`.
