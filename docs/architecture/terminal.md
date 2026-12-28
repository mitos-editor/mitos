# Terminal frontend

[Architecture overview](../architecture.md)

## Term

Command expansion captures referenced editor values before asynchronous evaluation.
Submitted command sequences resume in order through the application's job queue;
ordinary arguments complete immediately. A pending expansion validates its originating
view binding, document version, and selection before executing the command. A newer
submission or Escape/Ctrl-c cancels the pending expansion. Formatter arguments use
the same captured expansion context inside their formatting request.

`%sh_interactive{...}` uses a frontend executor supplied only to submitted command
contexts. `Application` pauses its terminal input worker and waits for that pause
to finish before restoring terminal modes. On Unix, the child runs in its own
foreground process group with terminal stdin/stderr and captured stdout. Editor
callbacks and rendering wait until the child releases the terminal; completion,
cancellation and failures restore the foreground group, terminal modes and input,
then resume the existing command continuation. Formatter contexts have no
interactive executor. On Windows, a bounded poll/read worker acknowledges input
pauses. The child shares the console with terminal stdin/stderr and captured stdout;
it starts suspended, joins a job that terminates descendants on cleanup, and only
then resumes. A temporary console control handler protects Mitos while Ctrl-c
reaches the child. Console modes are restored before reclaiming the backend.

The terminal frontend.

The `main` function constructs the native `Application` and supplies its input stream.
`App<B>` owns one startup path and event loop for every backend. `TestApplication`
selects `TestBackend`; `App::with_backend` accepts another backend explicitly.
Injected applications skip stdin, process signals, input workers and capability
queries. `event_loop_until_idle` explicitly settles accepted work; the normal loop
uses the same pump without test idle handling. The `integration` feature enables
fixture binaries only; it does not change application behavior. Unit tests run
with the default backend graph, and process integrations run separately.

`commands.rs` wires feature modules and preserves public entry points. Command
implementations import their dependencies explicitly; they do not inherit a shared
set of imports from the facade.

The application owns terminal continuation state in `InteractionState`: numeric
prefixes, selected registers, macro recording/replay, and mouse selection anchors.
Mutable UI and command contexts borrow that owner; drawing only reads it. Command
count/register values belong to one invocation and return to pending state only
when its keymap continues. Semantic mode and register contents remain in `Editor`.

| Module in `commands/` | Responsibility |
| --- | --- |
| `context.rs` | Command context, next-key callbacks, and job/compositor adapters |
| `mappable.rs` | Command representation, parsing, deserialization, and execution |
| `catalog.rs` | Native declarations and lookup across built-in, custom, and plugin commands |
| `plugins.rs` | Terminal adapters for plugin commands, package reloads, local builds, and pickers |
| `command_line.rs` | Prompt phases, completion, help, custom-command expansion, and dispatch |
| `editing.rs`, `insert.rs`, `selection.rs`, `movement.rs` | Text transformations, insertion, selections, and cursor movement |
| `mode.rs`, `history.rs`, `formatting.rs` | Mode adaptation, edit-history commands, and formatting jobs |
| `navigation.rs` | Buffer/location jumps, jump history and its picker, and word-label jumps |
| `files.rs`, `buffers.rs` | File links, file pickers/explorers, open/save/reload commands, document properties, and buffer lifecycle/picker commands |
| `windows.rs` | Split creation, focus, arrangement, and window closing |
| `diagnostics.rs` | Diagnostic navigation, pickers across all providers, and diagnostic yanking |
| `spelling.rs` | Spelling navigation, finding ranges, and spelling-language commands |
| `quicklist.rs` | Quicklist traversal and its picker |
| `vcs.rs` | Change navigation, changed-file pickers, and change-reset commands |
| `search.rs` | Buffer search, search registers, workspace search, and search result selection |
| `syntax.rs`, `textobjects.rs` | Syntax traversal/inspection/symbol queries and text-object selection |
| `lsp.rs`, `dap.rs`, `shell.rs` | Language-server, debugger, and shell command adapters |
| `symbols.rs` | Selection between LSP and syntax symbol providers |
| `completion.rs`, `snippets.rs`, `macros.rs` | Completion triggers, snippet navigation, and macro recording/replay |
| `config.rs`, `workspace.rs`, `application.rs` | Configuration requests, directory/trust commands, and application lifecycle commands |
| `palette.rs` | Command palette and reopening the last picker |
| `picker.rs` | Shared path styling for feature-owned pickers |

