# Sessions and recovery

Run `ms` in a workspace to pick up where you left off. If Mitos closed
unexpectedly, you can reopen your layout and review any unsaved drafts you chose
to keep.

## Reopen a workspace

From your project directory, run `ms` without a file or directory argument.
Mitos detects workspaces from project markers such as `.git` or `.mitos`, so
you can also start from a subdirectory.

When a saved session is available, Mitos reopens your files in the same order
and restores your splits, focused pane, cursors, and scroll positions. It
brings back your [jumplists](./jumplist.md) and
[quicklist](./quicklist.md#reopen-a-quicklist) too. Mitos loads the files from disk
and skips files that are gone.

To start fresh once, run `ms --no-restore`. Start normally again to pick up the
saved session. To turn workspace restore off by default, set
[`restore-session = false`](./configuration.md#editor) under `[editor]`.
Set it to `true` to resume work in folders that Mitos treats as standalone.

`ms README.md`, `ms .`, piped input, and `ms --tutor` open what you asked for and
leave the saved workspace session available for a later plain `ms` launch.
When several editors share a workspace session, Mitos uses the layout from the
last one to quit with workspace files open.

## Recover a layout

After an unexpected exit or a failed session save, run `ms` in the same
workspace. If Mitos offers a recovery layout, choose **Restore checkpoint** to
reopen it or **Use last saved session** to use the layout from your last clean
exit. Press `Esc` to decide later. Mitos opens the last saved session if one is
available.

## Recover unsaved edits

1. Start Mitos in the same workspace where you made the edits.
2. Run `:recover`. If Mitos asks you to enable recovery, run `:recover-policy`
   and choose **Keep drafts for this workspace** first. If you turned recovery
   off everywhere, set [`recover-unsaved = true`](./configuration.md#editorfiles)
   in your user configuration and restart Mitos.
3. Select a file and press `Enter` to compare the draft with the file on disk.
4. Press `r` to load the draft into the buffer. Review it and use `:write` when
   you want to save the recovered text to disk.

Press `d` in the comparison to discard that draft, or `Esc` to close the
comparison and keep the draft for later. If Mitos reports that the file changed
during review, run `:recover` again to see the latest comparison.

## Choose when to keep drafts

Mitos keeps local crash-recovery drafts of unsaved edits to files under the
workspace root, or under the launch directory when working outside a workspace.
Drafts are enabled by default and stored in the background on your machine as
plain text. When Mitos finds drafts from an earlier run, a status message
points you to `:recover`.

- **Keep drafts for this workspace** remembers your choice and starts keeping drafts.
- **Skip for this run** turns off drafts until you restart Mitos. The next launch
  uses your saved choice or the default.
- **Disable drafts for this workspace** remembers your choice to turn off drafts.

Use `:recover-policy` to change your choice. Disabling drafts also stops other
open editors in the workspace from writing drafts and clears their active drafts
shortly afterward. This choice is separate from [workspace trust](./workspace-trust.md).
Use [`recover-unsaved`](./configuration.md#editorfiles) in your user settings to
change the default or turn draft recovery off everywhere.

Mitos keeps up to 32 drafts per editor, with up to 1 MiB of text per draft. A
crash can leave you with an earlier draft of your edits. Save work you want to
keep before exiting. A normal exit, including `:quit-all!`, clears that
editor's drafts.

## Resume with Rex

Rex can reopen Mitos with its files and splits after the Rex server restarts.
For a standard `ms` launch, add this trust rule to Rex's `init.lua`.
See [Rex resume rules](https://www.superlogical.com/rex/docs/customize/resume-rules).

```lua
rex.set("resume.trust.mitos", {
  command = { "ms", "--resume-session", rex.match.uuid },
})
```

Reload your Rex configuration with `rex config reload`. If Rex brings back
your layout after an unexpected exit, use [`:recover`](#recover-unsaved-edits)
to review available drafts.
