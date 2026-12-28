# Language servers and debugging

[Architecture overview](../architecture.md)

## Protocol and repository integrations

`lsp`, `dap`, and `vcs` own their transport or repository operations. They accept
explicit inputs; editor-specific state changes belong in `view`. The terminal
application decodes incoming protocol messages, delegates shared operations, and
handles frontend requests such as progress display and interactive prompts.

`vcs::DiffProviderRegistry` opens a fresh repository for each inspection. Document
branch/diff decoration and both repository watch categories each share one discovery.
Results own their data; repository handles and trust/configuration decisions are not
cached across refreshes. Linked worktrees retain their own HEAD and index watches.

`lsp::client` keeps shared client state and JSON-RPC dispatch at its root.
Private modules own process initialization and shutdown, workspace configuration,
file operations, document synchronization, and typed feature requests. All requests
use the same transport timeout and cancellation machinery.

The LSP client uses wire definitions maintained in `crates/lsp-types`, vendored
from the Mitos fork with its MIT license and protocol tests. `lsp::UriExt` adapts
protocol URIs through `stdx` for the editor's RFC3986 file encoding and path
conversion. Symbol queries expose one normalized editor location per symbol. Icon names
belong to the frontend; the client advertises the supported wire kinds without
extending protocol types. Incoming URI syntax is validated by the protocol
wire type; editor navigation additionally requires an absolute URI.

## Request lifetime

`view::features::{document_symbols, document_highlight, document_colors,
document_links}` own the corresponding LSP requests, debounce queues, event
hooks, and publication. Each document receives its editor's feature handles;
hook registration happens once, and document events use those handles rather
than a captured application queue. Request snapshots validate cancellation,
document version and URI, and server attachment when queued results are applied.
Highlights also validate the view's document and selection. Cached data and
request controllers follow the document lifetime; rendering and interactive
commands remain in the frontend.

`features::request` defines document, view-bound, and selection-bound snapshots.
View and selection snapshots return validated references for feature policy checks;
they also provide the target IDs and cancellation handle used by publication.
Focus, mode, provider choice, handler ownership, and viewport coverage stay in the
feature. Ordinary completion retains its savepoint-based session, which remains
valid across typing. Menu previews own `document::Presentation`: proposed text,
syntax, selections, and mapped display caches, without document services or request
controllers. `PresentedDocument` borrows either live or proposed values for rendering;
source metadata is accessed explicitly. Its buffer supplies snapshot identity for
renderer caches without recording edit history. Acceptance alone changes the live
document.

Document colors, links, highlights, code-action hints, and symbols/breadcrumbs
have state modules under `view/src/features/`. Each groups its cache and request
controllers. Hook-only scheduling handles belong to the editor's finalized
`DocumentServices` binding, including pull diagnostics; their hooks retain only
weak references. Diagnostic collections and edit mapping belong to the `diagnostics` crate;
raw LSP caching, both conversion directions, push/pull publication,
and provider cleanup live in its `protocol` module. Frontends read diagnostics
through immutable accessors. Removing a view cancels its per-view work; dropping a
document drops its request controllers. Cache-only clearing preserves replacement
requests for colors, links, highlights, and symbols. Clearing code-action hints
also invalidates their requests. Each feature makes that distinction explicit.

Colors, links, and pull diagnostics share the internal `features::debounce` helper.
Each keeps its own queue and request policy; inter-file diagnostic refresh retains
its separate timing. `DocumentRequest` validates cancellation, document version,
URI, and server attachment before queued results mutate editor state.

## Server lifecycle and dispatch

Language-server attachment lives in `editor/language_servers.rs`. Registry entries
own each client and its Starting/Ready/Stopping state; name indexes hold instance IDs.
Wire capabilities and editor readiness are distinct: the registry queues configuration
before publishing Ready, then the editor opens pending documents with current snapshots
and notifies feature observers. Named document attachments retain instance identity and
protocol-open state together, preserving configured feature routing. Providers, edits,
saves, renames, and closure respect that open state. Wire synchronization visits
opened bindings once even when feature routing repeats a configured name.

