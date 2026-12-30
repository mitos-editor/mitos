# Plugin API

> [!WARNING]
> The plugin API is experimental and may change between Mitos releases.

Start with [Write a plugin](./writing-plugins.md) or try the
[examples](./plugin-examples.md).

## Compatibility

Run `ms --health --summary` and look for **plugin API**. The
[Rust SDK](https://crates.io/crates/mitos-plugin) and the
WebAssembly interface (WIT) share this version.

Patch releases such as `0.5.0` and `0.5.1` work together. When the major or minor
version changes, update your [SDK](./writing-plugins.md#create-the-project)
or WIT bindings, then rebuild and reinstall your plugin.

API 0.5 uses one callback for all language providers. If you generate
bindings from WIT, register each provider with `register-provider` and
return its matching `contribution` from `provide`. For example, a symbols
provider returns `symbols` even when its list is empty.

Leave `manifest-version = 1` in `plugin.toml`. It describes the file format.

In Rust, move the language name to `editor.language(name)`. For example,
`editor.hover("go", handler)` becomes `editor.language("go").hover(handler)`.
Formatters now take `|ctx, text|`. Use `|_, text|` if you only need the text.

### Use a local SDK

If you're testing an unreleased API, use the SDK from the same checkout
you used to [build Mitos](./building-from-source.md). With `mitos` and
`text-tools` side by side, replace the dependency in `text-tools/Cargo.toml`.

```toml
mitos-plugin = { path = "../mitos/crates/plugin-sdk" }
```

## Rust callbacks

Register commands, hooks and language features in `setup`. The first
argument to each callback is a context (`ctx`) that determines what it
can do.

To try the Rust snippets below, start with the
[tutorial project](./writing-plugins.md). Put registrations such as
`editor.command(...)` in `setup` and calls such as `ctx.storage()` inside
a callback. Import the types you use from `mitos_plugin`, for example
`use mitos_plugin::{Arg, Flag, Plugin};`.

| Register with | Context | What you can do |
| --- | --- | --- |
| `editor.command` | `&CommandContext` | Read and edit text, change selections, inspect syntax, run tools, report diagnostics, show a message, or open a picker |
| `editor.on` | `&DocumentContext` | Read a document, react to changes, or report diagnostics |
| `editor.on_workspace_open` | `&WorkspaceOpenContext` | Read settings and saved values or start a watcher |
| `editor.on_workspace_close`, `editor.on_config_change`, `editor.on_files_changed` | `&WorkspaceContext` | Read settings and saved values |
| `editor.completer` | `&CompletionContext` | Suggest arguments using settings and saved values |
| `editor.language(name)` providers | `&ProviderContext` | Read the document and return results for one feature |
| `editor.picker` | `&PickerContext` | Run tools, return matching rows, or choose an action |
| `editor.preview` | `&PreviewContext` | Read saved values or run trusted tools to preview a row |

All contexts can call `ctx.workspace_root()?`. Run `cargo doc --open` in your
Rust project to browse the SDK.

Give each command a unique name. Mitos names document hooks automatically.
Use `.name("check-json")` to give a hook a stable name in diagnostics.
A [hook](./plugin-examples.md#check-a-file-on-open-and-save) can listen to
several events. Use `.language("json")` to limit it to one language.

Keep hooks short. Busy plugins can miss events. If a command reports that
the plugin is busy, try again when the hook finishes.

## Read settings

Use `ctx.settings()?` in any callback that receives a context. It reads
`[plugins.<name>.config]` from the user's `config.toml`. You get the contents of that table, or an
empty object if it's missing. Settings can use up to 64 KiB of JSON.

For example, add `serde = { version = "1", features = ["derive"] }` to your
dependencies. Add the following to `setup` to read the
[labels setting](./plugins.md#configure-a-plugin).

```rust,ignore
#[derive(serde::Deserialize)]
struct Settings {
    labels: Option<String>,
}

editor.command("labels", "Show jump labels", |ctx, _| {
    let settings: Settings = ctx.settings()?;
    ctx.ui().message(settings.labels.as_deref().unwrap_or("asdfghjkl"))
});
```

## Remember a value

Store small preferences such as the last repository used in a workspace.

```rust,ignore
let state = ctx.storage().workspace();
let previous = state.get::<String>("repository")?;
state.set("repository", "mitos-editor/mitos")?;
```

Use `ctx.storage().user()` to share values across workspaces or
`ctx.storage().session()` to keep them in memory until the plugin reloads.
Call `state.remove("repository")?` to forget a value. Language providers
and argument completers can read values but cannot change them.

Each scope holds up to 64 KiB of JSON per plugin. Writes take effect
immediately. Mitos saves persistent values as plain text, so avoid storing
secrets.

## Command arguments

| Method | Effect |
| --- | --- |
| `.required("name")` | Require one positional argument |
| `.optional("name")` | Accept another argument after the required ones |
| `.prompt("name", "New name")` | Ask for this argument when omitted |
| `.required(Arg::new("path").completion(Completion::File))` | Complete file paths for this argument |
| `.flag("verbose")` | Accept `--verbose` and expose it through `args.flag("verbose")` |
| `ctx.count()`, `ctx.register()` | Read the count or register supplied with a keybinding, or `None` if omitted |

Commands take no arguments by default. Call `.variadic()` to accept extra
values. Read required and prompted arguments with `args.require("name")?`.
If the name is wrong, Mitos displays an error. Use `args.get("name")`
for an optional value, `args.integer("limit")?` for a number or
`args.positionals()` for all positional arguments in order.

Use `.alias("check")` to give a command a second name. To limit where a
command is available, use `.language("go")`, `.filename("*_test.go")` or
`.requires_selection()`.
A `.default_key("F6")` works in normal mode only when the key is unbound.

```rust,ignore
editor.command("list", "List items", |ctx, args| {
    let owner = args.flag_value("owner").unwrap_or("me");
    ctx.ui().message(&format!("{} for {owner}", args.require("state")?))
})
.required(Arg::new("state").choices(["open", "closed"]))
.optional(Arg::new("limit").integer())
.flag(Flag::new("owner").value());
```

Try `:text-tools.list open 10 --owner=team`. Mitos completes the choices
and checks the state and integer before running the command.

For suggestions that depend on settings or saved state, register a
completer. It can suggest up to 256 values. Users can still enter their
own value.

```rust,ignore
let repos = editor.completer("repositories", |ctx, _input| {
    Ok(ctx.storage().user().get("recent")?.unwrap_or_default())
});
editor.command("browse", "Browse a repository", |ctx, args| {
    ctx.ui().message(args.require("repository")?)
}).required(Arg::new("repository").complete(&repos));
```

## Code actions and prompts

Add `.code_action(...)` to show a command in the code action menu. This
example asks for a branch name and displays it without changing any files.

```rust,ignore
editor.command("rename", "Rename the branch", |ctx, args| {
    ctx.ui().message(&format!("New name: {}", args.require("name")?))
}).prompt("name", "New name").code_action("Rename branch");
```

The prompt declares its argument. Replace `.optional("name").prompt("New name")`
with `.prompt("name", "New name")`. Required arguments can come first. A prompted
command cannot take another optional argument or a variadic tail.

If you pass a name on the command line, Mitos skips the prompt. Press Escape
to cancel. Use `.confirm("Delete branch?")` instead to require a yes before
running a command. Language and selection filters also apply in the menu.

Use `editor.language(name).code_actions` when a command only makes sense at certain
places. Mitos shows the action in `Space a` when the primary cursor is
inside the range. For example, offer a command called `explain` on the
first heading marker.

```rust,ignore
editor.language("markdown").code_actions(|ctx| {
    Ok(if ctx.document().line(0)?.starts_with("# ") {
        vec![CodeAction::new(0..1, "Explain this heading", "explain")]
    } else {
        vec![]
    })
});
```

Register the command in the same plugin without required arguments.
Its language, selection and other filters still apply.

If the question depends on a result, register a private response handler.
Only the original command appears in the palette.

```rust,ignore
let show = editor.response(|ctx, name| ctx.ui().message(name));
editor.command("check", "Check the selected name", move |ctx, _| {
    let name = ctx.document().word_at_cursor()?;
    ctx.ui().confirm(&format!("Use {name}?"), show, &name)
});
```

Use `ctx.ui().input("Name", show)` to pass the entered text to the same
handler. Cancelling either prompt skips the handler.

## Text and selections

For a binary document, `ctx.document().info()` still returns metadata.
Reading text, converting positions, inspecting syntax and reporting
diagnostics at document ranges require a text document.

Each command reads the text and selections as they were when it started.
Choose one operation per command. You can edit text, change selections,
or report diagnostics. A second operation returns an error. Use `?` to
return the error and discard pending edits.

Mitos applies edits only if the command succeeds and the view, document,
text, and selections are unchanged. A command can also open one picker and
call `ctx.ui().message`. Only the last message appears.

| Method | Result |
| --- | --- |
| `ctx.document().info()` | Language, file name, path when available, and whether the document has unsaved edits |
| `ctx.document().contents()?` | The whole document, up to 256 KiB |
| `ctx.document().range()?` | The whole character range, including line endings, even for documents over 256 KiB |
| `ctx.document().line_range(0)?` | First line’s character range, excluding its line ending |
| `ctx.document().text(2..8)?` | Just the characters in that range, even in a large file |
| `ctx.document().line(0)?`, `ctx.document().line_count()?` | First line without its line ending, or the number of lines |
| `ctx.document().line_at_cursor()?`, `ctx.document().word_at_cursor()?` | Current line or inner word at the primary cursor |
| `ctx.document().position(offset)?`, `ctx.document().offset(position)?` | Convert between character offsets and zero-based lines and character columns |
| `ctx.selection().get()?` | All ranges in document order, including empty cursors, and the zero-based `primary` index |
| `ctx.selection().cursor()?` | The primary cursor's character offset |
| `ctx.selection().cursor_position()?` | Its zero-based line and character column |
| `ctx.selection().texts()?` | Text of each nonempty selection |
| `ctx.selection().transform(f)` | Apply `f` to each nonempty selection |
| `ctx.selection().replace(&texts)` | Replace each nonempty selection with the corresponding string |
| `ctx.selection().set(&selection)` | Set the ranges and choose the primary one |
| `ctx.document().edit(&edits)` | Apply a list of `TextEdit` values in one undo step |

Offsets count Unicode scalar values from zero. The end of a text range is
exclusive. For example, `1..2` in `aéz` covers `é`. An empty edit range inserts
text. An empty replacement deletes the range.

A selection runs backward if its `head` comes before its `anchor`. Equal
offsets place a cursor. Keep both ends on grapheme boundaries to avoid
splitting characters. A block cursor covers the next grapheme if there is one.

Supply up to 1,024 non-overlapping ranges or edits in document order. The
limit for selected text or replacement text is 256 KiB in total.

## Open a document

Open a draft when the user needs to edit several lines. For example, start
with a template for an issue description.

```rust,ignore
ctx.ui().open_document(
    DocumentSpec::new()
        .title("New issue")
        .language("markdown")
        .text("## What happened?\n\n## Steps to reproduce\n"),
)?;
```

The user can undo the initial text or save it with `:write notes.md`. The title
is a label, never a file path. Each draft opens in the workspace that created
it. A command can open one document, picker or prompt. Text can be up to 256 KiB.

### Reopen a draft or refresh a result

Use a key to return to the same document. For example, give each pull
request its own key and attach its destination as JSON.

```rust,ignore
ctx.ui().open_document(
    DocumentSpec::new()
        .kind("pr-description")
        .key(format!("{repo}#{number}"))
        .title(format!("Edit {repo}#{number}"))
        .language("markdown")
        .text(description)
        .data(&(repo, number))?,
)?;
```

Reopening a draft keeps its edits, undo history and original data. Only
your plugin's commands can read that data with `ctx.document().data()?`.
The data can be up to 16 KiB. Saving the draft as a file removes its
plugin data and identity. Closing the document releases the key.

Use `.read_only()` for output the user can search and copy. Opening it
again replaces the contents. A key belongs to one plugin, workspace and
document kind. Use a separate key for a draft and its read-only preview.

```rust,ignore
ctx.ui().open_document(
    DocumentSpec::new().key("response").title("Response")
        .language("json").text(body).read_only(),
)?;
```

### Add a command to a document

Use `.for_document("pr-description")` to offer a command only in your
plugin's PR drafts. Two open drafts can use the same command. Each one
keeps its own repository and PR number.

```rust,ignore
editor.command("submit", "Update PR description", |ctx, _| {
    let (repo, number): (String, u64) = ctx.document().data()?;
    let body = ctx.document().contents()?;
    let result = ctx.process().run_with(
        &["gh", "pr", "edit", &number.to_string(), "--repo", &repo, "--body-file", "-"],
        ProcessOptions {
            directory: WorkingDirectory::Workspace,
            stdin: Some(body),
            ..Default::default()
        },
    )?;
    if !result.success() {
        return Err(result.stderr);
    }
    ctx.document().mark_submitted()
})
.for_document("pr-description")
.code_action("Update PR description")
.confirm("Publish this description?");
```

The command sends the draft through standard input in the trusted
workspace. Call `mark_submitted()` only after the update succeeds. The
draft stays open and can be closed without a save prompt. If the command
fails or the text changes while it runs, your edits stay unsaved.

You can also suggest a normal mode key with `.default_key("R")`.
Existing bindings take priority.

## Inspect syntax

`ctx.syntax()` returns `Some(syntax)` when the snapshot has a syntax tree.
It returns `None` while the first tree is being built or if the language
has no grammar. A command that needs syntax can tell the user why it
cannot run. A document-wide provider can return an empty list and let
Mitos call it again when the tree is ready.

`syntax.tag_at_cursor("function", "^Test")?` finds the innermost matching
function around the cursor. The second argument is a regular expression
matched against the name. A match gives you the `name`, `kind`, and `range`.

`syntax.path(ctx.selection().cursor()?)?` returns up to 64 named syntax nodes at the
cursor, starting with the innermost. Each has a `kind` and a `range`.

Call `syntax.nodes("field_declaration", range)?` to find Go fields
inside a struct. Results are in document order, with up to 1,024 matches.
Add `.inside("struct_type")` to the command to make it available only
when the cursor is inside a struct. The same condition applies to its
code action and key binding.

## Editor events

Use `editor.on` to react to document changes, focus, selection, mode or
idle time. For expensive work, use `Idle` to wait until typing stops.

```rust,ignore
editor.on([Event::DocumentChange, Event::Idle], |ctx, event| {
    if event == Event::Idle && let Some(selection) = ctx.selection() {
        let line = selection.cursor_position()?.line;
        ctx.storage().session().set("line", &line)?;
    }
    Ok(())
});
```

Repeated events for the same document can be combined while a plugin is
busy. In document hooks, `ctx.selection()` returns `None` on open, save and
close, and whenever the document has no focused text view. A single empty
cursor still counts as a selection. A `DocumentClose` hook can still read
the final text. Use `on_config_change` to refresh
settings and `on_workspace_close` when switching to another workspace.

In trusted workspaces, use `editor.on_files_changed` to react to files
that match a workspace-relative glob. The hook runs once per matching batch
from Mitos's file watcher. The editor's ignore rules still apply.

```rust,ignore
editor.on_files_changed("manifest", "**/Cargo.toml", |ctx| {
    ctx.storage().session().remove("packages")?;
    ctx.refresh_providers()
});
```

## Show progress and status

While a job runs, call `ctx.process().progress_count("Tests", done, Some(total))?`.
Use `None` if you only know how many finished. Mitos skips rapid updates.

To keep the result visible after the command finishes, call
`ctx.set_statusline("Tests passed")?`. Users can add `"plugins"` to
`editor.statusline.left` or `editor.statusline.right`. Each plugin has
one short label. Clear it with `ctx.set_statusline("")?`.

## Formatting

Register a formatter for a language to use it with `:format` and format on
save. Return the formatted text or an error. For example, this formatter
turns each tab into four spaces.

```rust,ignore
editor.language("markdown").formatter(|_ctx, text| {
    Ok(text.replace('\t', "    "))
});
```

An external formatter configured for the language takes priority. Mitos
uses the first matching plugin formatter, ordered by plugin name and then
by registration order. If none matches, Mitos tries the language server.
Plugin formatters receive the text in memory, including unsaved edits.
Use `ctx.settings()?` to read preferences and `ctx.document().info()` to
choose formatting based on the file name.

## Suggest completions

Use `editor.language(name).completions` to add suggestions to the regular completion menu.
For example, type `fix` in a Markdown document and press `Ctrl-x` in insert
mode to see this suggestion alongside matches from other sources.

```rust,ignore
editor.language("markdown").completions(|_ctx, _position| {
    Ok(vec![CompletionItem::new("fixme")
        .insert_text("FIXME")
        .kind("keyword")
        .documentation("Mark a problem to fix later.")])
});
```

Mitos filters by label and inserts the label unless you supply `insert_text`.
It uses your normal completion settings for previews and word replacement.
The callback receives a read-only document and the primary cursor position.
Return up to 256 single-line suggestions per request.

## Language features

Register related features together with `editor.language(name)`. Mitos
requests hover text at the cursor. It refreshes links, code lenses, text
objects, symbols, highlights and code actions when the document changes,
when syntax information becomes available and when you save.

If a command or hook changes the data behind these features, call
`ctx.refresh_providers()?`. For example, after reading the Git remote,
refresh your links so that `#42` opens the right repository without waiting
for an edit. Only your plugin's document-wide providers refresh.

```rust,ignore
let mut markdown = editor.language("markdown");
markdown.hover(|ctx, position| {
    let line = ctx.document().line(position.line)?;
    Ok(line.starts_with("# ").then(|| "Top-level heading".into()))
});

markdown.document_links(|ctx| {
    let line = ctx.document().line(0)?;
    let mut links = Vec::new();
    if line.starts_with("Mitos") {
        links.push(DocumentLink::new(0..5, "https://mitos.dev"));
    }
    Ok(links)
});
```

Press `gf` on the word `Mitos` at the start of the first line to follow
the link.

A code lens suggests a command beside a line. Use a command registered with
`editor.command` that accepts zero arguments. Press `Space l` on that line
to choose a command. This example assumes you have registered a
command called `test` in the same plugin.

```rust,ignore
editor.language("go").code_lenses(|ctx| {
    let Some(syntax) = ctx.syntax() else {
        return Ok(Vec::new());
    };
    let range = ctx.document().range()?;
    Ok(syntax.nodes("function_declaration", range)?
        .into_iter()
        .map(|node| CodeLens::new(node.range.start, "Run tests", "test"))
        .collect())
});
```

Use `editor.language(name).symbols` to add entries to the document symbol picker
(`Space s`). Each entry has a kind, a name and a character range to
select. The range must be nonempty.

```rust,ignore
editor.language("markdown").symbols(|ctx| {
    let line = ctx.document().line(0)?;
    Ok(if line.starts_with("# ") {
        vec![SyntaxTag::new("section", line, ctx.document().line_range(0)?)]
    } else {
        vec![]
    })
});
```

Use kinds such as `section`, `function` or `class`. Mitos includes your
entries alongside symbols from the language server or syntax tree.

With `editor.language(name).text_object`, choose an unused key and return the inner and
outer ranges. For example, `TextObject::new(1..4, 0..5)` describes `(abc)`.
With the key `q`, use
`miq` to select `abc` or `maq` to include the parentheses. Built-in keys
take precedence.

## Decorate text

Use `editor.language(name).highlights` to keep a language's highlights up to date as
you edit. Return a list of `Decoration::highlight` values. Each one
pairs a character range with a theme scope.

```rust,ignore
editor.language("markdown").highlights(|ctx| {
    Ok(if ctx.document().line(0)?.starts_with("# ") {
        vec![Decoration::highlight(0..1, "keyword")]
    } else {
        vec![]
    })
});
```

Use a decoration layer for changes you want to control from a command.

Use theme scopes to highlight ranges, add text between characters or put
a one-cell marker beside a line. Offsets count characters from zero.

```rust,ignore
let reviews = editor.decorations("reviews");
editor.command("review", "Mark the first three characters", move |ctx, _| {
    ctx.decorations(reviews).set(&[
        Decoration::highlight(0..3, "warning"),
        Decoration::virtual_text(3, " needs review", "comment"),
        Decoration::gutter(0, '!', "warning"),
    ])
});
```

Use `Decoration::conceal(0..2)` to hide the opening markers in `**bold**`,
or `Decoration::replace(0..3, "☑")` to display `[x]` as a checkbox. Each
range must stay on one line and cover whole characters, including combining
marks. The original text appears on every line with a cursor. Copying and
saving always use the source text. Folds take priority over decorations.

A batch replaces only that layer in the current document. Use
`ctx.decorations(reviews).clear()` to clear it. Mitos clears all layers on
edits and plugin reload. A plugin can use up to 16 layers.

## Diagnostics

Use `Diagnostic::error`, `warning`, `info`, or `hint` with a location and
a message. For example, `Diagnostic::warning(0..4, "Unused name")`
marks the first four characters of the current document.

`ctx.set_diagnostics(&findings)` replaces the previous results for that
command or hook. Pass `&[]` to clear them. Report up to 256 findings at
once, all using document ranges or all using file positions.

After [running a tool](./plugin-examples.md#run-a-tool), pass a `FilePosition`
for a saved file in the tool's working directory. Both the line and the
optional UTF-8 byte column start at one. Use `None` if the tool only reports
a line.

```rust,ignore
let at = FilePosition::new("src/main.rs", 12, Some(5));
ctx.set_diagnostics(&[Diagnostic::error(at, "Unknown name")])?;
```

Report the findings before running another tool in a different directory.
They appear in workspace diagnostics even for unopened files.
Mitos skips symbolic links, unsaved edits, and files modified at or after
the start of the check.

When several commands report the same problems, give them a shared group.
For example, register `let tests = editor.diagnostics("tests");` in setup.
Both a test command and a rerun command can call
`ctx.diagnostics(tests).set(&findings)?` on failure and
`ctx.diagnostics(tests).clear()?` on success. Each plugin can register
up to 16 groups.

## Pickers

Use `ctx.ui().pick` for a [fixed list](./plugin-examples.md#open-a-picker) or
`editor.picker` and `ctx.ui().open_picker` for [live search](./plugin-examples.md#search-as-the-user-types).
Pass up to 256 rows with unique IDs. To display extra information, add up to
six `PickerDetail` labels per row. Include the meaning in the label text so
the row makes sense without colour.

| Action | Result |
| --- | --- |
| `PickerAction::Message(text)` | Show a status message |
| `PickerAction::Copy(text)` | Copy one line to the system clipboard when the user chooses the action |
| `PickerAction::open_file(path, line)` | Open a workspace file, optionally at a one-based line |
| `PickerAction::OpenUrl(url)` | Open an HTTP or HTTPS link without credentials in the browser |

### Previews, columns and actions

Add `.columns(["author"]).preview()` to your picker. In the search
callback, return the author, preview and actions with each item.

```rust,ignore
let issue = PickerItem::new(id, title)
    .column(author)
    .preview(body)
    .action("Open issue", PickerAction::OpenUrl(url));
Ok(Page::new([issue]).has_more(has_next_page))
```

To highlight preview text, choose the language when you open the picker.
Pass a title for the defaults, or use `PickerOptions` in its place to
configure a preview or callbacks for this picker. Both `ctx.ui().pick`
and `ctx.ui().open_picker` accept the same options. Mitos checks the
whole request before opening the picker.

```rust,ignore
let options = PickerOptions::new("Issues").preview(Preview::code("markdown"));
ctx.ui().open_picker(&issues, options, &[])?;
```

This highlights the body supplied by each row's `.preview(body)`. Text
appears immediately while Mitos loads the grammar.

For a native file preview, use `PickerOptions::new("Files").preview(Preview::Files)`
and give each row a `.location(path, Some(line))`. Fixed choices with an
open-file action already have a location. Use one-based lines and paths
relative to a trusted workspace. The preview includes unsaved changes in
open documents.

If a preview is expensive, register a callback during setup. It receives
the selected row ID and a `PreviewContext`. Previews can read storage
and run tools in a trusted workspace. Save any shared data in the search
callback, since previews cannot write to storage. Mitos cancels outdated
requests and shows the row's own preview while it waits.

```rust,ignore
let details = editor.preview(Some("markdown"), |ctx, id| load_body(ctx, id));
editor.command("browse", "Browse issues", move |ctx, _| {
    let options = PickerOptions::new("Issues").preview(details.clone());
    ctx.ui().open_picker(&issues, options, &[])
});
```

Use `None` for plain text and return up to 256 KiB. Use stable IDs that
identify the result even when the query changes.

Press Alt-a for row actions. Use `.location(path, line)` to attach a file location
to a search result. Use Alt-m to mark file locations and Ctrl-q
to send them to the quicklist. With no marks, Ctrl-q exports all matching
locations. Fixed file choices supply their own location.

Use a response handler when a row needs to do more than open a file or
copy text. It receives the row ID and can ask for input or run a command's
normal editing operations.

```rust,ignore
let reply = editor.response(|ctx, id| reply_to_issue(ctx, id));
editor.command("browse", "Browse issues", move |ctx, _| {
    let options = PickerOptions::new("Issues").action("Reply", reply);
    ctx.ui().open_picker(&issues, options, &[])
});
```

This adds **Reply** to Alt-a on every row. Use `.on_select(handler)` to
handle Enter. Split keys still run the original action. Both methods work
in fixed lists and live searches.

The last parameter of the search callback is a `PickerQuery`. Use
`query.text` for the search text and `query.page` for the zero-based page
that used to come from `ctx.page()`. Return
`Page::new(items).has_more(true)` when another page is available. Mitos loads up to
eight pages of 256 rows each per query. Give every row a unique ID.

### Send results to the quicklist

In a trusted workspace, a command can call `ctx.ui().quicklist(&files)?`
to replace the quicklist without opening a picker. Pass up to 256
`FileTarget` values with workspace-relative paths and optional one-based
line numbers. An empty list clears the quicklist. If any file is invalid,
the existing list stays in place.

## External programs

[Trust the workspace](./workspace-trust.md) before running a program. Use
`ctx.process().run` in commands and pickers. In a document hook, check
`if let Some(process) = ctx.process()` first. A closing document cannot
start a program. Mitos captures
up to 512 KiB each from standard output and standard error. Exceeding either
limit returns an error. To ignore a stream, use `ctx.process().run_with` and
set the corresponding field in `ProcessOptions` to `OutputMode::Discard`.

Use `ctx.process().executable_exists("go")?` to check for a tool.
Pass input directly to a command to work on unsaved changes in a file.
For example, this sends the current text to `gofmt`. The formatted text
is in `output.stdout` if `output.success()`. The document stays
unchanged until you apply the result.

```rust,ignore
let output = ctx.process().run_with(&["gofmt"], ProcessOptions {
    stdin: Some(ctx.document().contents()?),
    ..ProcessOptions::default()
})?;
```

Set `directory: WorkingDirectory::Workspace` to run from the project root.
Workspace-open hooks can also run a tool there. If a tool needs an output
file, use `let file = ctx.process().temporary_file()?;`. Pass `file.path()`
to the tool, then call `file.read()?`. Mitos removes the file at the end of
the callback. Each callback can create four files. Input and reads are
limited to 256 KiB each.

To start a watcher in the workspace root, register a workspace hook in `setup`.

```rust,ignore
editor.on_workspace_open("watch", |ctx| ctx.process().spawn(&["my-watcher"]));
```

Replace `my-watcher` with a program on `PATH`. The hook runs when you open a
workspace, reload the plugin, or change workspace trust. Mitos discards the
watcher's output and stops it when you leave the workspace, revoke trust,
reload the plugin, or exit.

### Stream a command’s output

Use `ctx.process().run_streaming` to show progress while a command runs.
Press Ctrl-c to cancel.

```rust,ignore
ctx.process().progress("Running tests")?;
let mut bytes = 0;
let code = ctx.process().run_streaming(&["go", "test", "./..."], |chunk| {
    if let JobEvent::Stdout(data) = chunk {
        bytes += data.len();
    }
    Ok(())
})?;
ctx.ui().message(&format!("Exit {code:?}, read {bytes} bytes"))
```

Chunks can split a line or a UTF-8 character. Buffer incomplete data before
decoding it. Return an error from the callback to stop the process. The
usual trust, timeout and output limits apply.

## WebAssembly reference

If you're using another language, generate bindings from the
[`wit/plugin.wit` file](https://github.com/mitos-editor/mitos/blob/main/crates/plugin-sdk/wit/plugin.wit)
in the SDK. Use the same release or Git revision as your editor. Expand an entry below
to see its signature or fields.

{{#include generated/plugin-api.md}}
