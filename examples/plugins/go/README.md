# Go test diagnostics

Open Mitos in the plugin's source directory and run `:plugin-dev .`. The
component registers both commands for the current editor session.

In a trusted Go workspace, open a saved file in the Go package directory and
run `:go.test` for the whole package. Place the cursor inside a test function in a saved `_test.go`
file and run `:go.test-nearest` to run that test. Both commands report failures
through Mitos diagnostics. Set `editor.diagnostics.inline.other-lines = "error"`
to show error messages away from the cursor.

For a distributable build, package
`target/wasm32-unknown-unknown/release/mitos_go_tests.wasm` using
`wasm-tools component new <core.wasm> -o plugin.wasm`.
