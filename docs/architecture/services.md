# Services and events

[Architecture overview](../architecture.md)

## Event

The `event` crate defines primitives for defining and acting on events
within the editor. "Events" cover things like opening, changing and closing of
documents, starting and stopping of language servers and more.

`event` has tools for defining events and registering _hooks_ which run
any time an event is emitted. `event` also provides `AsyncHook` - a tool
for running cancellable tasks which run after events with _debouncing_.

Each generated event defines a higher-ranked callback type accepting all its
borrowed lifetimes. The registry stores typed hook lists behind safe `Any`
downcasts; callbacks receive the concrete event directly. No event reference or
callback lifetime is erased, and the event crate forbids unsafe code. Each editor
owns an explicit hub, and attached documents retain clones of that hub. Independent editors stay isolated even within the same Tokio runtime; clones
can dispatch on other threads without a runtime. Standalone documents own an empty
hub. No process registry, runtime IDs, leaked registry storage, or name-only dynamic
subscriptions are required.

See the `AsyncHook` type for more information. Events can be created within the
`events!` macro. Synchronous hooks are installed with `register_hook!(hub => ...)`; editor-wide events
are delivered with `editor.events().clone().dispatch(event)`. Clone the hub before
borrowing the editor mutably for a borrowed event.

Built-in hooks live for their hub's lifetime. Use `register_owned_hook!(hub => ...)`
for subscriptions whose lifetime belongs to a component, application, or extension,
and retain their `HookRegistration`. Dropping it
unsubscribes the callback and releases its captures once any active dispatch
finishes. Dispatch preserves registration order and runs callbacks without holding
the registry lock. Hooks added during dispatch participate in subsequent dispatches;
hooks removed before their turn are skipped. A callback already running may finish.

Frontend work uses an explicit `term::job::JobSender` from its owning `Jobs` or
`Application`, and shared editor work uses `view::callbacks::EditorCallbackSender`.
Capture that destination when starting background work; creating another application
never redirects an existing callback. Presentation hooks are owned by the
application and subscribe only to their editor's hub. `Jobs` constructs
one editor callback adapter and returns clones of it, so handles obtained through
separate accessor calls retain the same destination identity.

Working-directory state remains process-wide: `:cd` intentionally changes it,
and relative-path helpers and file watching continue to use that context. Shell
jobs capture their directory when submitted and pass it explicitly to the child
process; formatters similarly use the document directory or a captured fallback.
This avoids delayed work inheriting a later `:cd`; it does not provide independent
working directories for multiple editors in one process.

External formatters, selection filters, and shell expansions share the private
`view::features::process` runner. It owns the child, closes stdin, and drives input
and output together; dropping its future terminates the child without retaining a
separate input-writing task. Callers retain exit-status and output interpretation.

## Editor-owned signals

`event::Redraw` owns one frontend's coalescing notification and frame barrier. The
frontend creates it with `Jobs`; its `EditorCallbackSender` carries the same handle
to shared services. Custom callback queues pass that handle explicitly when
constructing their sender. Views, pickers, image decoders, and differ workers
retain their owner's handle. A frame waits only for that owner's computation guards;
those guards own their locks and can safely outlive the frontend.

`Handlers` owns a bounded status channel. `Editor::wait_event` receives its messages,
preserves severity, and returns a redraw event. The frontend applies its frame-rate
limit. `StatusSender` clones keep their destination even on another thread; closed
destinations discard messages immediately. Asynchronous reports wait at most 10 ms
for an overloaded queue; synchronous reports use best-effort delivery and never wait
for queue capacity or require a Tokio runtime.

Synchronous event dispatch returns `HookErrors` after all observers run. Callers must
report them to the owner with `report_to`; standalone callers without a status UI
explicitly call `log`. Documents bind status delivery when attached to an editor;
standalone documents log observer failures. Initial VCS diff setup follows attachment
so workers never start with a different editor's redraw signal. No status or redraw
routing depends on the current process or Tokio runtime.

