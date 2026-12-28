# Editing text

[Architecture overview](../architecture.md)

## Core

The core contains basic building blocks used to construct the editor. It is
heavily based on [CodeMirror 6](https://codemirror.net/6/docs/). The primitives
are functional: most operations won't modify data in place but instead return
a new copy.

The main data structure used for representing buffers is a `Rope`. We re-export
the excellent [ropey](https://github.com/cessen/ropey) library. Ropes are cheap
to clone, and allow us to easily make snapshots of a text state. Ropey 2 uses
byte offsets; selections and transactions use Unicode scalar value offsets.
The helpers in `stdx::rope` convert between those coordinate systems explicitly.

Multiple selections are a core editing primitive. Document selections are
represented by a `Selection`. Each `Range` in the selection consists of a moving
`head` and an immovable `anchor`. A single cursor in the editor is simply
a selection with a single range, with the head and the anchor in the same
position.

`core::selection::operations` owns whitespace trimming, copying at document cell
columns, whole-line selection, and line-bound transformations. These functions
return a selection without accessing a document or view. Terminal commands supply
text and options, then apply results through `Document::set_selection` so shared
selection events continue to run.

Ropes are modified by constructing an OT-like `Transaction`. It represents
a single coherent change to the document and can be applied to the rope.
A transaction can be inverted to produce an undo. Selections and marks can be
mapped over a transaction to translate to a position in the new text state after
applying the transaction.

> NOTE: `Transaction::change`/`Transaction::change_by_selection` is the main
> interface used to generate text edits.

Normal changes use `Operation<Tendril>`; large history inverses use the same
operation type with shared Rope payloads. Both use the core inversion algorithm.
History materializes contiguous inserts when replay publishes an ordinary transaction.

Text selections, indentation normalization, comments, and visual annotations use
text-only APIs. Parser-node conversion and structural editing live in `language`.
Highlight IDs and overlay traversal live in `core::highlight`; the syntax
highlighter adapts parser output to those shared IDs without allocation.

## Text layout

`View::layout` prepares a `ViewLayout` for one operation: text, viewport, scroll
offset, format, and annotations. Drawing, visible-position queries, hit testing,
and alignment use this context. It borrows its document and is discarded before
mutation; it is not a persistent cache. Previews supply explicit layout values
without creating a document/view binding.

`TextAnnotations` describes borrowed layers and initial line annotation sessions.
Each formatter owns its traversal cursors and cloned line sessions, so independent
formatters and overlay queries do not reset one another.

`view::annotations` prepares diagnostic and inline-completion layout from borrowed
values. Diagnostic accumulation takes a diagnostic slice; completion row layout
takes preview lines and formatter settings. These algorithms do not borrow a
document or completion request state. The view supplies feature visibility policy,
while terminal decorations paint the resulting positions. Completion exposes borrowed
positioned rows from the same state used for reservation. Diagnostic measurement and
painting share one streaming geometry pass; the terminal supplies styles and draws
its end-of-line labels. Neither path retains a cross-frame layout cache.

`text-layout::DisplayPosition` identifies formatted rows and terminal-cell columns,
including soft wraps and virtual lines. Formatters, visual coordinate mapping,
annotations, cursor placement, and text rendering use this type. `core::Position`
continues to describe document coordinates. Call the layout mapping APIs to cross
between character offsets and display positions; the types do not implicitly convert.
View methods explicitly translate layout positions into viewport coordinates.

## Language

`language::Syntax` owns incremental syntax trees, including language injections.
The editor owns the live language registry. Each document retains the explicit
loader snapshot used by its syntax trees and pending initialization; edits use
that snapshot without borrowing the editor or a view. Configuration reload
installs new document snapshots and cancels superseded syntax work before
publication.
`language::Loader` resolves language metadata and lazily compiles grammar queries
from explicit resources. Structural matching, movement, text objects, and
query-based indentation live beside syntax analysis.

`language` depends on `core`; `core` has no grammar, runtime-loader, workspace,
protocol, editor, or frontend dependency. Structural editing lives in `language`;
plain word/paragraph motion, bracket scanning, and indentation normalization stay
in `core`. Configuration loading uses `language::loader`, schema definitions use
`language-config`, and query compilation uses `language::queries`. Its `QueryFeature` catalog supplies
query filenames and display labels to health reporting and generated language documentation.

## View

`view` owns the shared editor model and operations. It can run without a terminal
compositor; frontends supply callback delivery and presentation. Presentation-related
model data, such as view geometry, theme styles, and gutter settings, remains shared.
`view::gutter` supplies widths for viewport layout and hit testing.
`term::ui::gutter` chooses glyphs, styles, and precedence from shared diagnostic,
VCS, code-action, code-lens, and debugger state.

`view::document::file` owns file identity, cached paths, encoding, saved state,
and open/save/reload operations. File metadata stays private to that module;
renames invalidate path caches and external-change state together. Text and undo
history continue to belong to `buffer`.

### Snippet sessions

`Editor::insert_snippet` and `move_snippet_tabstop` own snippet insertion and
navigation. The document keeps a private session associated with its originating
view and exposes tabstops read-only for rendering. Moving backward at the first
tabstop preserves the session; reaching the final stop ends it.

The first character typed at a placeholder replaces its contents in one
transaction, including auto-pair insertion. Rejected input leaves both text and
pending replacement intact. Explicit selection movement cancels replacement;
focus changes and history replay end the session. Term only translates navigation
outcomes into messages; no next-key callback owns placeholder deletion.

Accepted menu completions carry an opaque replay record containing their complete
primary edits, adjacent receiver deletions, resulting selection, and rendered snippet metadata. Repeat
validates and rebases this record together with checkpoint restoration before
changing text, then installs the snippet session for subsequent recorded input.
The record describes the original cursor arrangement; incompatible arrangements
are rejected. Other server additional edits, such as imports, remain part of acceptance rather
than being repeated as local insertion edits.

### Register-backed editing

The editor coordinates yanking, register paste/replacement, and delete/change
operations against its focused document/view. Deletion validates edits before
writing registers or invoking clipboard providers; write failures leave text,
selections, undo history, and mode unchanged. Successful changes retain linewise
insertion and enter insert mode after text is prepared. Shared paste/replacement
operations return rejection errors and validate before committing pending typing.
Empty paste operations do not create undo boundaries. Terminal adapters resolve
register keys and command arguments, display messages, and manage viewport and
selection-mode presentation for yank/paste commands.

### Text edits and view synchronization

Selection edits and interactive history in `view::editing` take a document and a
`ViewId`; committing text uses `Document::commit_changes`. These operations do not
need a concrete view or synchronize its navigation state. `Editor` coordinates
focused replacement, literal/register paste, history replay, and checkpoints,
then synchronizes the view's jump history after a successful operation. `JumpList`
owns both stored selections and their committed document revisions. Pushes,
traversal, and picker entries resolve through that owner; readonly review refresh
supplies its explicit delta because derived buffers have no editable history.
Edit-boundary synchronization remains necessary to preserve anchors across
deletion and undo, even when no jump is visited between them. Callers
working with another view explicitly synchronize it at the coordination boundary.
Viewport layout and scrolling continue to require a concrete view.
`Editor::scroll_view` targets a split by ID without temporarily changing focus.
Splitting the current document initializes its selection and viewport in the shared
switch operation; frontends do not repair the new split after lifecycle observers run.

`Editor::set_line_ending` owns text conversion, the insertion default, and the
history checkpoint with view synchronization. `set_document_indent_style` changes
future indentation without rewriting text. Terminal commands parse and report
these settings through the shared operations.

### Text transformations

`core::transform` builds transactions for selected text without editor or frontend
state. Its selection-content helpers handle grapheme replacement, numeric/date
increments, stable sorting, and hard reflow. `core::transform::sort` extracts and
normalizes text, numeric, natural or length keys once per selected fragment;
regex keys leave nonmatching selections untouched. Transactions preserve or map explicit
selections; reflow receives the document's line-ending convention. Terminal
commands resolve arguments, apply through shared editing, and retain prompts,
mode changes, scrolling, and repeat recording.

### Plain-text find motions

`core::movement` computes character and logical line-ending find/till motions.
These operations work on ranges in document coordinates, preserve grapheme
boundaries, and handle mixed LF/CRLF endings. `core::selection::operations` rotates
the primary selection with wrapping counts. Terminal commands retain the next-key
prompt, selection publication, and recorded motion repetition.

### Text objects

`core::textobject` collects contained word and paragraph ranges from text.
`language::textobject` collects contained query captures from syntax layers.
Both preserve range direction and return ranges without editor state or prompts.
Terminal commands interpret the requested object and present unsupported or empty
results to the user.

### Structural selection

`view::editing::syntax` coordinates expansion, shrinking, sibling and child
selection, parent-boundary motion, bracket matching, and syntax-object jumps.
Expansion history belongs to each document/view relationship. Text changes,
language refreshes, and unrelated selection changes discard it; removing a view
drops its history. Structural operations install selection and history before
selection observers run. Terminal commands retain prompts and motion repetition.

### Surround edits

`view::editing::surround` owns surround insertion, deletion, and replacement.
Replacement previews retain the originating document/view, a buffer snapshot,
and the original and preview selections. Applying or cancelling a preview validates
that identity, text, and selection before using saved positions. Terminal commands
request the delimiter keys and display help or errors. Interactive edits can return
`EditError` through `apply`, including temporary edits and savepoint restoration.
Completion validates primary and ready additional edits before restoring previews or
committing typing. Failed restoration retains its savepoint. Save normalization
publishes a single transaction and checkpoints only after successful application.
Insertion, insert-mode deletion, joining, reordering, and comment operations return
these errors to their callers. Selection adjustments travel with transactions so
rejected edits cannot move cursors or change undo groups. Terminal commands report
rejections and emit successful-input events or change mode only after acceptance.

### Ordinary text motions

`view::editing::movement::move_text` owns character, line-boundary, word/subword,
and paragraph selection updates through typed motions. These operations use only
the document and its stored `ViewId`, with explicit counts and move/extend
behavior. Word extension preserves the original anchor; line endings remain
grapheme aligned, including CRLF. Terminal commands choose the motion, interpret
mode, and retain paragraph-motion repetition and next-key character-find input.
Visual movement remains separate because it requires viewport layout.

### Syntax-aware editing

Document editing operations resolve indentation, comment tokens, and automatic
pairs through the document's syntax resource snapshot. Callers do not supply a
separate loader. The same snapshot provides configuration for injected languages
and incremental syntax updates.

### Buffer search

`core::search` finds regex matches in character coordinates and builds literal
patterns from selections. Match results include wraparound without UI messages.
`Editor::search_buffer` applies counted matches, preserves primary selection
semantics, and centers the resulting cursor once. Terminal commands retain regex
prompts, history/register handling, and status messages.

### Visual movement

`view::editing::movement` owns vertical document/visual-line motion, scrolling,
window-relative cursor movement, and horizontal centering. These operations use
prepared view layout and update the selected document/view relationship. Frontends
supply direction, count, selection behavior, and scroll margins. Key handling,
command repetition, and mode interpretation remain in `term`.

### Mode transitions

`Editor::set_mode` in `editor/mode.rs` owns mode changes, feature cancellation,
insert-mode triggers, diagnostic activity, and deferred autosave. Leaving insert
mode restores indentation and the append cursor. Shared editor entry operations
prepare insert, append, select, line-boundary, and open-line selections before mode
observers run. Append restoration belongs to the document/view relationship and is
removed with that state. Failed edits leave the prior mode and selections intact.
Terminal hooks retain menu presentation and repeat recording; headless callers use the
same operations.

### Insert repetition

`term::repeat::RepeatController` owns the last edit and its insert events. It
snapshots one replay plan for a counted repeat and suspends recording until that
plan finishes. The editor view supplies keymap dispatch, while the controller
coordinates the entry command, request savepoints, accepted completions, and
replacement operations. Rejected edits stop the remaining replay.

`view::editing::replay` checks rebased character ranges and resulting cursor
positions before constructing a transaction. It rejects underflow, overflow,
out-of-order edits, overlapping ranges, and edits beyond the buffer. Replaying a
menu completion composes checkpoint restoration with the recorded edit into one
mutation, so invalid metadata cannot discard newer typing. Inline completion
replay uses the same validation without requesting another server response.

### Replacing selections and pasting

`view::editing::replace_selections` replaces a document's selections through one
transaction and commits pending edits to history. It takes a `Document`, a `View`,
and replacement text, preserving selection direction and the primary selection.
Text-only newline normalization lives in `core::line_ending`, shared with paste
and register replacement. The terminal adapter owns prompts, repeat recording,
mode transitions, and scrolling; prompted replacement and repeat use the same
editor operation.

Paste and register replacement transactions live in `core::transform`. Callers
supply values, counts, positions, and line endings. `view::editing` applies them
with mode-specific selection and undo grouping; terminal commands own clipboard
access, register selection, status messages, and scrolling.