`Editor::handle_language_server_initialized` in `editor/language_servers.rs`
publishes readiness; `view::handlers::lsp` handles exits and push diagnostics.
Push diagnostics validate the URI and
server readiness, then use the shared version, provider, and persistence rules.
Exit clears the server's diagnostics from open documents and the workspace cache,
runs feature cleanup while the server is still registered, then removes it.
`Editor::stop_language_servers` and `restart_language_servers` in
`view::editor::language_servers` run the same cleanup before removing old servers.
Stop keeps the registry's explicit stopped state; restart refreshes affected documents.
`view::language_servers` keeps selection and lifecycle state in private `registry.rs`,
with typed server/workspace and alternative-group keys. Active and manually
stopped instances have explicit states; workspace unavailability distinguishes
startup failure from an exit after initialization. Text synchronization conversions remain in `lsp::util`; conversions that apply
edits and snippets to documents live in `view::language_servers::edits`.

Configured feature selection maps `language_config::LanguageServerFeature` to
negotiated capabilities in `view::language_servers::capabilities`. The LSP client
has no language configuration dependency; individual request guards read protocol
capabilities directly.

Server-requested document navigation uses `Editor::open_document_location` for
opening, position decoding, destination selection, and viewport alignment. The
terminal chooses whether a popup allows focus changes and launches external URLs.
Background loads position existing destination views without borrowing the focused
buffer's view identity. Hidden destinations retain a document-owned location that
is mapped through edits and consumed when a view next displays the document.

`term::application` retains application state, shutdown, signals, and the event
loop. Its private modules separate startup, live configuration, editor/terminal
event adaptation, LSP presentation, and frame rendering. Adapter
methods remain available through `Application`; component state stays private.

`Editor::handle_language_server_message` decodes incoming LSP messages, applies
editor effects, and sends ordinary replies and protocol errors. It returns concrete
`view::handlers::lsp::HostAction` values for progress, messages, choices, and document
display. `term::Application` presents these actions and owns prompt, focus, and
external-URL policy. Interactive requests carry a consume-once `DeferredReply`
weakly bound to the original client instance. Completion checks that the client is
still active in the same editor; dropping or replacing a prompt sends no reply.
`view::features::lsp_progress` owns work tokens and completion-triggered diagnostic
refreshes. It processes notifications even while a prompt suppresses status text,
and server cleanup removes its tokens. Terminal spinners follow the shared active
server set when rendering.

`view::handlers::lsp::workspace` owns server-requested workspace edit validation,
application results, and dynamic file-watcher registration. It uses the server's
negotiated position encoding, preserves partial edit failures, and adds relative
watch roots before registering interests. `lsp::Client::configuration` resolves
ordered configuration sections; workspace folders remain on the client.
The editor's inbound dispatcher calls these typed operations and serializes their
replies. Diagnostic refresh uses the existing shared pull-diagnostic
entry point. Unsupported capability registrations retain their compatibility
acknowledgement; progress presentation and interactive requests stay with the frontend.

## Diagnostics, actions and workspace edits

`view::features::diagnostics::pull` owns pull-diagnostic requests, document and
inter-file debounce queues, server-requested retries, and report publication.
Result IDs and cancellation controllers live in feature state attached to each
document and are scoped per server. A provider refresh affects only that provider;
queued reports and retries validate their document snapshot and server attachment.
Shared progress completion and server-requested diagnostic refreshes call this
coordinator. Diagnostic visibility during mode changes, panels, and pickers stays
in `term`.

`view::features::code_action_hint` owns debounced code-action availability checks
for each document/view. `view::action::code_actions_for_range` builds LSP requests
for hints, interactive actions, and actions on save. Documents retain hint state
and cancellation controllers; the editor owns the scheduling handle. Selection,
document, diagnostic, and configuration changes invalidate pending results;
publication also checks the view, document snapshot, and server attachment.
Spelling findings provide hints even without an LSP server. Statusline and gutter
indicators and the picker remain in `term`; `view::save` owns save sequencing.

`view::features::code_actions` gathers interactive LSP and spelling actions,
filters disabled actions, and orders them by priority. Requests belong to the
originating document/view and selection. Frontends validate the returned update
before presenting a menu; input changes and replacement requests cancel gathering.

`view::features::workspace_symbols` captures providers from the document that
opens a symbol session. Queries keep that origin across focus changes and stream
normalized provider batches. The frontend owns query replacement and presentation;
changing the primary picker query or closing the picker cancels its active task.

