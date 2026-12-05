These components exercise the public plugin interface through the loader and
editor. The guest sources are the standalone text-tools and Flash packages in
[mitos-editor/plugins](https://github.com/mitos-editor/plugins). Compile them with the wasm32-unknown-unknown target and
package the resulting core modules with `cargo xtask plugin-pack`.