Features keep typable handlers in the same file as their static commands and
helpers. Mixed features use an inline `mod typed` to distinguish invocation
signatures and avoid name collisions. Configuration and workspace handlers live
directly in their feature modules. The catalog points at the owning feature and
namespace. Public command entry points are collected in `commands.rs`; consumers
do not need to follow the feature modules' internal invocation namespaces.

Helpers stay with their feature and use narrow visibility for sibling callers.
For example, navigation owns jump recording, formatting owns its result callback,
and spelling and VCS expose range helpers to text-object selection. Picker
construction lives with the feature that supplies its content.

These modules adapt counts, registers, prompt phases, selections, and terminal
jobs. Document state, diagnostic storage, quicklists, and editor operations remain
in `view`; text algorithms remain in `core`; protocol and repository operations
remain in their integration crates. File commands use `view::save` for shared
preparation, batch policy, and save execution. The editor retains and advances typed
save stages without a terminal job adapter. `view::features::auto_save` owns debouncing, insert-mode deferral,
focus-loss policy, and save submission through `view::save::auto_save`. Documents
schedule changes through weak handles to their editor's coordinator; callbacks
return through its explicit sender and reject replaced handlers, newer edits, and
disabled autosave. `term` forwards mode changes and focus loss and renders editor
errors.

The prompt, help, palette, and executor use the same command catalog. A custom
command can shadow a provider and call the underlying command in its definition.
A deferred command takes the rest of the sequence, including any remaining
keybinding actions, and resumes it on success.

`keymap.rs` links commands to key combinations.

## Input and keymaps

Editor and component keymaps share tree storage, parsing, merging, and prefix lookup
in `ui-core`. Terminal parsing policy retains command labels and macro restrictions;
component policy retains `no_op` and `unbound` actions. Action definitions, defaults,
configuration composition, and execution belong to `term`. Buffer picker
item actions call editor lifecycle operations from `term::commands::buffers`.
Editor mode keymaps and their menu and binding labels also belong to `term`,
where static commands, typable commands, and macros are resolved and executed.
They reuse input types from `ui-core`; `command-line` only parses command arguments.

## Pickers and pane drawing

`term::ui::highlights` prepares syntax, diagnostic, selection, link, bracket,
and snippet highlight layers from explicit documents, viewports, and themes.
Editor panes and picker previews call it directly. Parser highlights are adapted to
a stream of character positions and resolved styles before drawing. The text
renderer receives explicit whitespace and indentation settings instead of a
document. `text-render` owns the drawing loop and generic decoration interface.
Feature decorations stay in `term`; buffer writing helpers live in `ui-core` and
are re-exported by `tui` for frontend widgets. `EditorView` owns input, popup presentation, and frame preparation. Its private
`PaneRenderer` owns pane drawing, visible image state, and progress spinners. Frame
preparation performs resize and debugger refresh effects before drawing; the
renderer receives an immutable editor plus explicit focus, cursor-ownership,
color, and area inputs. Drawing does not receive a mutable compositor context.

Picker matching, input, and composition live in `term::ui::picker`. Its private
`preview` module owns preview caches, loading, cancellation, asynchronous
publication, and rendering. Dynamic query scheduling remains in `handlers`. Query callbacks validate
the originating picker's generation and query before restarting its provider.
Prompt cleanup captures the prompt instances present at the focus change; queued
cleanup cannot remove a later prompt in the same application.

The private picker `results` module owns active and pending matchers, publication,
generation invalidation, and navigation restoration. Rendering and input remain
in the picker; provider adapters request append or replacement updates through that result owner.
Append injects only new rows and preserves the selected row as matching changes
its rank. Replacement keeps the old snapshot visible until the new snapshot is
matched, then restores selection at publication.

The private picker `paged` module owns demand, one in-flight request, retry,
cancellation, and a soft retained-row budget for history and branch adapters.
Adapters own source cursors and invalidation. Refreshes stage enough rows to
replace the visible prefix together; ordinary continuation appends. Native VCS
workers share immutable rows with the matcher so cursor replay does not duplicate
metadata. Source completion is explicit and independent of matcher activity or
producer-handle lifetime; obsolete producers cannot report into a newer query.

## Terminal rendering