Image preview cache entries belong to an application's `Jobs` and are shared with
its pickers, pane renderer, and decoder workers through explicit cloned handles.
The process-wide decoder semaphore bounds CPU work without routing cache ownership
through a runtime. Dropping an application releases its cache after outstanding
workers and previews finish.

## Service initialization and callbacks

`view::handlers::Handlers::new` constructs shared editor services from editor
configuration and an explicit callback destination. It installs feature hooks into
a private `event::EventHub` through one central registration path. Typed hook lists are created on first subscription; event
types need no separate registration.
Feature registrars are crate-private and called only from that composition path.
Mandatory document synchronization and snippet range tracking happen on the
mutation path before observer hooks. Registration includes filesystem configuration
updates. A frontend can initialize these services without terminal setup.
`term::handlers::register_hooks` installs terminal input and presentation hooks into
the same editor hub through a separate central registration path. Application-owned
presentation subscriptions remain separate and unregister when their application
is dropped.

Terminal commands and shared editor reload/theme requests enter one application-owned
configuration queue. `ConfigRequests` is installed before editor construction; a
headless editor supplies its own receiver instead. The application drains pending
requests before and after input, installs settings, and refreshes shared state once.
Full reload remains distinct from an in-memory settings update. Hosts driving the
application manually must apply requests taken with `take_config_request` before
accepting more input.

Configure a `Handlers` value before passing it to `Editor::new`. The editor owns
it and exposes `Editor::handlers()` for reading and scheduling work. Construction
binds document hooks to the final configured services without changing observer
order. `Handlers::attach_document` installs the event hub, signals, and the direct
syntax, blame, and inline-completion dependencies before syntax initialization or
document-open events. Standalone and readonly documents do not schedule editing
features through these hooks. A frontend cannot replace owned handler fields directly.

Services are configured before the editor opens documents. Terminal fixtures use
`AppBuilder::with_handler_setup`, which delegates to
`Application::new_with_handler_setup`. Trust prompt reset clears prompt ownership
without changing trust policy. Callers that need observers before built-in hooks
supply a fresh hub through `Handlers::with_events`; terminal fixtures use
`AppBuilder::with_events`.

Word-index hooks route open/configuration events through the supplied editor and
edit/close events through a weak document-bound sender. Each editor owns its
index, debounce queue, and worker lifetime. Inserts, edits, closes, and resets
share an ordered queue; resetting discards pending edits before rebuilding from
current document settings, including language overrides. Repeated initialization
does not duplicate LSP notifications, snippet transformations, or index entries.

The terminal application supplies a sender backed by its existing bounded job
queue, which applies editor-only callbacks in the event loop. Async sends wait
for capacity; synchronous sends retain the queue's bounded-wait policy. Syntax
initialization, spelling, document features, pull diagnostics, code-action hints,
automatic reload, autosave, signature help, and completion use explicit destinations.
Work that needs a compositor uses terminal job callbacks. Editor-only work uses
its owning editor's callback destination. Cancellation must also be checked when
a queued callback is applied, since canceling a request cannot retract a callback
already delivered to the frontend.

`view::presentation::Inbox` holds ready presentation state for one editor. Hover,
navigation and signature help replace their previous ready result; completion
input/provider deltas and reload/trust prompts retain their FIFO order. Signature
help's document-only triggers retain the same inbox. Publication and presentation
keep their existing request guards. The event loop takes ready work in its existing
feature priority; blame remains a lazy probe of shared cached data rather than a
second stored result. Selective feature readers support headless consumers without
owning another queue.

Terminal callbacks have two destinations: editor mutations return
`CallbackOutcome`, and frontend callbacks receive the compositor and its context.
`Jobs` applies both through the same fallible outcome boundary. Shared editor
callbacks transfer their existing box directly into the bounded queue. Required
Git continuations use the frontend context to register their next exit-waiting
job; callbacks no longer bubble optional jobs through each event-loop consumer.

