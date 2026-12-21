# Workspace trust

A project can configure programs that Mitos runs. Workspace trust lets you
review project settings before loading them. The default policy allows language
servers from your user configuration and debug adapters you launch, but requires
trust before loading `.mitos/config.toml`, `.mitos/languages.toml`,
`.mitos/snippets.toml`, files in `.mitos/snippets/`, or repository-local Git settings that can run external commands.

Trust is not a sandbox for language servers or debug adapters. Those tools may
read project files and run programs of their own.

## Granting trust

When opening a file whose project settings or Jujutsu workspace need trust, Mitos offers:

- **Trust** to remember approval for the workspace.
- **Never** to exclude it and stop future prompts.
- `Esc` to leave it untrusted for this session. Mitos may ask again next session.

A `[⚠]` indicator appears in the bottom-right when the workspace is restricted
and granting trust would enable project settings, a blocked language server, or
a [Jujutsu workspace](#jujutsu).
Run `:workspace-trust` to approve a workspace after reviewing its settings.

[Git actions](./version-control.md#git-picker-actions) that change files or the
staging area also require workspace trust.

[Plugins](./plugins.md) need workspace trust to run external programs.
Those programs run with your account's permissions and can access files
outside the workspace. Install only plugins you trust. A plugin can read
the document you open even when its workspace is untrusted.
Building a plugin with [`:plugin-dev`](./writing-plugins.md#try-it-in-mitos)
requires trust in the project containing the plugin source. If you develop
a plugin in one project and use it to run tools in another, review and trust
each project separately.

## Revoking trust

Use `:workspace-untrust` to remove a grant or exclusion. Use
`:workspace-exclude` to stop prompts for a workspace without trusting it.
When a workspace loses trust, Mitos cancels its running plugin commands,
hooks and pickers and stops their tools. This can't undo changes a tool
has already made.

## Detecting changes after trust was granted

When files under `.mitos/` change, Mitos leaves the changed project settings
unloaded until you approve them again. Review the changes, then run
`:workspace-trust` to approve them.

Servers allowed by your user policy may still run. An approval of changed
configuration is separate from permission to use your globally configured tools.

## Configuration

Trust policy is read only from your user `config.toml`; project files cannot
weaken it. The default is:

```toml
[editor.workspace-trust]
level = "servers"
prompt = true
```

| Level | What may run without a workspace grant |
| --- | --- |
| `"none"` | No language servers, debug adapters, or gated project settings |
| `"servers"` | Language servers and manually launched debug adapters |
| `"insecure"` | All project settings and tools, without approval or change detection |

To approve each workspace by command instead of answering prompts:

```toml
[editor.workspace-trust]
level = "none"
prompt = false
```

The restriction indicator remains visible even when prompts are disabled.

### Trusting workspaces by path

Use path globs only for directories whose contents you trust:

```toml
[editor.workspace-trust]
trusted = ["~/src/github.com/me/*"]
```

`~` and environment variables are expanded. Matching workspaces are trusted
without checking later `.mitos/` changes, including repositories added to the
matching directory in the future. Explicit approval per workspace preserves
change detection. An explicit `:workspace-exclude` overrides a path pattern.

## Git trust

Git change tracking still works in untrusted workspaces, including built-in
line-ending conversion. Repository-local settings that could launch external
filter programs are ignored until you trust the workspace.

### Jujutsu

Mitos runs `jj` only after you trust the Jujutsu workspace root. The executable
loads Jujutsu configuration, which can enable external programs. A colocated
Git repository still provides change markers in restricted mode.

## Storage

Remembered decisions live in `~/.local/share/mitos/workspace_trust/` on Linux
and macOS, or `%AppData%\mitos\workspace_trust\` on Windows. On Unix,
`XDG_DATA_HOME` can change the data directory. Use the trust commands to manage
decisions rather than editing these files.
