# Starting Mitos

The executable is `ms`. Run `ms --help` for the available flags.

## Pick up where you left off

Run `ms` without a file or directory argument to resume a workspace.
Use `ms --no-restore` for one run with workspace restore, draft recovery, and
terminal resume turned off. See [Sessions and recovery](./sessions.md).

## Open files and directories

```sh
ms README.md
ms README.md Cargo.toml
ms .
ms src/main.rs:42:5
```

Multiple files open as buffers; use `Space b` to switch between them. Opening a
directory sets the working directory and opens the file picker. A position
can follow a file path as `:line` or `:line:column`; both start at 1.

Use `ms +42 src/main.rs` to open the first file at line 42, or
`ms + src/main.rs` to start at its last line. Use `--` before a filename that
starts with a dash: `ms -- -notes.txt`.

## Compare two files

```sh
ms --diff before.conf after.conf
```

Mitos shows a unified diff on the left and opens `after.conf` for editing on
the right. The review follows unsaved edits. In the review, use `[g` and `]g`
to move between hunks and `Enter` to jump to the matching line in `after.conf`.
Use `:write` in the right pane to save your edits.

The files can be anywhere, including outside a repository. For the two-file
`pacdiff` workflow, run `DIFFPROG='ms --diff' pacdiff`. Use
`ms --diff -- -before.conf -after.conf` for paths that start with a dash.

Use `/dev/null` for an empty side. For a deletion such as
`ms --diff before.conf /dev/null`, Mitos opens the review in a single pane.
See [Use Mitos with Git difftool](./version-control.md#use-mitos-with-git-difftool)
to compare versions selected by Git.

## Choose the layout and working directory

```sh
ms --vsplit README.md Cargo.toml
ms --hsplit README.md Cargo.toml
ms --working-dir /path/to/project src/main.rs
```

`--vsplit` opens files side by side. `--hsplit` opens them one above the other.
`-w` is the short form of `--working-dir`. File arguments are resolved relative
to the shell's directory before the working directory is changed.
See [Files, buffers, and splits](./files.md) for managing them inside Mitos.

## Read piped input

Pipe text into Mitos to edit it in a scratch buffer:

```sh
git diff | ms
```

Use `ms +42` to start piped input at line 42, or `ms +` to start at its
last line. Use `:write <path>` to save the text. This requires an interactive terminal
for the editor interface.

## Install or package a plugin

| Flag | Purpose |
| --- | --- |
| `--install-plugin <source>` | [Install or update a plugin](./plugins.md#install-or-update-a-plugin) from GitHub (`OWNER/NAME.ms`) or a local `.tar.gz` file |
| `--package-plugin <dir> <archive>` | [Package a plugin](./writing-plugins.md#share-your-plugin) in a new `.tar.gz` file |

## Setup and troubleshooting flags

| Flag | Purpose |
| --- | --- |
| `--tutor` | Open the interactive tutorial |
| `--no-restore` | Skip [session restore and recovery](./sessions.md) for this run |
| `-c <file>` / `--config <file>` | Use another `config.toml` |
| `--health [category]` | Check setup; use a language name, `clipboard`, `languages`, `all-languages`, or `all` |
| `--summary` | With `--health`, hide routine paths, arguments, and capability lists |
| `--no-color` | With `--health`, disable all output styling |
| `-g fetch` / `--grammar fetch` | Download configured grammar sources |
| `-g build` / `--grammar build` | Compile configured grammars |
| `--strict` | Exit on an error in operations such as grammar fetching |
| `--migrate-config <file> --stdout` | Export migrated configuration without rewriting the input |
| `-v`, `-vv`, `-vvv` | Increase log detail |
| `--log <file>` | Choose a log file |
| `-V` / `--version` | Print the version |
| `-h` / `--help` | Print usage information |

See [Troubleshooting](./troubleshooting.md) for health checks and collecting
logs, and [Configuration migration](./configuration-migration.md) for upgrades.