`view::action::Action` executes local actions synchronously. LSP actions retain
an `LspActionContext` from the document snapshot used to request them, including
server instance identity. Resolution runs asynchronously and returns through the
editor callback queue. Applying the result rechecks the document version, URI,
and server attachment; switching focus alone does not change the target. A resolve
or workspace-edit failure is reported and prevents the follow-up command. Existing
workspace-edit application can partially succeed before an error; it does not
roll back already-applied changes.

Each document's text edit group is validated before its transaction is built.
Reversed ranges, overlaps, and positions inside encoded characters return an
error with the original edit index. Workspace application reports the enclosing
change index and stops; prior workspace changes remain applied. Formatting uses
the same validator. Equal-position inserts keep server order, and full-document
replacements retain diff-based anchor mapping.

## Interactive requests

`view::features::hover` owns multi-server requests and publishes typed
`EditorEvent::Hover` updates. The originating document owns cancellation by view;
edits, selection changes, focus loss, language/path changes, and view removal invalidate
pending work. Publication and frontend delivery both validate the snapshot.
`term` triggers hover and builds its popup from a resolved update.

`view::features::navigation` owns manual declaration, definition, type,
implementation, and reference requests. It aggregates supported servers and
retains each location's offset encoding. Document-owned cancellation and snapshot
checks cover edits, selection, focus, mode, language, URI, and server attachment.
Typed `EditorEvent::Navigation` updates validate again before the frontend opens
a picker or jumps. Selecting references applies first-server document highlights
in the shared editor, preserving the primary reference and shared LSP position conversion.

`view::features::document_links` prepares file navigation from cached links and
literal paths. Pending resolves retain the original editor, document, selection,
mode, and split binding. Document changes cancel work; queued updates validate
again before opening targets. Terminal commands share one opening policy and
convert file URIs with `to_file_path()` before filesystem access.

`view::features::inlay_hints` owns viewport selection, request deduplication,
position conversion, and annotation publication. Per-view cache keys include the
document version, URI, server instance, and buffered viewport. Pending requests
are reused until their inputs change; one split's response cannot mark another
split current. The frontend calls `refresh` on idle and renders cached annotations.

`view::features::signature_help` owns manual and automatic triggers, debounce
timing, server selection, cancellation, and response validation. Documents hold
weak scheduling handles to their editor's coordinator. Requests retain document,
view, selection, and server snapshots; newer requests and lifecycle changes
invalidate both queued callbacks and results awaiting presentation. Typed updates
arrive through `EditorEvent::SignatureHelp` and are resolved against the receiving
editor before display. `term` forwards mode and insertion events and owns popup
formatting, placement, signature navigation, and completion-menu overlap.

### Symbol rename

`Editor::prepare_rename` captures a document, view, server instance, and text
snapshot. Its owned task returns a validated `RenameSession` for the frontend's
prompt. `Editor::rename_symbol` submits the captured position asynchronously and
rechecks the target before applying edits. Focus changes cannot redirect a rename;
edits, language changes, and replacement requests invalidate the session.

## Completion

`view::features::completion` owns provider identities, text completions, LSP item
wrappers, and result batches. Response variants bind LSP items to their server,
and path/word variants carry text transactions without a second provider field.
The terminal presents and applies these items; `core` owns only the text edits.

`view::features::completion` owns completion items, LSP/path/word providers,
request debouncing, batching, incomplete-list refreshes, resolution, and
cancellation. Editor-owned callbacks publish typed `EditorEvent::Completion`
updates that validate their session again before presentation. Sessions retain
provider savepoints across normal typing; cancellation,
replacement, focus changes, and stale targets prevent old results from being
applied. Shared `Editor` input operations trigger completion and signature help only after
acceptance, then publish `InputApplied`. Completion emits typed menu-filter updates;
`term` owns menu filtering, navigation, documentation,
and preview/acceptance UI, including insert-repeat history.

Completion previews use `Editor::completion_presentation` for pane drawing and cursor
placement. Their source snapshot prevents rendering after a real edit. Statuslines,
commands, protocol synchronization, and background features read the live document;
there is no temporary-edit event or rollback on dismissal.

