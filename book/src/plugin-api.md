# Plugin API

> [!WARNING]
> The plugin API is experimental and may change between Mitos releases.

Start with [Write a plugin](./writing-plugins.md) or try the
[examples](./plugin-examples.md).

## Compatibility

Run `ms --health --summary` and look for **plugin API**. The Rust SDK and
the WebAssembly interface (WIT) share this version.

Patch releases such as `0.2.0` and `0.2.1` work together. When the minor
version changes, update your [SDK](./writing-plugins.md#create-the-project)
or WIT bindings, then rebuild and reinstall your plugin.

Leave `manifest-version = 1` in `plugin.toml`. It describes the file format.

## Rust callbacks

Register commands and hooks in `setup`. Mitos passes each callback a context
(`ctx`) with the methods it can use.

| Register with | Context | What you can do |
| --- | --- | --- |
| `editor.command` | `&CommandContext` | Read and edit text, change selections, inspect syntax, run tools, report diagnostics, show a message, or open a picker |
| `editor.on` | `&DocumentContext` | Read a document, react to changes, or report diagnostics |
| `editor.on_workspace_open` | `&WorkspaceOpenContext` | Read settings and saved values or start a watcher |
| `editor.on_workspace_close`, `editor.on_config_change` | `&WorkspaceContext` | Read settings and saved values |
| `editor.picker` | `&PickerContext` | Run tools, return matching rows, or choose an action |

All contexts can call `ctx.workspace_root()?`. Run `cargo doc --open` in your
Rust project to browse the SDK.

Give each command and hook a unique name and keep it the same across runs.
A [hook](./plugin-examples.md#check-a-file-on-open-and-save) can listen to
several events. Use `.language("json")` to limit it to one language.

Keep hooks short. Busy plugins can miss events. If a command reports that
the plugin is busy, try again when the hook finishes.

## Read settings

Use `ctx.settings()?` in any callback to read `[plugins.<name>.config]`
from the user's `config.toml`. You get the contents of that table, or an
empty object if it's missing. Settings can use up to 64 KiB of JSON.

For example, add `serde = { version = "1", features = ["derive"] }` to your
dependencies, then define the settings your command accepts.

```rust,ignore
#[derive(serde::Deserialize)]
struct Settings {
    labels: Option<String>,
}

editor.command("labels", "Show jump labels", |ctx, _| {
    let settings: Settings = ctx.settings()?;
    ctx.message(settings.labels.as_deref().unwrap_or("asdfghjkl"))
});
```

## Remember a value

Store small preferences such as the last repository used in a workspace.

```rust,ignore
let state = ctx.storage(mitos_plugin::StorageScope::Workspace);
let previous = state.get::<String>("repository")?;
state.set("repository", "mitos-editor/mitos")?;
```

Use `User` to share values across workspaces or `Session` to keep them in
memory until the plugin reloads. Call `state.remove("repository")?` to
forget a value. Each scope holds up to 64 KiB of JSON per plugin. Writes
take effect immediately. Persistent values are plain text. Keep secrets out.

## Command arguments

| Method | Effect |
| --- | --- |
| `.required("name")` | Require one positional argument |
| `.optional("name")` | Accept another argument after the required ones |
| `.required(Arg::new("path").completion(Completion::File))` | Complete file paths for this argument |
| `.flag("verbose")` | Accept `--verbose` and expose it through `args.flag("verbose")` |
| `ctx.count()`, `ctx.register()` | Read the count or register supplied with a keybinding, or `None` if omitted |

Commands take no arguments by default. Call `.variadic()` to accept extra
values. Use `args.get("name")` for one value, `args.integer("limit")?` for
a number or `args.positionals()` for all positional arguments in order.

Add `.alias("check")` for a
second name in your plugin. Use `.language("go")`, `.filename("*_test.go")`
or `.requires_selection()` to limit where a command is available.
A `.default_key("F6")` works in normal mode only when the key is unbound.

```rust,ignore
editor.command("list", "List items", |ctx, args| {
    let owner = args.flag_value("owner").unwrap_or("me");
    ctx.message(&format!("{} for {owner}", args.get("state").unwrap()))
})
.required(Arg::new("state").choices(["open", "closed"]))
.optional(Arg::new("limit").integer())
.flag(Flag::new("owner").value());
```

Try `:text-tools.list open 10 --owner=team`. Mitos completes the choices
and checks the state and integer before running the command.

For suggestions that depend on settings or saved state, register a
completer. It runs on a worker and can suggest up to 256 values. Users
can still enter their own value. The callback receives a `CompletionContext`
with access to settings and saved values.

```rust,ignore
let repos = editor.completer("repositories", |ctx, _input| {
    Ok(ctx.storage(StorageScope::User).get("recent")?.unwrap_or_default())
});
editor.command("browse", "Browse a repository", |ctx, args| {
    ctx.message(&args.positionals()[0])
}).required(Arg::new("repository").complete(&repos));
```

## Code actions and prompts

Use the same command from the command line and the code action menu.

```rust,ignore
editor.command("rename", "Rename the branch", |ctx, args| {
    ctx.message(&format!("New name: {}", args.positionals()[0]))
}).optional("name").prompt("New name").code_action("Rename branch");
```

If you pass a name on the command line, Mitos skips the prompt. Press Escape
to cancel. Use `.confirm("Delete branch?")` instead to require a yes before
running a command. Language and selection filters also apply in the menu.

If the question depends on a result, ask from the callback. Give Mitos
the name of the next command in the same plugin. It runs only if the user
accepts. Mitos releases the worker while it waits for an answer.

```rust,ignore
editor.command("check", "Check the selected name", |ctx, _| {
    let name = ctx.word_at_cursor()?;
    ctx.confirm(&format!("Use {name}?"), "use", &[name])
});
editor.command("use", "Use a name", |ctx, args| {
    ctx.message(&args.positionals()[0])
}).required("name");
```

Use `ctx.prompt("Name", "use", &[])` to ask for text. The answer becomes
the last argument. Give the next command its arguments directly and leave
off the `.prompt()` and `.confirm()` modifiers.

## Text and selections

Each command reads the text and selections as they were when it started.
It can edit text, change selections, or report diagnostics once. A second
change returns an error. Use `?` to return the error and discard pending edits.

Mitos applies edits only if the command succeeds and the view, document,
text, and selections are unchanged. A command can also open one picker and
call `ctx.message`. Only the last message appears.

| Method | Result |
| --- | --- |
| `ctx.buffer_info()` | Language, file name, path when available, and whether the document has unsaved edits |
| `ctx.buffer_text()?` | The whole document, up to 256 KiB |
| `ctx.text(2..8)?` | Just the characters in that range, even in a large file |
| `ctx.line(0)?`, `ctx.line_count()?` | First line without its line ending, or the number of lines |
| `ctx.line_at_cursor()?`, `ctx.word_at_cursor()?` | Current line or inner word at the primary cursor |
| `ctx.position(offset)?`, `ctx.offset(position)?` | Convert between character offsets and zero-based lines and character columns |
| `ctx.selection()?` | All ranges in document order, including empty cursors, and the zero-based `primary` index |
| `ctx.cursor()?` | The primary cursor's character offset |
| `ctx.selected_texts()?` | Text of each nonempty selection |
| `ctx.transform_selections(f)` | Apply `f` to each nonempty selection |
| `ctx.replace_selections(&texts)` | Replace each nonempty selection with the corresponding string |
| `ctx.set_selection(&selection)` | Set the ranges and choose the primary one |
| `ctx.edit(&edits)` | Apply a list of `TextEdit` values in one undo step |

Offsets count Unicode scalar values from zero. The end of a text range is
exclusive. For example, `1..2` in `aéz` covers `é`. An empty edit range inserts
text. An empty replacement deletes the range.

A selection runs backward if its `head` comes before its `anchor`. Equal
offsets place a cursor. Keep both ends on grapheme boundaries to avoid
splitting characters. A block cursor covers the next grapheme if there is one.

Supply up to 1,024 non-overlapping ranges or edits in document order. The
limit for selected text or replacement text is 256 KiB in total.

## Inspect syntax

`ctx.tag_at_cursor("function", "^Test")?` finds the innermost matching
function around the cursor. The second argument is a regular expression
matched against the name. A match gives you the `name`, `kind`, and `range`.

`ctx.syntax_path(ctx.cursor()?)?` returns up to 64 named syntax nodes at the
cursor, starting with the innermost. Each has a `kind` and a `range`.
Without syntax information the tag lookup returns `None` and the path is
empty.

## Editor events

Use `editor.on` to react to document changes, focus, selection, mode or
idle time. For expensive work, use `Idle` to wait until typing stops.

```rust,ignore
editor.on([Event::DocumentChange, Event::Idle], |ctx, event| {
    if event == Event::Idle {
        let line = ctx.position(ctx.cursor()?)?.line;
        ctx.storage(StorageScope::Session).set("line", &line)?;
    }
    Ok(())
});
```

Repeated events for the same document can be combined while a plugin is
busy. Document hooks can read the focused selection. A `DocumentClose`
hook can still read the final text. Use `on_config_change` to refresh
settings and `on_workspace_close` when switching to another workspace.

## Formatting

Register a formatter for a language to use it with `:format` and format on
save. Return the formatted text or an error. For example, this formatter
turns tabs into four spaces.

```rust,ignore
editor.formatter("markdown", |text| {
    Ok(text.replace('\t', "    "))
});
```

An external formatter configured for the language takes priority. Mitos
then tries the first matching formatter in plugin name and registration order, followed by
the language server. Plugin formatters run on the text in memory.

## Language features

Mitos requests hover text at the cursor. It refreshes document links and
text objects when the document changes. Register each feature separately.

```rust,ignore
editor.hover("markdown", |ctx, position| {
    let line = ctx.line(position.line)?;
    Ok(line.starts_with("# ").then(|| "Top-level heading".into()))
});

editor.document_links("markdown", |ctx| {
    let line = ctx.line(0)?;
    let mut links = Vec::new();
    if line.starts_with("Mitos") {
        links.push(DocumentLink::new(0..5, "https://mitos.dev"));
    }
    Ok(links)
});
```

Press `gf` on the word `Mitos` at the start of the first line to follow
the link.

With `editor.text_object`, choose an unused key and return the inner and outer ranges. For example,
`TextObject::new(1..4, 0..5)` describes `(abc)`. With the key `q`, use
`miq` to select `abc` or `maq` to include the parentheses. Built-in keys
take precedence.

## Decorate text

Use theme names to highlight ranges, add text between characters or put
a one-cell marker beside a line. Offsets count characters from zero.

```rust,ignore
ctx.set_decorations(&[
    Decoration::highlight(0..3, "warning"),
    Decoration::virtual_text(3, " needs review", "comment"),
    Decoration::gutter(0, '!', "warning"),
])?;
```

A new batch replaces the current callback’s decorations in that document.
Pass `&[]` to clear them. Mitos also clears them on edits and plugin reload.

## Diagnostics

Use `Diagnostic::error`, `warning`, `info`, or `hint` with a document range and
a message. `ctx.set_diagnostics(&findings)` replaces the previous results for
that command or hook. Pass `&[]` to clear them. Report up to 256 findings at
once, all using document ranges or all using file positions.

After [running a tool](./plugin-examples.md#run-a-tool), use `Location::File`
with a `FilePosition` for saved files in the tool's working directory. Supply
the file name, a one-based line number, and optionally a one-based UTF-8 byte
column. These findings appear in workspace diagnostics even for unopened files.
Mitos skips symbolic links, unsaved edits, and files modified at or after
the start of the check.

## Pickers

Use `ctx.pick` for a [fixed list](./plugin-examples.md#open-a-picker) or
`editor.picker` and `ctx.open_picker` for [live search](./plugin-examples.md#search-as-the-user-types).
Pass up to 256 rows with unique IDs. To display extra information, add up to
six `PickerDetail` labels per row. Include the meaning in the label text so
the row makes sense without colour.

| Action | Result |
| --- | --- |
| `PickerAction::Message(text)` | Show a status message |
| `PickerAction::open_file(path, line)` | Open a workspace file, optionally at a one-based line |
| `PickerAction::OpenUrl(url)` | Open an HTTP or HTTPS link without credentials in the browser |

### Previews, columns and actions

Call `ctx.picker_layout(&["author"], true)?` before opening a picker.
In the command or search callback, attach details to each row by ID.

```rust,ignore
ctx.describe_row(&item, &RowOptions {
    cells: vec![author],
    preview: Some(body),
    actions: vec![("Open issue".into(), PickerAction::OpenUrl(url))],
    ..Default::default()
})?;
```

Press Alt-a for row actions. Use Alt-m to mark file locations and Ctrl-q
to send them to the quicklist. With no marks, Ctrl-q exports all matching
locations. Fixed file choices supply their own location.

For a paged search, use `ctx.page()` starting at zero. Call
`ctx.more_results()` when another page is available. Mitos loads up to
eight pages of 256 rows each per query. Give every row a unique ID.

## External programs

[Trust the workspace](./workspace-trust.md) before running a program. Use
`ctx.run_process` for a command, document hook, or picker. Mitos captures
up to 512 KiB each from standard output and standard error. Exceeding either
limit returns an error. To ignore a stream, use `ctx.run_process_with` and
set the corresponding field in `ProcessOptions` to `OutputMode::Discard`.

To start a watcher in the workspace root, register a workspace hook in `setup`.

```rust,ignore
editor.on_workspace_open("watch", |ctx| ctx.spawn_process(&["my-watcher"]));
```

Replace `my-watcher` with a program on `PATH`. The hook runs when you open a
workspace, reload the plugin, or change workspace trust. Mitos discards the
watcher's output and stops it when you leave the workspace, revoke trust,
reload the plugin, or exit.

### Stream a command’s output

Use `ctx.run_streaming` for a command that takes time. Mitos runs it on a
worker. Press Ctrl-c to cancel. You can show progress while output arrives.

```rust,ignore
ctx.progress("Running tests")?;
let mut bytes = 0;
let code = ctx.run_streaming(&["go", "test", "./..."], |chunk| {
    if let JobEvent::Stdout(data) = chunk {
        bytes += data.len();
    }
    Ok(())
})?;
ctx.message(&format!("Exit {code:?}, read {bytes} bytes"))
```

Chunks can split a line or a UTF-8 character. Buffer incomplete data before
decoding it. Return an error from the callback to stop the process. The
usual trust, timeout and output limits apply.

## WebAssembly reference

If you're using a language other than Rust, generate bindings from the
[interface file](https://github.com/mitos-editor/mitos/blob/main/crates/plugin-sdk/wit/plugin.wit).
Use the file from the same revision as your editor. Expand an entry below
to see its signature or fields.

{{#include generated/plugin-api.md}}
