# Control a running editor

Start Mitos with a name in one terminal.

```fish
ms --listen work
```

From another terminal on the same machine, open a file at line 42 and
inspect the open buffers.

```fish
ms --remote work open src/main.rs:42
ms --remote work buffers
```

Paths are relative to the **calling terminal**. Opening a file reuses its
buffer, including unsaved edits. Mitos refuses to switch files during
insert mode, a prompt, or an unfinished key sequence. Finish the interaction
and try again.

In Rex you can also [browse the editor in a separate pane](./rex.md).

## Choose what to share

A regular `ms` launch accepts no requests. Use a different name for each
editor, with up to 32 ASCII letters, digits, hyphens, or underscores. The
name identifies an editor and does not act as a password. Programs running
as your user can query a listening editor, open files, and replace its
quicklist. Paths and diagnostic messages can contain sensitive information.

Mitos uses a local Unix socket or a Windows named pipe. It stops listening
when the editor exits. Launch options for sharing must be supplied again
when starting a new process.

## Inspect the editor

Each successful request prints one JSON object. Errors go to standard
error and set a nonzero exit status. Use `ms --remote --help` for the
command list.

| Command after `ms --remote work` | Result |
| --- | --- |
| `open FILE[:LINE[:COLUMN]]` | The opened buffer, under `opened` |
| `buffers` | Open buffers in navigation order, including scratch buffers |
| `focus BUFFER` | Switch to an open buffer by ID, including an unnamed one |
| `selection` | The focused buffer, its selection ranges, and the primary range index |
| `selection --text` | The same selection with the live text of each range, if allowed |
| `diagnostics` | Current diagnostics from all open buffers |
| `quicklist` | A summary of locations and the current entry index, if any |

Lines and grapheme columns start at 1. Selection anchors and heads, diagnostic
start and end offsets, and list indices start at 0. Offsets count Unicode
scalar values. A range includes the lower offset and excludes the higher one.
The anchor can come after the head. Buffer IDs last only for this process.
Use the buffer version to identify which text the offsets describe.

To share selected text, explicitly allow it when starting the editor.

```fish
ms --listen review --share-selection
```

Then run `ms --remote review selection --text` from the other terminal.
Omitting `--text` always returns just the ranges and buffer metadata.

## Replace the quicklist

Send an array of locations on standard input. Each location requires a
path. A line and column are optional. A column requires a line.

```fish
printf '%s\n' '[{"path":"src/main.rs","line":42},{"path":"Cargo.toml","line":3,"column":2}]' | ms --remote work quicklist set
```

Use `]q` and `[q` to navigate or `Space q` to open the [quicklist](./quicklist.md).
Mitos checks the entire request before replacing the list. Files load when
you visit them. Send `[]` to clear the list.

## Send structured requests

Use `--json` to supply a single request on standard input. This also lets
you pass paths containing literal colons without parsing a line suffix.

```fish
printf '%s\n' '{"method":"open","path":"src/main.rs","line":42}' | ms --remote work --json
```

The methods include `open`, `buffers`, `selection`, `diagnostics`, `quicklist`,
and `set_quicklist`. Use `"text": true` for selected text and `"entries": [...]`
for quicklist locations. Requests are limited to 1 MiB and replies to 4 MiB.

Two methods let a picker use locations from the running editor.

- Use `{"method":"focus","buffer":"2"}` to visit an existing buffer.
  To jump to a diagnostic, include its `version` and pass its `start` as
  `offset`. Mitos rejects an offset if the buffer changed.
- Use `{"method":"jump_quicklist","revision":3,"index":0}` to visit the
  first entry in revision 3. Take the revision from the `quicklist` result.
  This restores the original selection and updates the navigation position.
  Fetch the list again if its revision changed.
