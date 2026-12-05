`text-tools.wasm` is the original untagged component used to exercise legacy
package compatibility. `flash.wasm` carries a component API version. To
regenerate the Flash fixture, follow the guest build instructions in
`book/src/plugins.md` and pass this fixture path to `cargo xtask plugin-pack`.
