# Documents and saves

[Architecture overview](../architecture.md)

## Buffer snapshots

`buffer::Snapshot` captures shared rope text, its buffer identity and text version,
and the committed undo revision. Committing an undo group does not change the text
identity; edits and history replay invalidate it even when text becomes equal again.
Saving uses one snapshot for both bytes and revision accounting. Formatting, syntax,
and full spelling workers consume the captured text; their existing request wrappers
validate the same snapshot before publishing. Document IDs, paths, language/loaders,
protocol sessions, cancellation, and view bindings remain editor-level checks.

## Per-view state

Each document owns one `DocumentViewState` per bound view. It contains selection,
viewport position, jump labels, cursor restoration, selection history, and
view-scoped feature state. Inlay hints, highlights, code-action availability, and
breadcrumbs live here rather than in separate maps. Initialization preserves
existing records; removing a record drops its caches and request controllers
together. Presentation copies retain display state without live request controllers.

Feature coordinators and document-wide caches remain at document scope. Inline
completion and link-following are single active sessions tagged with their
originating view; closing that view explicitly cancels the session. Selection and
viewport anchors map through edits before observers run. Revision-keyed cursor
history remains document-owned so undo in another split can restore the original
selection after its originating view closes.

History navigation plans its steps without moving the current revision. Each
applied step advances the text, text version, and history cursor together before
publication, so intermediate snapshots and saves refer to the text they contain.
If an observer introduces a new edit or commits a different history branch during
replay, remaining stale steps stop without discarding that edit.

Committing an empty undo group clears its pending cursor snapshot as well as its
original text, preventing a later document-only edit from inheriting cursor state.

## Splits and editor ownership

`pane-layout` owns generic split topology and geometry over caller-supplied pane
values. `view::tree` adapts `View` values and restricts structural changes to the
editor lifecycle; layout tests do not require documents or editor services.

A `View` represents a split. It holds a document ID and the layout of its
gutter, status line and text area. Several splits can show the same document.
Use `document.selection(view_id)` to read the selection for one split.

`Info` is the autoinfo box that shows hints when awaiting another key with bindings
like `g` and `m`. It is attached to the viewport as a whole.

The `Editor` holds the global state: all the open documents, a tree
representation of all the view splits, the configuration, and a registry of
language servers. To open or close files, interact with the editor.
The language-server registry is private to `view`. Hosts query clients through
`Editor::language_servers` / `language_server_by_id` and drive lifecycle changes
through editor operations so diagnostics, readiness, and document attachments are
updated together. Hosts with a separate protocol loop use
`next_language_server_message`; picker previews project cached diagnostics through
`diagnostics_for_document` without borrowing the registry.
Its private `editor/documents.rs` module owns document registration, loading,
view binding, and closure. `editor/filesystem.rs` owns path operations and their
watcher and language-server effects. Both implement the existing `Editor` API;
callers do not coordinate these steps themselves.
`editor/reload.rs` owns reloading text, synchronizing split history and debugger
sources, and sending fallback LSP file notifications for explicit reloads.
Automatic reloads reuse notifications already sent by the native watcher or poller;
frontends only invoke the operation and report failures.

Filesystem destinations use an explicit reject, ignore, or overwrite policy.
Creates and non-replacing renames enforce that policy at the filesystem call,
including when a destination appears after validation. Overwrite takes precedence
over ignore, but replacing an open destination is rejected to preserve document
identity and unsaved text. Ignored operations emit no change notifications.
Filesystem result handling distinguishes applied mutations from ignored destination
collisions. Successful moves retarget open documents and debugger sources before
notifying language servers; fallback watcher events follow those notifications.

Interactive file-operation preflight snapshots open documents before each provider
request. On delivery, it validates the operation's paths and the returned edit's
text and resource targets, including directory descendants. Affected documents
must retain their identity, URI, and buffer snapshot; unrelated documents may be
edited, opened, renamed, or closed while the request is pending.

`Editor::open_scratch` loads a fresh text copy before attaching it to editor
services. The copy retains its source language and encoding without acquiring
a file identity. It cannot overwrite its source through an unnamed save.
Low-level document path mutation is private to `view`; registered documents
change paths through `Editor::set_doc_path`.

## Document mutation phases

`buffer::Buffer` owns rope text, text versions, pending undo
groups, and text history. `Document` retains per-view cursor snapshots, file
metadata, syntax, and editor services. History reads use shared references;
reading the current revision never temporarily removes the undo tree. Buffer
mutation returns an `AppliedChange` with the original text and changes. Text and
pending undo groups are complete before document effects or observers run; replay
uses the same publication path without recording history steps as new edits.

