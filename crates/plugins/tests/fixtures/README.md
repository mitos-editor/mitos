# Plugin test components

Each Rust source in this directory is a standalone plugin built with the
local SDK. Install the target with `rustup target add wasm32-unknown-unknown`.

- Run `cargo xtask plugin-fixtures` after changing a fixture or the plugin
  interface. Commit the updated components with the source changes.
- Run `cargo xtask plugin-fixtures --check` to compile the sources, compare
  the imported and exported interfaces and load both the rebuilt and
  checked-in components in the editor's plugin host. This leaves the
  checkout unchanged.

The check ignores compiler and build path differences. A change to a callback
body can preserve its interface, so rebuild after editing Rust code even
when the check passes.
