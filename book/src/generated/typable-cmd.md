| Name | Description |
| --- | --- |
| `:exit`, `:x`, `:xit` | Write changes to disk if the buffer is modified and then quit. Accepts an optional path (`:exit some/path.txt`). |
| `:exit!`, `:x!`, `:xit!` | Force write changes to disk, creating necessary subdirectories, if the buffer is modified and then quit. Accepts an optional path (`:exit! some/path.txt`). |
| `:quit`, `:q` | Close the current view. |
| `:quit!`, `:q!` | Force close the current view, ignoring unsaved changes. |
| `:open`, `:o`, `:edit`, `:e` | Open a file from disk into the current view. |
| `:recent-files`, `:oldfiles` | Open the recent files picker. |
| `:recover` | Review and recover unsaved file edits from a previous editor run. |
| `:recover-policy` | Choose whether to keep recovery drafts for this workspace. |
| `:buffer-close`, `:bc`, `:bclose` | Close the current buffer. |
| `:buffer-close!`, `:bc!`, `:bclose!` | Close the current buffer forcefully, ignoring unsaved changes. |
| `:buffer-close-others`, `:bco`, `:bcloseother` | Close all buffers but the currently focused one. |
| `:buffer-close-others!`, `:bco!`, `:bcloseother!` | Force close all buffers but the currently focused one. |
| `:buffer-close-all`, `:bca`, `:bcloseall` | Close all buffers without quitting. |
| `:buffer-close-all!`, `:bca!`, `:bcloseall!` | Force close all buffers ignoring unsaved changes without quitting. |
| `:buffer-next`, `:bn`, `:bnext` | Go to next buffer. |
| `:buffer-previous`, `:bp`, `:bprev` | Go to previous buffer. |
| `:buffer-move-previous` | Move current buffer one position earlier in the buffer list. |
| `:buffer-move-next` | Move current buffer one position later in the buffer list. |
| `:buffer-move-start` | Move current buffer to the start of the buffer list. |
| `:buffer-move-end` | Move current buffer to the end of the buffer list. |
| `:write`, `:w` | Write changes to disk. Accepts an optional path (`:write some/path.txt`). |
| `:write!`, `:w!` | Force write changes to disk creating necessary subdirectories. Accepts an optional path (`:write! some/path.txt`). |
| `:write-buffer-close`, `:wbc` | Write changes to disk and closes the buffer. Accepts an optional path (`:write-buffer-close some/path.txt`). |
| `:write-buffer-close!`, `:wbc!` | Force write changes to disk creating necessary subdirectories and closes the buffer. Accepts an optional path (`:write-buffer-close! some/path.txt`). |
| `:new`, `:n` | Create a new scratch buffer. |
| `:format`, `:fmt` | Format the file using an external formatter or language server. |
| `:indent-style` | Set the indentation style for editing. ('t' for tabs or 1-16 for number of spaces.) |
| `:line-ending` | Set the document's default line ending. Options: crlf, lf. |
| `:earlier`, `:ear` | Jump back to an earlier point in edit history. Accepts a number of steps or a time span. |
| `:later`, `:lat` | Jump to a later point in edit history. Accepts a number of steps or a time span. |
| `:write-quit`, `:wq` | Write changes to disk and close the current view. Accepts an optional path (`:wq some/path.txt`). |
| `:write-quit!`, `:wq!` | Write changes to disk and close the current view forcefully. Accepts an optional path (`:wq! some/path.txt`). |
| `:write-all`, `:wa` | Write changes from all buffers to disk. |
| `:write-all!`, `:wa!` | Forcefully write changes from all buffers to disk creating necessary subdirectories. |
| `:write-quit-all`, `:wqa`, `:xa` | Write changes from all buffers to disk and close all views. |
| `:write-quit-all!`, `:wqa!`, `:xa!` | Forcefully write changes from all buffers to disk, creating necessary subdirectories, and close all views after successful saves. |
| `:quit-all`, `:qa` | Close all views. |
| `:quit-all!`, `:qa!` | Force close all views ignoring unsaved changes. |
| `:cquit`, `:cq` | Quit with exit code (default 1). Accepts an optional integer exit code (`:cq 2`). |
| `:cquit!`, `:cq!` | Force quit with exit code (default 1) ignoring unsaved changes. Accepts an optional integer exit code (`:cq! 2`). |
| `:theme` | Change the editor theme (show current theme if no name specified). |
| `:yank-join` | Yank joined selections. A separator can be provided as first argument. Default value is newline. |
| `:clipboard-yank` | Yank main selection into system clipboard. |
| `:clipboard-yank-join` | Yank joined selections into system clipboard. A separator can be provided as first argument. Default value is newline. |
| `:primary-clipboard-yank` | Yank main selection into system primary clipboard. |
| `:primary-clipboard-yank-join` | Yank joined selections into system primary clipboard. A separator can be provided as first argument. Default value is newline. |
| `:clipboard-paste-after` | Paste system clipboard after selections. |
| `:clipboard-paste-before` | Paste system clipboard before selections. |
| `:clipboard-paste-replace` | Replace selections with content of system clipboard. |
| `:primary-clipboard-paste-after` | Paste primary clipboard after selections. |
| `:primary-clipboard-paste-before` | Paste primary clipboard before selections. |
| `:primary-clipboard-paste-replace` | Replace selections with content of system primary clipboard. |
| `:show-clipboard-provider` | Show clipboard provider name in status bar. |
| `:change-current-working-directory`, `:cd` | Change the current working directory. |
| `:show-directory-stack` | Show the directory stack as a space-delimited string. |
| `:push-directory`, `:pushd` | Save and then change the current directory. |
| `:pop-directory`, `:popd` | Remove the top entry from the directory stack, and cd to the new top directory.. |
| `:show-current-working-directory`, `:pwd` | Show the current working directory. |
| `:encoding` | Set encoding. Based on `https://encoding.spec.whatwg.org`. |
| `:character-info`, `:char` | Get info about the character under the primary cursor. |
| `:reload!`, `:rl!` | Discard changes and reload from the source file. |
| `:reload-all!`, `:rla!` | Discard changes and reload all documents from the source files. |
| `:reload`, `:rl` | Reload from the source file if the buffer has no unsaved changes. |
| `:reload-all`, `:rla` | Reload saved buffers, preserving documents with unsaved changes. |
| `:update`, `:u` | Write changes only if the file has been modified. |
| `:color-presentation` | Choose an alternate representation of the color under the cursor. |
| `:lsp-workspace-command` | Open workspace command picker |
| `:lsp-restart` | Restarts the given language servers, or all language servers that are used by the current file if no arguments are supplied |
| `:lsp-stop` | Stops the given language servers, or all language servers that are used by the current file if no arguments are supplied |
| `:tree-sitter-scopes` | Display tree sitter scopes, primarily for theming and development. |
| `:highlight-inspect` | Inspect syntax captures, semantic classification, matching theme selectors and styles under the cursor. |
| `:tree-sitter-layers` | Display language names of tree-sitter injection layers under the cursor. |
| `:debug-start`, `:dbg` | Start a debug session from a given template with given parameters. |
| `:debug-remote`, `:dbg-tcp` | Connect to a debug adapter by TCP address and start a debugging session from a given template with given parameters. |
| `:debug-evaluate` | Evaluate expression in current debug context. |
| `:split-right`, `:vs`, `:split-vertical` | Split right, optionally opening a file. |
| `:split-right-new`, `:vnew`, `:split-vertical-new` | Open a scratch buffer to the right. |
| `:split-down`, `:hs`, `:sp`, `:split-horizontal` | Split down, optionally opening a file. |
| `:split-down-new`, `:hnew`, `:split-horizontal-new` | Open a scratch buffer below. |
| `:split-left` | Split left, optionally opening a file. |
| `:split-left-new` | Open a scratch buffer to the left. |
| `:split-up` | Split up, optionally opening a file. |
| `:split-up-new` | Open a scratch buffer above. |
| `:tutor` | Open the tutorial. |
| `:goto`, `:g` | Go to line number. |
| `:set-language`, `:lang` | Set the language of current buffer (show current language if no value specified). |
| `:set-spelling-language`, `:spelling` | Set the spell-checking languages for the current buffer (e.g. `en_US`); a word is flagged only when every language rejects it. Pass `off` to disable, or no value to show the current languages. |
| `:set-option`, `:set` | Set a config option at runtime.<br>For example to disable smart case search, use `:set search.smart-case false`. |
| `:toggle-option`, `:toggle` | Toggle a config option at runtime.<br>For example to toggle smart case search, use `:toggle search.smart-case`. |
| `:get-option`, `:get` | Get the current value of a config option. |
| `:clear-search-highlights` | Clear search highlights in the focused split. |
| `:sort` | Stably sort selected contents. Supports --numeric (-n), --natural (-N), --length (-l), --key (-k) REGEX and --ignore-leading-blanks (-b), plus --insensitive (-i) and --reverse (-r). |
| `:reflow` | Hard-wrap the current selection of lines to a given width. |
| `:tree-sitter-subtree`, `:ts-subtree` | Display the smallest tree-sitter subtree that spans the primary selection, primarily for debugging queries. |
| `:snippet-insert` | Insert a named user-defined snippet at the selections. |
| `:snippet-reload` | Reload global and trusted workspace snippet definitions. |
| `:snippet-open` | Open the user snippet configuration or a named .toml file in snippets/. |
| `:snippet-open-workspace` | Open the workspace snippet configuration or a named .toml file in .mitos/snippets/. |
| `:plugins` | Browse installed plugins, inspect commands and loading errors, or reload a plugin. |
| `:plugin-reload` | Reload all installed plugins or one named plugin. |
| `:plugin-dev` | Build and load a Rust plugin from a directory for this session. Optionally supply a plugin name. |
| `:config-reload` | Refresh user config. |
| `:config-open` | Open the user config.toml file. |
| `:config-migrate` | Migrate legacy user settings after confirmation, creating a backup. |
| `:config-migrate-workspace` | Migrate legacy trusted workspace settings after confirmation, creating a backup. |
| `:config-open-workspace` | Open the workspace config.toml file. |
| `:log-open` | Open the mitos log file. |
| `:insert-output` | Run shell command, inserting output before each selection. |
| `:append-output` | Run shell command, appending output after each selection. |
| `:pipe`, `:\|` | Pipe each selection to the shell command. |
| `:pipe-to` | Pipe each selection to the shell command, ignoring output. |
| `:run-shell-command`, `:sh`, `:!` | Run a shell command |
| `:vcs-conflict-next` | Move to the next conflict; pass previous to move backwards. |
| `:vcs-conflict-resolve` | Resolve the conflict at the cursor by keeping its current side, incoming side, base, both sides, or the section under the cursor. |
| `:vcs-conflict-source` | Open the base, current, or incoming version of a conflicted file in a read-only split. |
| `:vcs-blame` | Show commit details for the current line, browse changed files, or copy the commit ID or message. |
| `:vcs-branches` | Browse local branches. Press Enter to switch to the selected branch. |
| `:vcs-branch-create` | Create a local branch at the current commit without switching to it. |
| `:vcs-branch-switch` | Switch to an existing local branch. Save edited files first; Git refuses to overwrite changes. |
| `:vcs-worktrees` | Browse worktrees. Enter opens the selected worktree's file picker. |
| `:vcs-worktree-create` | Create a worktree in a new folder. Give an existing branch name, or omit it to use the current commit without a branch. |
| `:vcs-worktree-open` | Change directory to a worktree and open its file picker, keeping your open files. |
| `:vcs-worktree-remove` | Confirm removal of a clean worktree, keeping its branch. |
| `:vcs-fetch` | Download remote commits without changing your files. Give a remote name when several are configured. |
| `:vcs-pull` | Download changes and move the current branch forward without creating a merge commit. Optionally give a remote name. |
| `:vcs-push` | Upload commits from the current branch. Optionally give a remote name. |
| `:vcs-show-change` | Inspect the current change against HEAD, including deleted lines and unsaved edits. |
| `:vcs-diff` | Review the current file. Choose head (all changes), staged (next commit), unstaged (saved changes), or buffer (unstaged and unsaved changes). |
| `:vcs-history` | Browse repository commits and their files. |
| `:vcs-file-history` | Browse commits that changed the current file. |
| `:vcs-diff-context` | Adjust the number of lines around each change (5, +1 or -1, for example). Use up, down or expand to see more nearby lines, toggle for one gap or full for the whole file. |
| `:vcs-diff-refresh` | Reload the current diff. Reviews of past commits keep the versions originally chosen. |
| `:vcs-diff-open-source` | Open the source at the selected diff line. |
| `:vcs-diff-open-file` | Open the current file from a diff review. |
| `:vcs-restore-change` | Restore selected hunks from HEAD in the buffer. Use u to undo; saved files and staged changes stay unchanged. |
| `:vcs-changes` | Browse changed files in the workspace. |
| `:vcs-repository-changes` | Browse changed files throughout the current repository. |
| `:vcs-stashes` | Browse Git stashes in the current repository. |
| `:vcs-toggle-inline-blame` | Show or hide inline Git blame. |
| `:clear-register` | Clear given register. If no argument is provided, clear all registers. |
| `:set-register` | Set contents of the given register. |
| `:redraw` | Clear and re-render the whole UI |
| `:move`, `:mv` | Move the current buffer and its corresponding file to a different path |
| `:move!`, `:mv!` | Move the current buffer and its corresponding file to a different path creating necessary subdirectories |
| `:yank-diagnostic` | Yank diagnostic(s) under primary cursor to register, or clipboard by default |
| `:read`, `:r` | Load a file into buffer |
| `:echo` | Prints the given arguments to the statusline. |
| `:noop` | Does nothing. |
| `:workspace-trust` | Allow language servers and local config for the current workspace. |
| `:workspace-untrust` | Revoke the current workspace's trust grant or exclusion. |
| `:workspace-exclude` | Mark the current workspace as never-prompt. Never prompts for trust again. |