Text edits and undo groups belong to the document. `Document::apply` accepts a
`ChangeSet`, and `commit_changes`, `undo`, `redo`, `earlier`, and `later` do not
require a view. The core history stores text transactions and returns revision
identifiers with each history step. `view::editing` stores optional before/after
selection snapshots separately, keyed by those identifiers, and adapts interactive
commands to the same mutation path. Selection snapshots are shared by a document's
views to preserve cursor restoration across splits, even after an origin closes.

`Editor::apply_document_changes` applies an independent undo group and requires the
expected document version. It rejects stale same-length edits before committing
pending typing, synchronizes displaying splits before and after the operation,
and returns a typed rejection reason. Workspace edits and save formatting use
this operation. Direct document edits must be built from the current text.
Reload and save preparation also work on hidden documents; loading a buffer does
not create a selection in the focused split. `buffer::SavePoint` tracks inverse text changes across ordinary edits, history,
and repeated restoration. Checkpoints are bound to their buffer identity, shared
when text is unchanged, and weakly registered so releasing callers releases their
tracking. No savepoint lock is held while applying changes or notifying observers.

Document savepoints add an originating `ViewId` and selection for interactive
completion previews. Capturing and restoring them requires no concrete `View`;
restoration rejects another buffer, a different view, or a removed selection.
Text-only consumers can use buffer savepoints directly.

Document mutations establish text, mapped selections, syntax, diagnostics, cached
annotation anchors, and snippet ranges before publishing a change. An explicit
transaction selection is installed before observers inspect the new state.
`SelectionDidChange` is delivered after `DocumentDidChange` for a text transaction
with an explicit selection; selection-only transactions publish only selection changes.

LSP synchronization is a required step on the mutation path. Normal edits queue
`didChange` before observers may request results. Completion presentations share
selection, syntax, and annotation mapping with live edits, but do not enter the live
mutation path or send protocol notifications. Server initialization queues configuration and
`didOpen` before feature observers run. Closing a document queues `didClose`
before close observers run. These guarantees do not depend on hook registration order.

## Text I/O

`text-io` converts readers to ropes or strings and writes encoded ropes to async
streams. It owns encoding detection, BOM handling, and conversion fixtures with
no editor or protocol dependency. `view::document::file_io` retains file sniffing
and binary detection; documents retain file metadata, conflict handling, history,
and save coordination. Formatters, stdin loading, shell commands, and runtime
query inspection call the text conversion crate directly.

## Saving

`view::save` owns save options, whitespace/newline normalization, history
checkpoints, modified-document selection, save-all error policy, and the complete
pre-save sequence. `prepare` returns a request for one document; `submit` advances
its fixed pipeline: configured code-action kinds in order, resolution and edits,
formatting against the resulting document, then write submission. Code-action
snapshots validate document version/path and the attached server instance before
resolution and application. Resolve/edit failures retain the existing partial
success policy; request failures stop that save, and formatter failures still write.

`SaveProgress` distinguishes a queued write, a closed document, and a pending
`SaveTask`. `Editor::submit_save` retains the accepted operation; `wait_event` and
`flush_writes` advance the same save completion stream and apply `SaveUpdate`s on
the editor mutation path. Explicit stage-by-stage consumers can still drive tasks
themselves. Deferred lifecycle actions belong to the editor's write barrier. The
terminal keeps a small gate for unrelated required jobs and pumps editor events
during shutdown, including reverse requests while saves are pending. A failure
cancels queued lifecycle actions while other accepted saves keep draining.
Switching or closing a view cannot redirect formatting or discard the write. Save formatting always uses a document edit; its optional origin view is
used only to keep a displayed cursor in view. Save-all normalization does not
synthesize selections for hidden documents.
Formatting validates the text version, URI, language, and language-loader instance;
stale results are discarded while the current document text is written.

`save_all` prepares and submits each eligible document through a caller-supplied
callback. Preparation happens immediately before submission, so an immediate error
leaves later documents unprepared. `auto_save` uses this policy to enqueue writes
without formatting or code actions, skipping scratch buffers. `Editor::save` owns
the underlying write queue and document-saved events report write completion.

`view::save::WriteQueue` privately owns per-document admission channels, ordered
write futures, concurrent completion polling across documents, and pending-write
accounting. Closing a document rejects further writes but retains accepted work.
Accepted writes reserve the document's current path and destination, including
resolved symlink aliases. Filesystem operations reject conflicting files and
directories until those writes complete; unrelated paths remain available.
Reservations survive document closure and successful event delivery until the
editor applies completion. Failure or abandoned delivery releases them too.
Both the event loop and `Editor::flush_writes` consume completions through the
same queue operation, including failed writes. Frontends can query
`Editor::has_pending_writes` without inspecting queue internals. Successful
completion applies the written revision and path through
`Editor::complete_document_write`; flushing drains all accepted writes before
returning the first failure. Required frontend jobs likewise finish their callbacks
and followups before reporting an error.
