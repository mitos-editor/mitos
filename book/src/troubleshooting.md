# Troubleshooting

If Mitos closed unexpectedly, see [Recover unsaved edits](./sessions.md#recover-unsaved-edits)
or [Recover a layout](./sessions.md#recover-a-layout).

Start with Mitos' built-in health check:

```sh
ms --health
```

It reports the runtime paths Mitos searches, clipboard support, configured
languages, and tools it could not find. For one language, run
`ms --health <language>`; for example, `ms --health rust`.

Add `--summary` for compact status rows, for example
`ms --health rust --summary`. Summary mode hides routine paths, arguments, and
capability names; it keeps feature counts, actionable problems, and capability
caveats. It runs the same checks as detailed mode, so probe timeouts still apply.
The overview's language table is already compact and stays visible.

Add `--no-color` to disable all styling. Styling is also disabled when output is
piped, when `NO_COLOR` is set, or when `TERM=dumb`.

The overview shows installed/configured language-server counts, tool availability,
and readable Tree-sitter queries. It does not start servers. On narrow terminals
it uses labeled entries instead of a table.

A language-specific check starts each applicable configured language server
(including alternatives) and its debug adapter to query capabilities. It uses the
current project's root and trusted configuration, with a five-second limit per
process. Debug adapters can use stdio or TCP; the check does not launch or attach
to a program. Each probe process is stopped afterward.

The report separates supported features, features not advertised at initialization,
and LSP features disabled by `only-features` or `except-features`. These are
initial capabilities, not a test of every request or file type. Push diagnostics
have no LSP capability flag, so their support cannot be determined this way.
Missing executables, failed initialization, and timeouts leave capabilities
unknown. An adapter may advertise features that Mitos does not expose.

## Language features are missing

Language servers are separate programs and must be installed on your system.
Check the configured server and whether its executable is available with:

```sh
ms --health <language>
```

After installing or reconfiguring a server, use `:lsp-restart`. See
[Language servers](./lsp.md) and the generated [language support](./lang-support.md)
table for the server Mitos expects.

If the workspace shows the restricted-mode indicator, local
`.mitos/languages.toml` settings may be blocked. Review the files and run
`:workspace-trust` if you want Mitos to load them. See
[Workspace trust](./workspace-trust.md) for the security model.

## Themes or syntax files are missing

The `ms` binary depends on runtime files for themes, queries, and language
configuration. Run `ms --health` to see the searched locations. When using a
custom build or unpacking a release manually, point Mitos at the runtime:

```sh
export MITOS_RUNTIME=/path/to/mitos/runtime
```

The [installation](./install.md) and
[building from source](./building-from-source.md) pages describe the normal
runtime layout.

## Configuration does not load

Open the active user configuration with `:config-open`, then reload it with
`:config-reload`. Syntax errors are shown when Mitos starts or reloads the file.

Project configuration belongs in `.mitos/config.toml` or
`.mitos/languages.toml` and is subject to [workspace trust](./workspace-trust.md).
You can also test a specific file independently with `ms --config <file>`.

## A key binding does not work

Check the [default keymap](./keymap.md) and your remappings first. Terminal
emulators and multiplexers can intercept combinations before Mitos receives
them, so test the same binding in a plain terminal session if possible.

## Collect logs

Start with `-v` for protocol message names and sizes or `-vv` for request timing.
Use `-vvv` only when you need raw protocol traffic. It records document text,
debugger arguments and values, server configuration and process output.
These can include credentials.

Even ordinary logs can include file paths and error messages. Use a fresh log
for each report and review it before sharing. Mitos appends to existing logs,
which may contain earlier traces.

Inside the editor, `:log-open` opens the current log file. To choose a separate
path for a reproducible report, start Mitos with `--log <file>`.

When reporting a problem, include the output of `ms --version`, the relevant
`ms --health` check, your operating system and terminal, and the smallest steps
that reproduce it.
