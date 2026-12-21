# Plugin examples

Start with the [`text-tools` project](./writing-plugins.md). Each example
replaces `src/lib.rs`. Save the file, then run `:plugin-dev .` from the
`text-tools` directory to try it.

## Add arguments and flags

Let the caller choose the brackets. With `hello` selected, run
`:text-tools.wrap '(' ')' --upper` to get `(HELLO)`. With no arguments,
`:text-tools.wrap` still gives you `[hello]`.

```rust,ignore
use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("wrap", "Wrap each selection", |ctx, args| {
        let left = args.first().map_or("[", String::as_str);
        let right = args.get(1).map_or("]", String::as_str);
        ctx.transform_selections(|text| {
            if ctx.flag("upper") {
                format!("{left}{}{right}", text.to_uppercase())
            } else {
                format!("{left}{text}{right}")
            }
        })
    })
    .optional("left")
    .optional("right")
    .flag("upper");
}

mitos_plugin::export!(setup);
```

Mitos shows the argument names in command help and checks the number of
arguments before running your command. `args` contains only the positional arguments. Use
`ctx.flag("upper")` to check for `--upper`. To pass a value that starts with
a hyphen, put `--` before it. See [Command mode syntax](./command-line.md).

## Edit several parts of a document

Use `ctx.edit` when the pieces of text you want to change are outside the
selection. This command inserts a Markdown heading before the first character
and a footer after the last. Run `:text-tools.notes`, then press `u` to undo
both insertions.

```rust,ignore
use mitos_plugin::{Plugin, TextEdit};

fn setup(editor: &mut Plugin) {
    editor.command("notes", "Add a heading and footer", |ctx, _| {
        let end = ctx.buffer_text()?.chars().count() as u32;
        ctx.edit(&[
            TextEdit::new(0..0, "# Notes\n\n"),
            TextEdit::new(end..end, "\n---\n"),
        ])
    });
}

mitos_plugin::export!(setup);
```

Count characters with `chars().count()`. Rust's `str::len()` counts bytes.
Both positions refer to the original text, so the second insertion doesn't
need to account for the length of the heading.

## Check a file on open and save

A hook runs when something happens in the editor. This one warns you when a
JSON file is empty. Open an empty `sample.json`. You should see
`Expected a JSON value`. Type `{}` and save the file to clear the warning.

```rust,ignore
use mitos_plugin::{Diagnostic, Event, Plugin};

fn setup(editor: &mut Plugin) {
    editor.on([Event::DocumentOpen, Event::PostSave], |ctx, _| {
        if ctx.buffer_text()?.trim().is_empty() {
            let warning = Diagnostic::warning(0..0, "Expected a JSON value");
            return ctx.set_diagnostics(&[warning]);
        }
        ctx.set_diagnostics(&[])
    })
    .name("check-json")
    .language("json");
}

mitos_plugin::export!(setup);
```

`.language("json")` limits the check to JSON files. `.name("check-json")`
gives the warning a source, `text-tools.check-json`. The same hook handles
both events, so the empty list on save clears the warning from opening the file.

## Open a picker

For a fixed list, give each row a unique ID, a label, and an action. Mitos
filters the rows as you type. In the `text-tools` project, run
`:text-tools.files` and select **Source** to open `src/lib.rs` at line 1.

```rust,ignore
use mitos_plugin::{PickerAction, PickerItem, Plugin};

fn setup(editor: &mut Plugin) {
    editor.command("files", "Open a plugin file", |ctx, _| {
        let source = PickerItem::new("source", "Source");
        let manifest = PickerItem::new("manifest", "Manifest");
        ctx.pick("Plugin files", [
            (source, PickerAction::open_file("src/lib.rs", Some(1))),
            (manifest, PickerAction::open_file("plugin.toml", None)),
        ])
    });
}

mitos_plugin::export!(setup);
```

Paths are relative to the workspace root and must point to existing files
inside it. You can also show a message or open an HTTP or HTTPS link.

### Search as the user types

Use `editor.picker` when the results depend on the query, for example when
you search with an external tool. The first function returns matching rows.
The second receives the chosen row's ID and returns an action, or `None` to
close the picker.

```rust,ignore
use mitos_plugin::{PickerAction, PickerItem, Plugin};

fn setup(editor: &mut Plugin) {
    let picker = editor.picker(
        "notes",
        |_, _, query| {
            let query = query.to_lowercase();
            Ok(["Introduction", "Examples"]
                .into_iter()
                .filter(|note| note.to_lowercase().contains(&query))
                .map(|note| PickerItem::new(note, note))
                .collect())
        },
        |_, _, id| Ok(Some(PickerAction::Message(format!("Picked {id}")))),
    );

    editor.command("browse", "Browse notes", move |ctx, args| {
        ctx.open_picker(&picker, "Notes", args)
    });
}

mitos_plugin::export!(setup);
```

Run `:text-tools.browse`, type `exam`, and press `Enter`. You should see
`Picked Examples`. The first query is empty. When the query changes or the
picker closes, Mitos cancels the previous search.

## Run a tool

In a [trusted workspace](./workspace-trust.md), a command or document hook
can run a program on `PATH`. Save the file first. The program runs in the
file's directory. Tools called from a picker run in the workspace root.

For example, open a saved file in a Git repository and run
`:text-tools.branch` to see your current branch.

```rust,ignore
use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("branch", "Show the current Git branch", |ctx, _| {
        let output = ctx.run_process(&["git", "branch", "--show-current"])?;
        if output.exit_code != Some(0) {
            return Err(output.stderr);
        }
        let branch = output.stdout.trim();
        ctx.message(if branch.is_empty() { "Detached HEAD" } else { branch })
    });
}

mitos_plugin::export!(setup);
```

Pass the program and each argument separately. A nonzero exit code is part
of the result, so you can handle it yourself. See the [Plugin API](./plugin-api.md)
for output limits, reporting problems in other files, and starting a
background process.
