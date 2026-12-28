# Plugin test components

Rebuild each `.wasm` fixture from its matching Rust source when the plugin API changes.

1. For each plugin, copy the matching `.rs` file to `src/lib.rs` in a standalone
   Rust `cdylib`. The interactions fixture also uses `serde_json = "1"`. Use `crates/plugin-sdk` as a path dependency for `mitos-plugin`.
2. Build for `wasm32-unknown-unknown` in release mode with `opt-level = "s"`,
   `lto = true` and `strip = true`. Use `--remap-path-prefix` to keep local
   paths out of the binaries.
3. From the Mitos checkout, run
   `cargo xtask plugin-pack <core.wasm> crates/plugins/tests/fixtures/<fixture>.wasm`.
