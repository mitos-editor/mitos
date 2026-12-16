# Jumplist

## Using the jumplist

Use the jumplist to return to a place you visited, such as the call site you
left when you jumped to a definition. A jump remembers the file, position, and
selections you had before the move.

| Key | Action |
| --- | --- |
| `Ctrl-o` | Go back to an earlier jump |
| `Ctrl-i` | Go forward to a later jump |
| `Space j` | Choose a jump from the picker |
| `Ctrl-s` | Save your current position as a jump in normal mode |

Each pane has its own jumplist. [Reopening a workspace](./sessions.md#reopen-a-workspace)
restores jumps to files in that workspace. To collect a set of places to work
through, use the [quicklist](./quicklist.md).

### What makes a jump
The following is a non-exhaustive list of which actions add a jump to the jumplist:
- Switching buffers
  - Using the buffer picker, going to the next/previous buffer
  - Going to the last accessed/modified file
  - Making a new file (`:new FILE`)
  - Opening a file (`:open FILE`)
    - Includes `:log-open`, `:config-open`, `:config-open-workspace`, `:tutor`
  - Navigating by pickers, global search, or the file explorer
  - `goto_file` (`gf`)
- Big in-file movements
  - `select_regex` (`s`)
  - `split_selection` (`S`)
  - `search_forward` (`/`)
  - `keep_selections` and `remove_selections` (`K` and `<A-K>`)
  - `goto_file_start` (`gg`)
  - `goto_file_end`
  - `goto_last_line` (`ge`)
  - `:goto 123` / `:123` / `123G`
  - `goto_definition` (`gd`)
  - `goto_declaration` (`gD`)
  - `goto_type_definition` (`gy`)
  - `goto_reference` (`gr`)
- Other
  - `Ctrl-s` manually creates a jump
  - Trying to close a modified buffer can switch you to that buffer and create a jump
  - The debugger can create jumps as you jump stack frames

## Return to recent edits

Use `g;` to go back to an edit in the current file and `g,` to move forward.
[File history](./files.md#reopen-a-recent-file) remembers these locations when
you reopen the file.
