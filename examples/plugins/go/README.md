# Go test diagnostics

Install Go and add the Rust target with `rustup target add wasm32-unknown-unknown`.
Open a saved file in a trusted Go project. Run `:plugin-dev /path/to/mitos/examples/plugins/go`
to load the plugin for this session. Mitos also needs to trust the plugin source.

- Run `:go.test` to test the package in the current file's directory.
- In a `_test.go` file, move inside a test function and run `:go.test-nearest`
  to run just that test.

Mitos shows failures as diagnostics. Running the same command again replaces
its diagnostics. A passing run clears them.

To install the plugin permanently, follow the
[packaging guide](https://mitos.computer/docs/writing-plugins.html#share-your-plugin)
using `mitos_go_tests.wasm` as the build output.
