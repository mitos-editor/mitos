# Go test diagnostics

From the repository root, run `:plugin-dev ./go` in Mitos. In a trusted Go
workspace, open a saved Go file and run `:go.test` for the whole package.
Place the cursor inside a test function in a saved `_test.go` file and use
`:go.test-nearest` to run that test. Both commands report failures through
Mitos diagnostics. Set `editor.diagnostics.inline.other-lines = "error"` to
show error messages away from the cursor.

For a distributable build, package
`target/wasm32-unknown-unknown/release/mitos_go_tests.wasm` using
`wasm-tools component new <core.wasm> -o plugin.wasm`.
