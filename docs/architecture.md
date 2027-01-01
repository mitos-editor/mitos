# Architecture

Mitos separates text algorithms, shared editor behavior, and terminal interaction.
Features live with the state they change; frontends adapt input and present results.

## Find the code for a change

| Change | Start here | Example test |
| --- | --- | --- |
| Key binding or command | [Defaults](../crates/term/src/keymap/default.rs) and [command catalog](../crates/term/src/commands/catalog.rs) | [Parsing and aliases](../crates/term/src/commands/mappable.rs) |
| Selection or motion | [Text motions](../crates/view/src/editing/movement/text.rs) and [word boundaries](../crates/core/src/movement.rs) | [Selection changes](../crates/view/src/editing/movement/text.rs) |
| What happens after an edit | [Mutation order](../crates/view/src/document/mutation.rs) and [event hooks](../crates/view/src/handlers.rs) | [Document transactions](../crates/view/tests/handler_setup/document_transactions.rs) |
| Saving a file | [Save preparation](../crates/view/src/save.rs), [queue](../crates/view/src/save/queue.rs) and [disk I/O](../crates/view/src/document/file.rs) | [Save paths](../crates/view/tests/handler_setup/save_paths.rs) |
| Picker | [Interaction](../crates/term/src/ui/picker.rs), [results](../crates/term/src/ui/picker/results.rs) and [previews](../crates/term/src/ui/picker/preview.rs) | [Component keymaps](../crates/term/tests/test/component_keymaps.rs) |
| Language server feature | [Color requests](../crates/view/src/features/document_colors/requests.rs) and [response validation](../crates/view/src/features/request.rs) | [Document features](../crates/term/tests/test/document_features.rs) |
| Setting | [Editor](../crates/editor-config/src/lib.rs), [terminal](../crates/term/src/config/schema.rs) and [live updates](../crates/term/src/application/configuration.rs) | [Config layers](../crates/term/src/config/tests.rs) |

For example, follow the default `w` binding. Normal mode runs
`move_next_word_start` and select mode runs `extend_next_word_start`.
Both use the same word boundary. To change where a word begins, start with
`move_word` in core. To change which end of the selection moves, follow
`move_text` in view. Run `cargo test -p view --lib counted_word_motion`
to compare the two behaviors.

## Workspace crates

| Crate | Responsibility |
| --- | --- |
| `core` | Ropes, selections, transactions, and text editing algorithms |
| `diagnostics` | Diagnostic values, provider identities, and edit-mapped collections |
| `text-render` | Text drawing and generic anchored decorations over Ratatui buffers |
| `text-layout` | Display coordinates, wrapping, annotations, and visual movement |
| `buffer` | Text state, versions, pending undo groups, and history ownership |
| `language` | Language definitions, syntax trees, queries, resource loading, and structural editing |
| `editor-config` | Editor settings, defaults, custom command definitions, and serialization |
| `language-config` | Language definitions, server features, and debug-adapter launch configuration |
| `view` | Documents, views, editor operations, configuration application, and feature coordination |
| `theme` | Theme interpretation, palette resolution, icons, and style lookup |
| `term` | Application composition, configuration loading, terminal input, commands, and interactive UI |
| `pane-layout` | Stable pane keys, split topology, geometry, and directional navigation |
| `ui-core` | Shared geometry, input, typed keymap lookup, styles, and screen-buffer writes |
| `tui` | Terminal backends, capability handling, and Ratatui integration |
| `loader` | Resource paths and grammar/query/theme sources |
| `grammar-build` | Grammar source fetching and native compilation |
| `clipboard` | Clipboard provider settings and native backends |
| `word-index` | Unicode word counts, incremental updates, and lexical matching |
| `syntax-symbols` | Workspace syntax-symbol queries, blocking scans, and parsed-file caching |
| `search` | Workspace traversal and text matches over files or unsaved snapshots |
| `fuzzy` | Reusable fuzzy scoring, matching profiles, and highlight indices |
| `text-diff` | Text-to-transaction comparison and reusable line differencing |
| `text-io` | Streaming text decoding, encoding detection, BOM handling, and encoded writes |
| `workspace` | Workspace discovery, trust policy and persistence with an explicit store directory |
| `file-watch` | Native watches, ignore filtering, coverage, and metadata polling |
| `spelling` | Dictionary operations, scanning, suggestions, and word persistence |
| `plugins` | Plugin packages, local builds, discovery, and the WebAssembly runtime |
| `mitos-plugin` in `crates/plugin-sdk` | Rust bindings and helpers for plugin authors |
| `lsp`, `dap`, `vcs` | Language-server, debugger, and repository integration |
| `lsp-types` | Vendored Language Server Protocol data types and wire-format tests |
| `debugger` | Session membership and selection history, thread/frame transitions, and breakpoint models |
| `dap-types` | Debug Adapter Protocol data types |
| `command-line`, `parsec`, `snippets` | Command argument parsing, parser combinators, and snippet parsing/state |
| `event` | Event registration, cancellation, and debounced task primitives |
| `stdx` | Shared standard-library utilities |
| `xtask` | Repository maintenance, validation, and generated documentation |

