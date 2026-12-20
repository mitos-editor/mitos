# Plugin test components

The editor tests install `text-tools.wasm` and `workspace-tools.wasm` through
the archive installer. To rebuild either component, use the corresponding Rust
source as `src/lib.rs`
in a standalone Rust `cdylib` with a path dependency on
`crates/plugin-sdk` (the `mitos-plugin` package).

Build for `wasm32-unknown-unknown` in release mode with `opt-level = "s"`, `lto = true`
and `strip = true`. From the Mitos checkout,
run `cargo xtask plugin-pack <core.wasm> crates/plugins/tests/fixtures/<fixture>.wasm`.
