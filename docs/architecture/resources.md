# Resources and workspace changes

[Architecture overview](../architecture.md)

## Grammar and query loading

`grammar-build` fetches grammar sources and compiles native libraries from explicit
grammar definitions, a runtime output directory, and an optional compilation target.
CLI and build-script callers resolve configuration and persisted workspace trust
through `loader` before invoking it. Runtime consumers do not depend on compiler
tooling; release CI uses the small `grammar-fetch` executable.

`loader::syntax::Resources` owns the ordered runtime paths used to load native
grammars and query sources, including inheritance. Reads stay lazy and resolve
each file independently, so partial overrides preserve lower-priority resources.
Missing grammars remain optional. The health checks use the same plugin language
defaults and query paths as startup and report file I/O errors.

`language::queries` compiles supplied grammars and source text without file
I/O. `language::Loader` holds an explicit resource source and per-language
lazy compilation caches, including failed compilations. A new loader starts fresh
caches. `view::Editor::load_language_config` refreshes trust and retains the active
loader's resource paths; `apply_language_config` installs the replacement before
refreshing documents. `xtask query-check` uses `Loader::validate_queries`, sharing
the editor's loading and compilation paths while returning errors to the caller.

## Plugins

`view::features::plugins` owns the installed catalog, callback lifetimes, and
workspace trust checks for one editor. It subscribes to document open and save
events through the editor's event hub and filters subscriptions before queueing
work. The runtime receives a snapshot and accepts one document effect per
callback. The editor checks the originating view, document, and selection
before applying a native transaction or selection change. Replacing one
package cancels only its own work.

The command catalog supplies plugin argument metadata to the same parser,
help and completion paths as native commands. Fixed choices use the native
picker matcher. Dynamic pickers run their provider on a worker and share the
same action handling as fixed choices.

## Diagnostics, syntax and blame

`view::features::diagnostics` projects saved-file reports and language-server
results into open documents and picker previews. The workspace picker uses
those documents plus `Editor::unopened_diagnostics` for the remaining files.
Each provider replaces its own findings.

`view::features::syntax` schedules background syntax initialization and publishes
results through an explicit `view::callbacks::EditorCallbackSender`. The editor
attaches its syntax handler to each document before initialization, so initial
requests and retries return to the same editor. Snapshot computation, worker
limits, cancellation, and version/language validation live alongside the document
in `document/syntax_initialization.rs`. Successful publication refreshes spelling.

`vcs::FileBlame` owns immutable committed-line ranges and commit metadata.
`view::features::blame` owns caching, cancellation, request trust decisions,
scheduling for visible documents, and publication to their owning editor. Cache reuse and queued publication validate effective workspace Git trust.
Line lookup uses only a diff of the current document snapshot. Commands and inline
decorations belong to `term`, where diagnostics take precedence over blame text.

## Spelling

`spelling` owns dictionary loading from explicit file paths, compiled token
filters, scanning of supplied character ranges, suggestions, personal vocabulary
snapshots, and persistent ignored-word lists. Its API accepts text, ranges, settings,
dictionaries, scan budgets, and cancellation checks; it returns character-indexed
diagnostics without a parser, editor, or async runtime. `language-config` owns
serialized spelling settings and validated dictionary identifiers; `core` supplies text types.
The background worker in `view::features::spelling` selects prose regions through
syntax queries and converts byte ranges at that boundary before scanning.

`view::features::spelling` selects dictionary resources, combines effective
settings, owns per-editor dictionary/ignore state, and coordinates incremental
and background checks. Document events and callbacks stay with the owning editor;
cancellation, version/language validation, diagnostic publication, and applying
corrections remain in `view`. Spelling commands and suggestion menus live in `term`.

## Workspace trust and file watching

`workspace::trust` owns trust policy, persisted grants/exclusions, and
workspace configuration hashing. `view::features::workspace_trust` owns each
editor's prompt history, pending requests, decisions, and service effects.
Requests arrive through `EditorEvent::WorkspaceTrust`; delivery and resolution
validate the owning editor, live workspace, current policy, and configuration
snapshot. Explicit decisions invalidate pending prompts and request a configuration
reload. Modal acceptance launches missing language servers; explicit trust commands
restart the current document's selected servers through
`Editor::restart_language_servers`, also used by `:lsp-restart`. Revoking or excluding
trust leaves running servers alone. `term` owns modal text, labels, and command adapters.

`file-watch` owns native watches, filters, readiness, and explicit metadata polling.
Its caller supplies workspace classification, watch options, and ordered ignore-file
paths. Batches retain a watcher generation: the editor discards obsolete batches
before callback queueing and validates ownership again when applying them.
`view::file_watcher` adapts configuration, owns callback delivery and subscriptions,
and dispatches LSP notifications and reload decisions. Native Windows path forms
remain intact throughout watcher coverage and event matching.