`term` composes `view` with `tui`; shared editor behavior does not depend on either
terminal crate. `view` coordinates feature and protocol crates. Shared geometry, colors, modifiers, and styles
in `ui-core` come directly from `ratatui-core`; small adapters preserve theme hex
colors and rich underline shapes. Widgets and concrete terminal integration
remain in `tui` and `term`. For example,
`view` → `spelling` → `core` keeps dictionary algorithms independent of editor
state. `ui-core` supplies portable UI value types without native terminal dependencies or
editor services. Native input, underline, and theme-mode conversion belongs to
`tui::backend::native`; its single `native` feature selects the platform backend.

`view` → `debugger` → `dap-types` separates debugger state from editor effects. The
`debugger` crate owns persistent breakpoint definitions and session-specific
bindings and lifecycle transitions. Startup, execution, inspection, and shutdown
retain separate cancellation scopes; shutdown results do not depend on thread or
frame selection. `view` owns request cancellation, workspace trust, callbacks, and source
navigation. Debugger widgets and launch prompts belong to `term`.

## Where new code belongs

| Change | Home |
| --- | --- |
| Text transformation independent of open buffers | `core` |
| Syntax analysis, query compilation, or structural editing | `language` |
| Operation on documents, selections, history, or editor services | `view` |
| Document feature cache and request lifetime | With its coordinator in `view/src/features/<feature>.rs` or its feature directory |
| Feature scheduling, event hooks, and result publication | The same `view/src/features` module as its state |
| Resource discovery or source inheritance | `loader` |
| Grammar fetching or compiler invocation | `grammar-build` |
| Protocol request/response transport | Its protocol crate; editor effects belong in `view` |
| Keybinding, prompt, picker, popup, or terminal rendering | `term` |
| Backend output or terminal capabilities | `tui` |

Keep helpers beside their callers and share them when concrete consumers need
the same policy. Introduce a feature crate when it has useful explicit inputs and
outputs independent of editor coordination, as `spelling` does. A plugin that
contributes an existing editor feature uses that feature's normal entry points.

The `workspace` crate depends only on `stdx`; applications supply its trust-store
directory. Configuration migration
passes explicit file changes to trust policy without a dependency back on `loader`.
`ResolvedWorkspace` records both the root and whether discovery found a marker.
Resolve again when directories or markers may have changed; an editor's cached
workspace is not a substitute for fresh discovery at those boundaries.

## Read more

- [Editing text](architecture/editing.md) covers selections, transactions, language support and motions.
- [Documents and saves](architecture/documents.md) follows an edit through undo, notifications and disk writes.
- [Services and events](architecture/services.md) explains how an editor binds handlers, callbacks and configuration.
- [Language servers and debugging](architecture/protocols.md) covers request lifetimes, diagnostics, completion and debugger sessions.
- [Terminal frontend](architecture/terminal.md) follows input, pickers and rendering.
- [Search and navigation](architecture/search.md) covers workspace scans, syntax symbols and match counts.
- [Resources and workspace changes](architecture/resources.md) covers plugins, trust, file watching, dictionaries and themes.

Use `cargo doc --open` for API documentation.

## Testing the boundaries

Headless tests in `crates/view/tests` exercise shared editor coordination with an
explicit callback queue. Use them for editor isolation, cancellation, stale
publication, configuration application, and lifecycle behavior. Terminal integration
tests in `crates/term/tests` exercise input, prompts, rendering adapters, and the
application event loop. The fake LSP executable in `crates/term/tests/fixtures`
provides controlled responses and gates for asynchronous protocol tests. Shared
helpers configure its command arguments, TOML language definitions, log paths,
and initialization gates; each feature suite keeps its response scenarios and
assertions explicit.

Keep the detailed behavior matrix in the owning crate. Higher layers test their
own contracts: for example, core covers line movement, view covers selection and
undo state, and terminal tests cover bindings, counts, and command composition.
Keep regression cases for distinct behavior; remove copies already exercised at
the same boundary. Reuse existing fixtures and assert observable behavior.
Moving code alone does not require a new test, and upstream widget behavior does
not need a local duplicate. Changes to async ownership need coverage for queued
callbacks as well as in-flight requests.

Debugger integration fixtures share DAP framing, response envelopes, breakpoint
verification, variable data, and named reply gates from
`crates/dap/tests/support/adapter.rs`. The headless TCP and terminal stdio drivers
retain transport setup and scenario-specific launch behavior. Tests advance held
requests explicitly instead of relying on sleeps. The stdio fixture also supports
failed variable requests and replies released after execution resumes.
