# Quicklist

Use the quicklist to collect locations you want to revisit, then jump between them
without reopening a search. Add locations as you edit or copy a picker's filtered
results. Unlike the [jumplist](./jumplist.md), which records locations you leave,
you choose what goes into the quicklist.

## Populating the quicklist

While a picker containing files or locations is open, press `Ctrl-q` to copy its current matched entries into the quicklist.
The entries keep their current picker order, and the picker remains open.
For example, you can filter global-search, diagnostics, or symbol results and capture only those matches.

The quicklist is shared across all open files. Copying picker results replaces
the list. Copying a picker with no matching locations clears it.

External tools can also [replace the quicklist](./remote.md#replace-the-quicklist)
in a running editor.

## Adding selections

Press `Alt-q` in normal or select mode to add each selection as a separate entry
at the end of the list, in document order.
The `add_to_quicklist` command is also available in the command palette (`Space ?`).
Existing entries and the current quicklist position are kept.
Unsaved buffers are supported too; their entries remain usable while the buffer is open.

Stored locations do not follow later edits. Jumping to an entry restores its
saved selection.

## Navigating entries

| Key | Action |
| --- | --- |
| `]q` | Jump to the next entry, wrapping at the end |
| `[q` | Jump to the previous entry, wrapping at the beginning |
| `]l` | Jump to the next entry in the current file or unsaved buffer |
| `[l` | Jump to the previous entry in the current file or unsaved buffer |
| `Space q` | Open the quicklist picker |

The navigation commands accept a count, so `3]q` jumps forward three entries.
Quicklist jumps are added to the jumplist, allowing `Ctrl-o` to return to the location before the jump.

The quicklist picker shows every captured entry and marks the current one with `*`.
Selecting an entry opens it and makes it the current quicklist position.

## Reopen a quicklist

When you [reopen a workspace](./sessions.md#reopen-a-workspace), press `Space q`
to see your previous list or use `]q` to continue from where you left off.
Mitos remembers the current entry and up to 1,024 locations in workspace files.

## Removing entries

In the quicklist picker (`Space q`), press `Ctrl-x` to remove the highlighted entry.
The picker stays open, keeps its filter, and selects a nearby row. This removes
only the list entry; it does not change or close the file or buffer.

Removing the current quicklist entry leaves the editor cursor in place. After
closing the picker, `]q` visits the following remaining entry and `[q` visits the
preceding one, wrapping as usual.

To change the deletion binding, use the picker-specific `remove_entry` action:

```toml
[keys.quicklist-picker]
C-x = "unbound"
C-r = "remove_entry"
```

## Typical workflow

1. Open a picker that shows file locations, such as global search, diagnostics, symbols, or another location-based picker.
2. Filter the picker until it contains the set of locations you want.
3. Press `Ctrl-q` to copy the current matched items into the quicklist.
4. Close the picker, then move through all collected locations with `]q` and `[q`.
5. Use `]l` and `[l` to restrict navigation to the current file, or `Space q` to browse the complete list.