`view::features::auto_reload` owns external-change detection, polling, reload
decisions, split synchronization, VCS refresh, and ignore-filter refresh. Polls
use an editor-owned callback destination; weak ownership prevents closed or
replaced handlers from retaining or mutating an editor. Focus events call the
shared check for unwatched files.

`editor-config` owns watcher settings and diagnostic filters; rendering and watcher
behavior stay in `view`. `view::file_watcher` owns native watcher lifecycle, workspace and
LSP roots, coverage checks, and VCS metadata polling. Its `filter` module owns
ignore rules, hidden-path filtering, and depth limits. Native callbacks target
only their owning editor. One forwarding task preserves batch order and waits
for callback queue capacity without blocking native watcher threads. A watcher
generation rejects queued events after reconfiguration, disabling, or replacement;
those transitions also cancel pending delivery. No global filesystem hook is needed.

`Editor::handle_file_events` forwards each batch to that editor's LSP clients
before handling automatic reload, VCS, and ignore updates. `lsp::file_event`
accepts paths and LSP change kinds, retaining registration matching, batching,
and deduplication without depending on `view` or a native watcher. Temporary-file
events are omitted at the editor boundary. `stdx::path::canonicalize_existing`
resolves symlink ancestors for both existing and missing paths. `core` has no
direct watcher, ignore-filter, event, or Tokio dependency.

Modified buffers produce a typed `ReloadRequest`, delivered to frontends through
`EditorEvent::ReloadConfirmation`. `term` displays the prompt and returns a
`ReloadDecision`. Shared code validates the owning handler, document/path,
version, saved timestamp, current file timestamp, and settings before applying
it. Stale requests cannot overwrite newer state or suppress a newer confirmation;
a later check can request a fresh decision. Reload uses existing transactions,
undo history, selection mapping, and per-document Git trust checks.

## Themes

`loader::theme::Resources` owns theme file discovery, embedded default sources,
inheritance resolution, and TOML merging. It searches explicitly supplied roots
in priority order. Same-name inheritance can continue in a lower-priority root;
visited paths detect cycles. Style entries replace parent entries, while palette
entries retain the existing deeper merge. Sources remain lazy and uncached.

The `theme` crate interprets explicit resource sources and shared UI styles.
It has no dependency on editor state or LSP/DAP clients. Frontend symbol-kind
style selection lives in `term::ui::lsp`; theme selection is applied by the editor.

`theme::Loader` receives those resources and interprets their merged data
as editor styles, palettes, and highlight scopes, preserving warnings and cached
built-in `Theme` values. `term` selects the initial roots, adaptive light/dark
themes, and terminal capability fallback. Theme completion enumerates the active
editor's resources, and `xtask theme-check` uses the same discovery and loading
path with bundled-runtime roots. Configuration reloads continue to use the
editor's selected theme resources.

`theme::icons` owns shared icon data, theme lookup, glyph padding, and width
calculations used by editor gutters and frontends. `term::ui::icon_span` converts
that data into Ratatui text for pickers, completion, the bufferline, and statusline.
`view` has no direct Ratatui dependency; shared geometry and style types still
come through `ui-core`.

## Clipboard

`clipboard` owns serializable provider settings, the backend interface, native
provider detection, and OS or command execution. It has no editor or terminal
dependency. `view::clipboard::Clipboard` holds live configuration access and an
application-supplied `clipboard::ClipboardBackend`. Registers own saved selections,
clipboard/primary selection mapping, and fallback for providers that cannot read.
Each operation takes one settings snapshot, so configuration updates affect the
next operation without replacing saved registers or the backend.

`Editor::read_register` resolves selection indices, selection contents, and the
focused document path. `Registers` owns saved values, clipboard synchronization,
write restrictions, and previews without borrowing an editor. Frontends and
command expansion use the editor operation for contextual lookup.

The shared `NativeClipboard` backend runs native/custom commands and platform APIs.
`Editor::new` installs that backend by default. `term::clipboard` owns terminal
provider selection and OSC 52 output; `Application` installs its backend before
using the editor. Frontends can replace clipboard access through
`Registers::set_clipboard_backend`, including with in-memory access for tests.
Shared defaults never select terminal output; the terminal configuration layer
preserves the existing detection order and fallback. The `[editor.clipboard-provider]`
schema, provider names, and command behavior remain unchanged. `view` has no direct
terminal-output dependency or terminal feature flag for clipboard access.
