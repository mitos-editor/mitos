# Plugin examples

Start with the [`text-tools` project](./writing-plugins.md). Try one example
at a time. Replace the contents of `src/lib.rs` with the example, save it,
then run `:plugin-dev .` in Mitos from the `text-tools` directory.

## Add arguments and flags

Choose the brackets when you run the command. With `hello` selected, run
`:text-tools.wrap '(' ')' --upper` to get `(HELLO)`. With no arguments,
`:text-tools.wrap` still gives you `[hello]`.

```rust,ignore
use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("wrap", "Wrap each selection", |ctx, args| {
        let left = args.get("left").unwrap_or("[");
        let right = args.get("right").unwrap_or("]");
        ctx.selection().transform(|text| {
            if args.flag("upper") {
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

Mitos shows argument names in command help and checks how many you pass.
Read each argument by name with `args.get`. Use `args.flag("upper")` to
check for `--upper`. Put [`--`](./command-line.md#flags) before a value that
starts with a hyphen.

## Edit several parts of a document

Use `ctx.document().edit` to change text outside the selection. Run `:text-tools.notes`
in a nonempty document to add a Markdown heading and footer. Press `u` to undo both changes.

```rust,ignore
use mitos_plugin::{Plugin, TextEdit};

fn setup(editor: &mut Plugin) {
    editor.command("notes", "Add a heading and footer", |ctx, _| {
        let end = ctx.document().range()?.end;
        ctx.document().edit(&[
            TextEdit::new(0..0, "# Notes\n\n"),
            TextEdit::new(end..end, "\n---\n"),
        ])
    });
}

mitos_plugin::export!(setup);
```

`range()?.end` gives the character offset just past the last character
without copying the document. Both edits refer to the original text, so
the footer position stays the same when you add the heading.

## Check a file on open and save

This hook checks for empty JSON files when you open or save them. Open an
empty `sample.json` to see the warning `Expected a JSON value`. Type `{}`
and save the file to clear it.

```rust,ignore
use mitos_plugin::{Diagnostic, Event, Plugin};

fn setup(editor: &mut Plugin) {
    editor.on([Event::DocumentOpen, Event::PostSave], |ctx, _| {
        if ctx.document().contents()?.trim().is_empty() {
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

`.name("check-json")` gives the warning a source, `text-tools.check-json`.
Passing `&[]` clears the previous warnings from that hook.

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
        ctx.ui().pick("Plugin files", [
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

Use `editor.picker` to search as the user types. The first callback
returns matching rows. The second receives the selected row's ID. Return
an action or `None` to close the picker without taking action.

```rust,ignore
use mitos_plugin::{Page, PickerAction, PickerItem, Plugin};

fn setup(editor: &mut Plugin) {
    let picker = editor.picker(
        "notes",
        |_, _, query| {
            let query = query.text.to_lowercase();
            Ok(Page::new(["Introduction", "Examples"]
                .into_iter()
                .filter(|note| note.to_lowercase().contains(&query))
                .map(|note| PickerItem::new(note, note))))
        },
        |_, _, id| Ok(Some(PickerAction::Message(format!("Picked {id}")))),
    );

    editor.command("browse", "Browse notes", move |ctx, args| {
        ctx.ui().open_picker(&picker, "Notes", args.positionals())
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
        let output = ctx.process().run(&["git", "branch", "--show-current"])?;
        if !output.success() {
            return Err(output.stderr);
        }
        let branch = output.stdout.trim();
        ctx.ui().message(if branch.is_empty() { "Detached HEAD" } else { branch })
    });
}

mitos_plugin::export!(setup);
```

Pass each argument separately. A program that exits with a nonzero code
still returns its output. Check `output.success()` for a zero exit code or
match on `output.exit_code` if the program uses other codes for normal results.
See [External programs](./plugin-api.md#external-programs) for output limits
and background processes.

## Add a motion

Run `:text-tools.line`, then press `h` to extend the selection to the start
of the line or `l` to extend it to the end. Press `Esc` to cancel.

```rust,ignore
use mitos_plugin::{motion::{Key, LineMotion, Outcome}, Plugin};

fn setup(editor: &mut Plugin) {
    editor.motion("line", "Select to a line boundary", |_, _, key| {
        Ok(match key {
            Key::Character('h') => Outcome::Line(LineMotion::Start),
            Key::Character('l') => Outcome::Line(LineMotion::End),
            _ => Outcome::Cancel,
        })
    });
}

mitos_plugin::export!(setup);
```

For a search that takes several keys, use `|view, query, key|`. Search
`view.text` and return `Outcome::Preview` with labels and the query to pass
to the next call. Use `view.alphabet` for labels. Add `view.offset` to each
character index to get its position in the document. Return `Outcome::Jump`
to extend the selection to a match.

By default, motions need a single selection. Use `.multi_selection` to
choose a built-in character motion for multiple selections.