`view::features::word_index` has one event queue and one coordinator. Edits coalesce
by document ID while one blocking worker owns the last indexed snapshots. Opens,
closes, resets, and significant edits bypass the typing debounce. `word-index::changed_words`
finds cancellable replacement windows outside the shared index lock; no text-edit
diff or intermediate changeset is needed. Dropping the handler closes its queue
and cancels scans; document triggers retain only weak senders.

## Formatting

`view::features::formatting` prepares explicit document and range-formatting tasks.
Frontends run each task and apply its typed update on the editor mutation path.
Updates validate their editor, document revision, URI, language loader, and original
split binding before applying edits or reporting failures. Range formatting checks
its provider is still attached and supports servers that only advertise range
formatting. Whole-document formatting commits one undo revision and restores the
cursor viewport; selection formatting preserves its existing history policy.

Formatter argument expansion captures the target document and an optional origin
selection. Filename registers and variables never use the focused buffer;
selection-dependent values require that explicit origin. Shell expansion uses
the captured formatter directory.

Manual formatting and accepted saves share the same document/configuration
snapshot checks. Their view lifetimes differ intentionally: manual formatting
requires its original split, while an accepted save continues on its document
through the save coordinator if that split closes or changes documents. Terminal
formatting commands only submit tasks and present current errors.

## Debugger state

Debugger commands and inspection run through `view::debugger` editor operations.
An owned `dap::RequestSender` performs protocol work without borrowing editor state.
`DebuggerTask` waits off the mutation path, and `DebuggerUpdate` validates its
origin when delivered. Session changes, execution transitions, newer requests,
and thread/frame changes invalidate results and picker actions. Transport cleanup
for canceled requests stays local; late replies are discarded.

Debugger request lifetimes distinguish session configuration, execution controls,
and inspection. Thread/frame selection cancels inspection without dropping control
acknowledgements. Execution transitions cancel controls and inspection while
session configuration remains independent. Exception settings serialize updates,
retain the latest desired value, and recover through the shared shutdown path.

Variable inspection lives in `view::debugger::inspection`. Each session owns
its current browser cache; pages expose display data and retain a guarded
context, never raw adapter references. Scopes load first, and expanding a scope
or value initializes a per-reference cell. Concurrent callers share that request;
failed or canceled initializations can retry. Execution changes clear the cache,
and opening another browser refreshes values. The terminal keeps parent pickers
for navigation and cancels pending expansion when it closes or changes pages.

`view::debugger::DebuggerState` owns debug-adapter sessions and source breakpoints.
`Editor::debugger` exposes read access; mutations use session and breakpoint
operations through `Editor::debugger_mut`. Terminal commands collect input and
present debugger output. `language-config` resolves launch templates and defaults;
`view` validates trust and resolves values before creating a session.
Breakpoint toggles, property changes, and adapter
synchronization belong to the shared owner, including before a session starts.

Source definitions are shared with open documents through `SourceBreakpoints`.
Document mutations map positions synchronously before observers run; queries return
snapshots and adapter bindings carry the submitted definition revision.
Breakpoint prompts retain an editor-owned `BreakpointId`, independent of the adapter's
optional session ID and reported line. Removing a breakpoint invalidates that target;
verification and relocation preserve it. New property values are checked against adapter
capabilities before storage. Rejected properties leave the previous value intact;
clearing an unsupported property is always
permitted, even when other settings still prevent adapter synchronization.

Debugger terminal launching is a frontend operation injected into `DebuggerState`
before adapters start. DAP advertises terminal support only when that operation is
installed. Shared reverse-request handling returns success or an error to the
adapter on every path. Terminal startup runs outside the editor mutation loop;
its completion callback checks the originating adapter ID before replying.
`term::terminal_launcher` owns launcher discovery and the
private helper that applies cwd/environment inside the destination terminal,
including multiplexer sessions. A private temporary handoff carries process inputs;
only its path appears on the launcher command line. The helper returns the actual
debuggee process ID, then waits for its exit.

Debugger source references resolve through the owning session. Adapter content is
shown in a named, read-only document without a filesystem identity. Closing a
source document permits reopening it from the session cache; source-change events
and restarts invalidate that cache. Open documents remain historical snapshots
after the session ends. Delayed replies validate the selected frame and the
original editor location before navigating.