## Feature ownership

Feature modules group a feature's state, request policy, and lifecycle wiring.
Hover keeps those together in `features/hover.rs`. Inlay hints, document colors,
links, highlights, symbols, and code lenses each group cache/edit mapping in
`features/<feature>/state.rs` with request coordination in `requests.rs`.
`Document` and `DocumentViewState` own typed feature state and delegate edit mapping
to it; `Handlers` binds document state to its editor's coordinator. Cache and scheduling
internals stay within the feature. Cache-only clears preserve replacement requests;
invalidation methods explicitly own request cancellation.
Feature providers come from `Document::language_servers_with_feature`, which
filters routing and capabilities before yielding each attached server once in
configured order. Consumers retain server identities for response freshness;
they do not repeat provider deduplication.
Document annotation types retain their intentional public facade in `document`.
All feature callers use `features` directly; there are no legacy handler aliases.
`handlers` composes the services and retains the LSP/DAP protocol bridges and
registry setup. Mandatory document mutation, syntax initialization, and text I/O
remain private document implementation modules.

## Configuration

### Document settings

The private `document::settings` module resolves EditorConfig, language defaults,
indentation, line endings, spelling, save policy, and text formatting. Disabling
EditorConfig or removing a filesystem identity clears cached path-based values.
Configuration changes apply this refresh before layout and feature observers;
language reloads, path changes, and file reloads use the same resolution path.
Unrelated live setting changes preserve manual indentation choices.

`Editor::set_document_language` and `set_document_spelling_languages` apply complete
setting changes by document ID. Language changes cancel dependent feature work,
reopen protocol documents even when the client is reused, and refresh diagnostics
and spelling. Raw language, syntax, and dictionary state is read-only to frontends.
Automatic language detection uses the same service refresh path.

### Configuration application

`view::document::editorconfig` discovers and resolves `.editorconfig` files for
documents. The text primitive crate performs no EditorConfig filesystem discovery;
`editor-config` continues to define settings independently of file loading.

`editor-config` defines editor configuration types, defaults, and serialization.
`term::config` loads and merges configuration files, while `view::editor` owns
editor state and applies configuration updates. Import shared settings from
`editor-config`, their owning module.

Terminal capabilities, keyboard protocol, and external launcher settings live
in `term::config::TerminalConfig` under `[terminal]`. The terminal application
composes them with `editor_config::Config` through an `EditorSettings` representation
that exposes editor-relative paths and `terminal.*` paths to the `:get`, `:set`,
and `:toggle` commands. Frontend command contexts receive a configuration snapshot and an update sender; the application applies
updates and reconfigures its backend. Shared editor events continue to carry
only shared settings.

`view::editor` implements configuration application in `editor/config.rs`.
`Editor::load_language_config` updates workspace trust before loading language
resources; `apply_language_config` installs the loader and selected theme before
refreshing document language settings, `.editorconfig`, and diagnostics.
`Editor::refresh_config` updates derived editor state, dispatches change hooks,
and adjusts every view after those hooks run. The frontend installs its settings
snapshot before calling this final refresh.

`term::Application` loads the combined application configuration, selects a theme
using terminal capabilities, reconfigures the backend, and publishes the snapshot
used by editor settings and keybindings. Reload preserves existing failure
boundaries: an application-config error changes no resources; a language-load
error retains the trust update but leaves the active loader intact. Theme errors
still allow document refresh. Configuration-event reloads still run change hooks
after failure, using the currently installed settings.

`term::config` retains its public configuration API behind private modules:
`schema` owns serialized values and defaults, `keymaps` composes bindings,
`sources` parses and merges in-memory layers, and `migration` owns trusted file
loading and explicitly requested rewrites. Workspace trust is checked before
reading local configuration, and migrations validate all loaded layers before
writing a selected file.