Native change review uses immutable source-mapped rows from `text-diff`.
`view::features::change_review` captures Git and buffer inputs, source
language resources, and a shared execution budget. Full reviews are pathless,
read-only `Document`s in the ordinary pane tree. Their coordinator owns snapshots,
cancellation, and publication; callbacks target a document rather than the focused
view. `buffer::Buffer::apply_without_history` advances text identity without
creating undo history. The document maps selections and viewport anchors before
publishing each refresh. Editing, history, path assignment, reload, and forced
saves enforce the document's content policy independently of terminal keybindings.
`Document::display_metadata` exposes source paths and buffer kinds independently
of filesystem identity. Review names contain only the source and comparison;
independent snapshots have stable instance numbers. The editor disambiguates tab
labels across its document set, while the terminal renders live comparison counts
and loading state in the statusline.

`term::ui::change_review` retains compact picker/popup presentation and supplies
review-specific line backgrounds and token overlays to the normal editor renderer.
Review sources cache one comparison and the before/after syntax trees initialized
by the owning worker with the ordinary language loader and parse budgets.
`text-diff` reuses those trees for bounded, automatic syntax emphasis, so review
comparison and highlighting share the same parses. Missing or unusable syntax
keeps exact textual emphasis without configuration or an engine selector.
The terminal queries visible source ranges and maps syntax styles onto review
rows; injected languages and multiline context come from the complete snapshots.
Highlight scopes resolve against the current theme. Unified rows never become a
source syntax tree or bind source services.
Shared gutter layout and drawing use the same projected source rows. Review
buffers reuse native movement, search, selection, yanking, view navigation, and
buffer lifecycle. Source navigation validates the captured after-side before
applying line numbers. Git status and rename resolution remain in `vcs`.

`term::compositor` owns components, layers, input dispatch, and render orchestration.
`term::ui` owns widgets and conversions into Ratatui text and buffers. `tui` owns
the backend and terminal rendering integration; `ui-core` supplies shared value
types. A shared editor feature publishes state or a typed event, and the frontend
chooses the widget, labels, layout, and interaction.

The application owns one frame deadline: input requests an immediate frame and
background updates coalesce for 33 ms. A newly visible document can share one
16 ms syntax grace period with other visible panes. The ordinary event loop
continues serving input, callbacks, saves, and editor events during that grace;
drawing never runs a nested event pump. Callback batches remain bounded.

Components prepare work in `update(area, &mut Context)` before drawing. Containers
pass their actual child areas through both phases. Updates may mutate the editor,
admit previews, tick matching, and submit jobs; `render` receives `DrawContext`
with read-only editor/configuration access and no job queue. Drawing may update
local layout, scroll, and presentation caches. `update_and_render` runs both phases
for standalone component consumers. Pending-render checks only observe state.

The focused pane returns the cursor position of its rendered grapheme through
`DrawContext`. An absent position is authoritative for that frame. Popup drawing,
completion descriptions, and cursor-owner resolution use this output; no cursor
cache or reset protocol lives in `Editor`. Outside drawing, `Editor::cursor`
computes an uncached source-to-screen transform. The existing formatter and
annotation mapping remain the only document layout model.

The topmost component that declares cursor ownership controls the active cursor
for the frame. Decorative overlays preserve the owner below them. After rendering,
the owner returns a `tui::terminal::Cursor`: a software cursor with a hidden terminal
position for input methods, a native cursor with a shape, or no cursor. Only
`draw_with_cursor` applies that state to Ratatui and the backend. Backend shape
changes do not change visibility, and showing a cursor does not reset its shape.
The editor draws themed block cursors by default; `editor.cursor.block-rendering`
can opt the active primary block cursor into terminal rendering. Secondary
markers remain software blocks. Active bars, underlines, and prompt cursors use
the terminal. When a prompt owns the cursor, the editor keeps its previous
position visible with a software block.

`Surface` is like a buffer to which widgets draw themselves to, and the
surface is then rendered on the screen on each cycle.

`Rect`s are areas (simply an x and y coordinate with the origin at the
screen top left and then a height and width) which are part of a
`Surface`. They can be used to limit the area to which a `Component` can
render. For example if we wrap a `Markdown` component in a `Popup`
(think the documentation popup with space+k), Markdown's render method
will get a Rect that is the exact size of the popup.

Widgets are called `Component`s internally, and you can see most of them
in `crates/term/src/ui`. Some components like `Popup` and `Overlay` can take
other components as children.

`Layer`s are how multiple components are displayed, and is simply a
`Vec<Component>`. Layers are managed by the `Compositor`. On each top
level render call, the compositor renders each component in the order
they were pushed into the stack. This makes multiple components "layer"
on top of one another. Hence we get a file picker displayed over the
editor, etc.
