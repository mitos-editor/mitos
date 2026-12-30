# Changelog

[Unreleased]: https://github.com/mitos-editor/mitos/commits/main

## [Unreleased]
- Press `Enter` in the `Space g b` blame popup to open that commit's changed files directly, with diff previews.

## [0.4.0](https://github.com/mitos-editor/mitos/compare/v0.3.0...v0.4.0) - 2026-12-27

### Session persistence

Run `ms` without arguments in a project to [pick up where you left off](https://mitos.computer/docs/sessions.html). Mitos reopens your files and splits, returns the cursor to its previous position in each file, and remembers whether the file explorer was open. Your jumplists, quicklist, and recorded macros come back too.

- **Start fresh.** Use `ms --no-restore` for one run. Opening a file directly with `ms README.md` leaves your saved session available for next time.
- **Recover after a crash.** Reopen your layout and run [`:recover`](https://mitos.computer/docs/sessions.html#recover-unsaved-edits) to compare a draft with the file on disk. Press `r` to load it into the buffer, then save when you're ready.
- **Return to an edit.** Open `:recent-files` or use `g;` and `g,` to move between [recent edits](https://mitos.computer/docs/jumplist.html#return-to-recent-edits) in the current file.
- **Keep undo history.** To [undo changes after reopening a saved file](https://mitos.computer/docs/macros.html#keep-undo-history-between-runs), set `persistent-undo = true` under `[editor.files]`.

### Plugins

**Plugin support is experimental and under active development.** Expect breaking changes to the plugin API. You may need to update or rebuild plugins when you upgrade Mitos.

[WebAssembly plugins](https://mitos.computer/docs/plugins.html) can add commands, pickers, completions, diagnostics, formatters, themes, and language support. For inspiration, see how [github.ms](https://github.com/mitos-editor/github.ms) uses pickers to browse GitHub issues and pull requests inside Mitos.

**Only install plugins you trust.** They can read open documents even in untrusted workspaces.

Install a plugin from a GitHub release with `ms --install-plugin <owner>/<repository>`. In Mitos, run `:plugins` to inspect its commands, check for errors, or reload it. To use the same plugins on another machine, [pin their versions in `config.toml`](https://mitos.computer/docs/plugins.html#keep-your-plugin-list-in-configtoml) and run `ms --sync-plugins`.

To [write your first plugin in Rust](https://mitos.computer/docs/writing-plugins.html), start with a command that wraps each selection in brackets. In a trusted workspace, run `:plugin-dev .` from the plugin directory to build and try it without installing it. Mitos runs plugins with [Wasmtime](https://wasmtime.dev/).

### Breaking changes and upgrading

- **Keyboard shortcuts.** `Ctrl-C` now dismisses prompts and pickers or cancels the latest cancellable command. Use `Space c` to toggle comments. [#1387](https://github.com/mitos-editor/mitos/pull/1387)
- **Recovery drafts are on by default.** Mitos stores unsaved file contents locally as plain text and clears active drafts on normal exit. Use [`:recover-policy`](https://mitos.computer/docs/sessions.html#choose-when-to-keep-drafts) for one workspace or set `recover-unsaved = false` under `[editor.files]` in your user configuration to disable drafts everywhere.
- **Session restore is on by default in detected workspaces.** To turn it off, set `restore-session = false` under `[editor]`.
- **File and search history persist across runs.** To stop remembering recent files and edit locations, set `history = false` under `[editor.files]`. For searches, set `search = false` under [`[editor.history]`](https://mitos.computer/docs/configuration.html#editorhistory).
- **Nightly plugin users.** Update plugins built for earlier APIs. Plugin authors should rebuild with the [0.4 SDK](https://mitos.computer/docs/writing-plugins.html). [#1504](https://github.com/mitos-editor/mitos/pull/1504)

### Editing and fixes

- [Search](https://mitos.computer/docs/search.html) highlights other matches while you type. Set `editor.search.highlight` to `"persistent"` to keep them visible or `"off"` to hide them.
- Use `:color-presentation` to choose another way to write a color when your language server supports it. Inlay hints stay visible while the server refreshes them. [#1446](https://github.com/mitos-editor/mitos/pull/1446) · [#1464](https://github.com/mitos-editor/mitos/pull/1464)
- Slow file opens and saves show progress in the status line. Supported terminals also show command activity. [#1388](https://github.com/mitos-editor/mitos/pull/1388) · [#1389](https://github.com/mitos-editor/mitos/pull/1389)
- Long lines scroll more efficiently, Git blame works in shallow clones, and clipboard helpers time out if they stop responding. [#1456](https://github.com/mitos-editor/mitos/pull/1456) · [#1450](https://github.com/mitos-editor/mitos/pull/1450) · [#1435](https://github.com/mitos-editor/mitos/pull/1435)

### Languages, themes, and configuration

- Added support for Roc, `go.sum`, and sudoers files, rainbow brackets for Typst and Make, and a language server configuration for D2.
- Try the `ocean-space`, `jbrouant-dark`, and `jbrouant-light` themes. Set `native-color = "theme"` under [`[editor.cursor]`](https://mitos.computer/docs/configuration.html#editorcursor) to change the terminal cursor color by mode on supported terminals.
- Release downloads include JSON schemas for `config.toml`, `languages.toml`, and `snippets.toml`. [#1366](https://github.com/mitos-editor/mitos/pull/1366)

### Documentation

- explain sessions and recovery by task ([#1428](https://github.com/mitos-editor/mitos/pull/1428))
- *(plugins)* build the first plugin with the published Rust SDK ([#1486](https://github.com/mitos-editor/mitos/pull/1486))
- *(book)* organize the sidebar into collapsible sections ([#1487](https://github.com/mitos-editor/mitos/pull/1487))
- *(plugins)* use the 0.3 SDK and the tutorial project throughout the guide ([#1520](https://github.com/mitos-editor/mitos/pull/1520))
- add SECURITY.md ([#1545](https://github.com/mitos-editor/mitos/pull/1545))
- clarify plugin installation and update examples for API 0.4 ([#1552](https://github.com/mitos-editor/mitos/pull/1552))

### Features

- *(config)* publish versioned TOML schemas ([#1366](https://github.com/mitos-editor/mitos/pull/1366))
- *(languages)* add rainbow queries for make ([#1368](https://github.com/mitos-editor/mitos/pull/1368))
- *(search)* make buffer match highlighting configurable ([#1378](https://github.com/mitos-editor/mitos/pull/1378))
- *(themes)* Add ocean-space theme ([#1373](https://github.com/mitos-editor/mitos/pull/1373))
- *(tui)* report command activity over OSC 9;4 ([#1389](https://github.com/mitos-editor/mitos/pull/1389))
- *(term)* cancel foreground commands with Ctrl-C ([#1387](https://github.com/mitos-editor/mitos/pull/1387))
- *(term)* show progress for slow file opens and saves ([#1388](https://github.com/mitos-editor/mitos/pull/1388))
- *(editor)* restore workspace sessions ([#1391](https://github.com/mitos-editor/mitos/pull/1391))
- *(editor)* restore session split layouts ([#1392](https://github.com/mitos-editor/mitos/pull/1392))
- *(terminal)* support OSC 7577 program resume ([#1394](https://github.com/mitos-editor/mitos/pull/1394))
- *(editor)* remember recent files and cursor positions ([#1395](https://github.com/mitos-editor/mitos/pull/1395))
- *(editor)* persist prompt history ([#1396](https://github.com/mitos-editor/mitos/pull/1396))
- *(terminal)* allow a one-off launch without session restore ([#1397](https://github.com/mitos-editor/mitos/pull/1397))
- *(editor)* persist undo trees for saved files ([#1398](https://github.com/mitos-editor/mitos/pull/1398))
- recover workspace layouts after crashes ([#1400](https://github.com/mitos-editor/mitos/pull/1400))
- recover unsaved file edits after crashes ([#1401](https://github.com/mitos-editor/mitos/pull/1401))
- persist jumplists in editor sessions ([#1407](https://github.com/mitos-editor/mitos/pull/1407))
- restore sessions by default in detected workspaces ([#1408](https://github.com/mitos-editor/mitos/pull/1408))
- persist quicklists in workspace sessions ([#1409](https://github.com/mitos-editor/mitos/pull/1409))
- remember recent edit locations ([#1411](https://github.com/mitos-editor/mitos/pull/1411))
- *(languages)* detect environment.d files as env language ([#1420](https://github.com/mitos-editor/mitos/pull/1420))
- *(languages)* detect language of all WSL config files ([#1421](https://github.com/mitos-editor/mitos/pull/1421))
- remember recovery consent per workspace ([#1415](https://github.com/mitos-editor/mitos/pull/1415))
- *(languages)* detect crush coding agent config as bash ([#1425](https://github.com/mitos-editor/mitos/pull/1425))
- *(languages)* configure language server for d2 ([#1426](https://github.com/mitos-editor/mitos/pull/1426))
- *(dev)* configure language server for tree-sitter queries ([#1423](https://github.com/mitos-editor/mitos/pull/1423))
- *(languages)* add rainbow brackets to Typst ([#1437](https://github.com/mitos-editor/mitos/pull/1437))
- *(languages)* add language for go.sum files ([#1440](https://github.com/mitos-editor/mitos/pull/1440))
- *(languages)* add roc language ([#1441](https://github.com/mitos-editor/mitos/pull/1441))
- *(lsp)* add color presentation command ([#1446](https://github.com/mitos-editor/mitos/pull/1446))
- *(recovery)* keep unsaved drafts by default ([#1451](https://github.com/mitos-editor/mitos/pull/1451))
- *(languages)* add /etc/sudoers language ([#1462](https://github.com/mitos-editor/mitos/pull/1462))
- *(session)* remember whether the file explorer is open ([#1468](https://github.com/mitos-editor/mitos/pull/1468))
- *(session)* store recorded macros ([#1469](https://github.com/mitos-editor/mitos/pull/1469))
- *(plugins)* **Breaking:** add WebAssembly plugin support ([#1429](https://github.com/mitos-editor/mitos/pull/1429))
- *(plugins)* install plugins from GitHub releases ([#1474](https://github.com/mitos-editor/mitos/pull/1474))
- *(plugins)* list, inspect, update and uninstall installed packages ([#1478](https://github.com/mitos-editor/mitos/pull/1478))
- *(plugins)* sync plugins and pin GitHub releases in config.toml ([#1479](https://github.com/mitos-editor/mitos/pull/1479))
- *(plugins)* let plugins read their settings from config.toml ([#1480](https://github.com/mitos-editor/mitos/pull/1480))
- *(plugins)* read lines, text ranges and document metadata ([#1491](https://github.com/mitos-editor/mitos/pull/1491))
- *(plugins)* declare command arguments, aliases and availability ([#1492](https://github.com/mitos-editor/mitos/pull/1492))
- *(plugins)* offer commands as code actions and ask for input ([#1493](https://github.com/mitos-editor/mitos/pull/1493))
- *(plugins)* remember small values per session, workspace or user ([#1494](https://github.com/mitos-editor/mitos/pull/1494))
- *(plugins)* notify plugins about document and editor events ([#1495](https://github.com/mitos-editor/mitos/pull/1495))
- *(plugins)* add previews, row actions and paging to pickers ([#1496](https://github.com/mitos-editor/mitos/pull/1496))
- *(plugins)* show highlights, virtual text and gutter markers ([#1497](https://github.com/mitos-editor/mitos/pull/1497))
- *(plugins)* add hover, document link and text object providers ([#1498](https://github.com/mitos-editor/mitos/pull/1498))
- *(plugins)* run formatters on demand and on save ([#1499](https://github.com/mitos-editor/mitos/pull/1499))
- *(plugins)* stream tool output and cancel running commands ([#1500](https://github.com/mitos-editor/mitos/pull/1500))
- *(plugins)* suggest command arguments from plugin state ([#1501](https://github.com/mitos-editor/mitos/pull/1501))
- *(plugins)* ask for input after a command reads the document ([#1502](https://github.com/mitos-editor/mitos/pull/1502))
- *(plugins)* refresh providers when plugin data changes ([#1511](https://github.com/mitos-editor/mitos/pull/1511))
- *(plugins)* share diagnostics across commands and hooks ([#1512](https://github.com/mitos-editor/mitos/pull/1512))
- *(plugins)* support tool input, working directories and temporary files ([#1513](https://github.com/mitos-editor/mitos/pull/1513))
- *(plugins)* query syntax nodes and scope commands to the cursor ([#1514](https://github.com/mitos-editor/mitos/pull/1514))
- *(plugins)* copy picker results to the clipboard ([#1515](https://github.com/mitos-editor/mitos/pull/1515))
- *(plugins)* show workspace status and report progress ([#1516](https://github.com/mitos-editor/mitos/pull/1516))
- *(plugins)* subscribe to workspace file changes ([#1517](https://github.com/mitos-editor/mitos/pull/1517))
- *(plugins)* show plugin commands alongside language server code lenses ([#1519](https://github.com/mitos-editor/mitos/pull/1519))
- *(term)* support mode-specific colors for native cursors ([#1546](https://github.com/mitos-editor/mitos/pull/1546))
- *(plugins)* conceal and replace inline text without editing the buffer ([#1535](https://github.com/mitos-editor/mitos/pull/1535))
- *(plugins)* show plugin suggestions in the completion menu ([#1537](https://github.com/mitos-editor/mitos/pull/1537))
- *(plugins)* inspect and reload installed plugins from a picker ([#1490](https://github.com/mitos-editor/mitos/pull/1490))

### Fixes

- *(diagnostics)* restore inline severity colors ([#1360](https://github.com/mitos-editor/mitos/pull/1360))
- fix zig's decl litteral calls highlight when it collides with parameter name ([#1362](https://github.com/mitos-editor/mitos/pull/1362))
- *(languages)* detect legacy .sky files as starlark ([#1365](https://github.com/mitos-editor/mitos/pull/1365))
- *(locals)* make zig decl litteral match more cases ([#1376](https://github.com/mitos-editor/mitos/pull/1376))
- *(search)* default search highlighting to preview ([#1381](https://github.com/mitos-editor/mitos/pull/1381))
- *(editor)* load breadcrumbs for restored buffers ([#1413](https://github.com/mitos-editor/mitos/pull/1413))
- *(languages)* detect more lockfiles and SLNX solutions ([#1417](https://github.com/mitos-editor/mitos/pull/1417))
- *(languages)* allow both '#' and ';' as comment token for ini lang ([#1422](https://github.com/mitos-editor/mitos/pull/1422))
- write recovery drafts off the input loop ([#1414](https://github.com/mitos-editor/mitos/pull/1414))
- preserve and clean up recovery checkpoints ([#1424](https://github.com/mitos-editor/mitos/pull/1424))
- *(highlights)* zig: add an exception for type parameters ([#1427](https://github.com/mitos-editor/mitos/pull/1427))
- *(clipboard)* enforce helper deadlines ([#1435](https://github.com/mitos-editor/mitos/pull/1435))
- *(file-watch)* bump filesentry for macOS stream failures ([#1445](https://github.com/mitos-editor/mitos/pull/1445))
- *(vcs)* blame files in shallow clones ([#1450](https://github.com/mitos-editor/mitos/pull/1450))
- *(editor)* skip recent-file history for Git edit files ([#1455](https://github.com/mitos-editor/mitos/pull/1455))
- *(inlay-hints)* keep hints visible during server refreshes ([#1464](https://github.com/mitos-editor/mitos/pull/1464))
- *(theme)* preserve diff and conflict tints for transparent theme overrides ([#1465](https://github.com/mitos-editor/mitos/pull/1465))
- *(editing)* use syntax highlights to distinguish line comments from code ([#1466](https://github.com/mitos-editor/mitos/pull/1466))
- *(plugins)* cancel running tools when workspace trust is revoked ([#1483](https://github.com/mitos-editor/mitos/pull/1483))
- *(plugins)* restore links and text objects after configuration changes ([#1510](https://github.com/mitos-editor/mitos/pull/1510))
- *(plugins)* refresh providers after parsing and saving a file ([#1521](https://github.com/mitos-editor/mitos/pull/1521))
- *(theme)* define inline diagnostic text colors for jetbrains_dark theme ([#1532](https://github.com/mitos-editor/mitos/pull/1532))
- *(plugins)* label the completions provider ([#1548](https://github.com/mitos-editor/mitos/pull/1548))
- *(explorer)* resolve ".." lexically in previews ([#1553](https://github.com/mitos-editor/mitos/pull/1553))

### Other changes

- *(grammar)* bump upstream grammars ([#1361](https://github.com/mitos-editor/mitos/pull/1361))
- Add themes jbrouant-{dark,light} ([#1356](https://github.com/mitos-editor/mitos/pull/1356))
- *(deps)* bump taiki-e/install-action from 2.90.11 to 2.90.16 ([#1382](https://github.com/mitos-editor/mitos/pull/1382))
- *(deps)* bump the rust-dependencies group with 5 updates ([#1383](https://github.com/mitos-editor/mitos/pull/1383))
- *(deps)* bump windows-sys from 0.61.2 to 0.101.0 ([#1384](https://github.com/mitos-editor/mitos/pull/1384))
- *(deps)* bump ratatui-image from 11.1.0 to 12.0.0 ([#1385](https://github.com/mitos-editor/mitos/pull/1385))
- Fix highlighting of types for Lean ([#1431](https://github.com/mitos-editor/mitos/pull/1431))
- *(loader)* support extra language defaults and query paths ([#1436](https://github.com/mitos-editor/mitos/pull/1436))
- *(grammar)* lint Tree-sitter query captures and predicates ([#1442](https://github.com/mitos-editor/mitos/pull/1442))
- *(grammar)* enforce Tree-sitter query formatting ([#1443](https://github.com/mitos-editor/mitos/pull/1443))
- *(nix)* adds missing dependency in devshell ([#1449](https://github.com/mitos-editor/mitos/pull/1449))
- *(grammar)* bump upstream grammars ([#1452](https://github.com/mitos-editor/mitos/pull/1452))
- *(deps)* bump taiki-e/install-action from 2.90.16 to 2.91.1 ([#1458](https://github.com/mitos-editor/mitos/pull/1458))
- *(deps)* bump the rust-dependencies group with 5 updates ([#1460](https://github.com/mitos-editor/mitos/pull/1460))
- *(deps)* bump base64 from 0.22.1 to 0.23.1 ([#1461](https://github.com/mitos-editor/mitos/pull/1461))
- *(deps)* bump dtolnay/rust-toolchain ([#1459](https://github.com/mitos-editor/mitos/pull/1459))
- long lines: format from where they are looked at, not from their start ([#1456](https://github.com/mitos-editor/mitos/pull/1456))
- *(editing)* pin LF in the sudoers comment continuation test ([#1472](https://github.com/mitos-editor/mitos/pull/1472))
- *(plugins)* load WebAssembly plugins in the background ([#1473](https://github.com/mitos-editor/mitos/pull/1473))
- *(grammar)* bump upstream grammars ([#1475](https://github.com/mitos-editor/mitos/pull/1475))
- *(plugins)* package the Rust SDK and its WIT file together ([#1477](https://github.com/mitos-editor/mitos/pull/1477))
- *(plugins)* publish the Rust SDK to crates.io from release tags ([#1485](https://github.com/mitos-editor/mitos/pull/1485))
- *(plugins)* **Breaking:** register complete command signatures and deliver events directly ([#1504](https://github.com/mitos-editor/mitos/pull/1504))
- *(plugins)* keep prompt callbacks private and return complete picker pages ([#1505](https://github.com/mitos-editor/mitos/pull/1505))
- *(plugin-sdk)* group operations by resource and scope decoration layers ([#1507](https://github.com/mitos-editor/mitos/pull/1507))
- *(plugins)* match editor paths in Windows diagnostics tests ([#1509](https://github.com/mitos-editor/mitos/pull/1509))
- *(plugins)* respect native line endings and wait for picker results ([#1522](https://github.com/mitos-editor/mitos/pull/1522))
- allow time for full nightly tests to save their caches ([#1523](https://github.com/mitos-editor/mitos/pull/1523))
- *(deps)* bump the rust-dependencies group with 7 updates ([#1527](https://github.com/mitos-editor/mitos/pull/1527))
- *(deps)* bump peter-evans/create-pull-request from 8.1.3 to 8.1.4 ([#1525](https://github.com/mitos-editor/mitos/pull/1525))
- *(deps)* bump taiki-e/install-action from 2.91.1 to 2.91.5 ([#1526](https://github.com/mitos-editor/mitos/pull/1526))
- *(deps)* bump cachix/install-nix-action from 32.1.0 to 32.1.1 ([#1524](https://github.com/mitos-editor/mitos/pull/1524))
- *(deps)* bump wit-bindgen from 0.62.0 to 0.64.1 ([#1531](https://github.com/mitos-editor/mitos/pull/1531))
- *(deps)* bump wasmparser from 0.263.0 to 0.264.0 ([#1528](https://github.com/mitos-editor/mitos/pull/1528))
- *(deps)* bump wit-parser and wit-component to 0.264.0 ([#1530](https://github.com/mitos-editor/mitos/pull/1530))
- *(dependabot)* group wasm-tools updates ([#1533](https://github.com/mitos-editor/mitos/pull/1533))
- *(deps)* remove unused dependencies and narrow test and platform requirements ([#1547](https://github.com/mitos-editor/mitos/pull/1547))

### Performance

- *(ci)* reduce repeated test builds ([#1416](https://github.com/mitos-editor/mitos/pull/1416))
- *(plugins)* measure startup, command latency and memory use ([#1481](https://github.com/mitos-editor/mitos/pull/1481))
- *(plugins)* benchmark installed components in isolated workspaces ([#1534](https://github.com/mitos-editor/mitos/pull/1534))

## [0.3.0](https://github.com/mitos-editor/mitos/compare/v0.2.1...v0.3.0) - 2026-12-05

### Highlights

- Review Jujutsu changes against the working-copy parent in trusted workspaces. Resolve multi-sided Jujutsu snapshot conflicts by keeping a side, restoring the base, or choosing the section at the cursor. [Jujutsu documentation](https://mitos.computer/docs/version-control.html#jujutsu) · [#1194](https://github.com/mitos-editor/mitos/pull/1194) · [#1198](https://github.com/mitos-editor/mitos/pull/1198)
- Browse search matches in the current buffer, including unsaved edits and scratch buffers. Workspace search highlights matches in previews. Supported pickers can open all matching files or buffers with `Alt-a`. [Search documentation](https://mitos.computer/docs/search.html#browse-matches-in-the-current-buffer) · [#1040](https://github.com/mitos-editor/mitos/pull/1040) · [#1319](https://github.com/mitos-editor/mitos/pull/1319)
- Language servers can refine syntax colors, provide folding ranges and collapsed labels, update linked names, and report diagnostics across a workspace. Completion details, code action help, and signature documentation are easier to inspect. [Language servers](https://mitos.computer/docs/lsp.html) · [Semantic highlighting](https://mitos.computer/docs/themes.html#semantic-highlighting) · [Folding](https://mitos.computer/docs/folding.html)
- Open a file with a line range selected, for example `ms src/main.rs:20-35`. Reorder buffers, navigate the sidebar with the keyboard, and select picker results with a click. [#1304](https://github.com/mitos-editor/mitos/pull/1304) · [#597](https://github.com/mitos-editor/mitos/pull/597) · [#1276](https://github.com/mitos-editor/mitos/pull/1276) · [#1274](https://github.com/mitos-editor/mitos/pull/1274)
- Open files or scratch buffers to the left, right, above, or below with the directional split commands. Use `Ctrl-w s` to split below and `Ctrl-w S` to split right. [Working in splits](https://mitos.computer/docs/files.html#work-in-splits) · [#1345](https://github.com/mitos-editor/mitos/pull/1345)
- Enable smooth page scrolling and navigation with `editor.scroll.smooth = true`. Balanced split sizing, configurable breadcrumb separators, and a delay for keybinding help give you more control over the editor layout. [Configuration reference](https://mitos.computer/docs/configuration.html)
- Try development builds through the hosted installers’ nightly channel. Stable remains the default. Release downloads also include a source archive with pinned grammar sources. [Nightly installation](https://mitos.computer/docs/install.html#nightly-builds) · [#1032](https://github.com/mitos-editor/mitos/pull/1032)

### Breaking changes and upgrading

- In custom keybindings, rename `split_horizontal` to `split_down` and `split_vertical` to `split_right`. Rename the corresponding scratch-buffer commands to `split_down_new` and `split_right_new`, and the selected-file commands to `goto_file_in_split_down` and `goto_file_in_split_right`. Existing command-line aliases such as `:split-horizontal` and `:split-vertical` still work. [Command reference](https://mitos.computer/docs/commands.html) · [#1345](https://github.com/mitos-editor/mitos/pull/1345)
- Folding shortcuts now sit directly under `z` and sticky `Z`. Use `zc` to close a fold, `zo` to open it, `za` to toggle it, and `zf` to fold selections. Use `zC`, `zO`, and `zA` for all folds. Use `zz` to center the view vertically. Opening a selection fold preserves its boundaries so you can close it again. [Folding shortcuts](https://mitos.computer/docs/folding.html)
- The backtick key now opens a case menu with conversions such as camelCase, snake_case, and kebab-case. Press backtick then `l` for the previous lowercase action. [#1260](https://github.com/mitos-editor/mitos/pull/1260)
- Debugging moves from `Space G` to `Space x` for one command or `Space X` for a sticky menu. Breakpoint conditions and log messages move to `B c` and `B l` within the debug menu. [#1165](https://github.com/mitos-editor/mitos/pull/1165)
- The `Space i` and `Space B` Git aliases are removed. Use `Space g i` to inspect the current change and `Space g t` to toggle inline blame. [#1232](https://github.com/mitos-editor/mitos/pull/1232)
- Remove `[editor.diff]` from `config.toml` and `diff-engine` from language entries in `languages.toml` if you set them. Reviews now choose comparison behavior automatically. [#1096](https://github.com/mitos-editor/mitos/pull/1096)

### Fixes and language updates

- Buffer and jump history stay local to each split. Populated scratch buffers survive switching, and adding several selections to the quicklist gives each selection its own entry. [#1272](https://github.com/mitos-editor/mitos/pull/1272) · [#1283](https://github.com/mitos-editor/mitos/pull/1283) · [#1337](https://github.com/mitos-editor/mitos/pull/1337)
- Prompts use native editing shortcuts and keep completions visible while results refresh. Rendering does less work on long off-screen text, and large pickers load results incrementally. [#1306](https://github.com/mitos-editor/mitos/pull/1306) · [#1263](https://github.com/mitos-editor/mitos/pull/1263) · [#1217](https://github.com/mitos-editor/mitos/pull/1217) · [#1006](https://github.com/mitos-editor/mitos/pull/1006)
- Saving files on Windows now preserves whether file permissions inherit from the parent directory. [#1320](https://github.com/mitos-editor/mitos/pull/1320)
- Added D2, Goose, and Structurizr DSL support, plus hard-contrast Gruvbox light and dark themes. TOML prefers Taplo, and the health report shows language-server and debugger capabilities. Use `ms --health rust --summary` for a shorter report. [Language support](https://mitos.computer/docs/lang-support.html) · [Troubleshooting](https://mitos.computer/docs/troubleshooting.html)

### Documentation

- explain sharing an existing Helix configuration ([#1025](https://github.com/mitos-editor/mitos/pull/1025))
- publish changelog in the book ([#1031](https://github.com/mitos-editor/mitos/pull/1031))
- reorder sidebar basics and changelog ([#1084](https://github.com/mitos-editor/mitos/pull/1084))
- add a practical editing learning series ([#1086](https://github.com/mitos-editor/mitos/pull/1086))
- Instructions for Homebrew ([#1339](https://github.com/mitos-editor/mitos/pull/1339))
- preserve installation guide navigation

### Features

- *(picker)* load large collections incrementally ([#1006](https://github.com/mitos-editor/mitos/pull/1006))
- *(windows)* share resize mode with the file sidebar ([#1027](https://github.com/mitos-editor/mitos/pull/1027))
- *(search)* highlight buffer search matches ([#1028](https://github.com/mitos-editor/mitos/pull/1028))
- *(release)* add stable and nightly release channels ([#1032](https://github.com/mitos-editor/mitos/pull/1032))
- *(theme)* unify highlight scopes and semantic styling ([#1034](https://github.com/mitos-editor/mitos/pull/1034))
- *(vcs)* add worktree locking and batch watch refreshes ([#1004](https://github.com/mitos-editor/mitos/pull/1004))
- *(languages)* add Structurizr DSL support ([#1036](https://github.com/mitos-editor/mitos/pull/1036))
- show branch divergence in Git pickers ([#1078](https://github.com/mitos-editor/mitos/pull/1078))
- *(lsp)* add goto_hover to open hover docs in a buffer ([#876](https://github.com/mitos-editor/mitos/pull/876))
- *(languages)* add rainbow queries for nu language ([#1099](https://github.com/mitos-editor/mitos/pull/1099))
- *(languages)* add d2 language support ([#1095](https://github.com/mitos-editor/mitos/pull/1095))
- smooth scrolling ([#1087](https://github.com/mitos-editor/mitos/pull/1087))
- *(pane-layout)* add balanced split sizing ([#830](https://github.com/mitos-editor/mitos/pull/830))
- *(lsp)* apply semantic token deltas from retained results ([#1159](https://github.com/mitos-editor/mitos/pull/1159))
- *(lsp)* prefer server folding and structural selection ranges ([#1161](https://github.com/mitos-editor/mitos/pull/1161))
- *(lsp)* format multiple selections in one server request ([#1164](https://github.com/mitos-editor/mitos/pull/1164))
- move debug commands under Space x ([#1165](https://github.com/mitos-editor/mitos/pull/1165))
- *(health)* report LSP and DAP capabilities ([#1167](https://github.com/mitos-editor/mitos/pull/1167))
- *(lsp)* support completion defaults and annotated snippet edits ([#1162](https://github.com/mitos-editor/mitos/pull/1162))
- *(lsp)* support on-type formatting and pre-save edits ([#1160](https://github.com/mitos-editor/mitos/pull/1160))
- *(health)* add grouped diagnostics and summary output ([#1170](https://github.com/mitos-editor/mitos/pull/1170))
- *(lsp)* automatically edit linked names ([#1168](https://github.com/mitos-editor/mitos/pull/1168))
- *(lsp)* refresh inlay hints on server request ([#1175](https://github.com/mitos-editor/mitos/pull/1175))
- *(statusline)* show progress for user actions ([#1174](https://github.com/mitos-editor/mitos/pull/1174))
- *(search)* toggle literal matching in buffer search ([#1180](https://github.com/mitos-editor/mitos/pull/1180))
- *(lsp)* pull workspace-wide diagnostics ([#1177](https://github.com/mitos-editor/mitos/pull/1177))
- show LSP action documentation and tooltips ([#1201](https://github.com/mitos-editor/mitos/pull/1201))
- display LSP completion label details ([#1199](https://github.com/mitos-editor/mitos/pull/1199))
- *(lsp)* send signature-help and selected-completion context ([#1203](https://github.com/mitos-editor/mitos/pull/1203))
- *(lsp)* collect typed partial results and stream workspace symbols ([#1210](https://github.com/mitos-editor/mitos/pull/1210))
- *(lsp)* support character folds and collapsed labels ([#1211](https://github.com/mitos-editor/mitos/pull/1211))
- *(languages)* add configuration for emmet-language-server ([#1221](https://github.com/mitos-editor/mitos/pull/1221))
- *(commands)* expand buffer directories and workspace paths ([#703](https://github.com/mitos-editor/mitos/pull/703))
- *(vcs)* complete paths when creating worktrees ([#1229](https://github.com/mitos-editor/mitos/pull/1229))
- *(search)* highlight matches in workspace search previews ([#1230](https://github.com/mitos-editor/mitos/pull/1230))
- add buffer order manipulation ([#597](https://github.com/mitos-editor/mitos/pull/597))
- *(languages)* inject dockerfile into dockerfile_inline value ([#1239](https://github.com/mitos-editor/mitos/pull/1239))
- local search ([#1040](https://github.com/mitos-editor/mitos/pull/1040))
- *(term)* running picker indicator
- *(lsp)* honor LSP document selectors and workspace-edit metadata ([#1202](https://github.com/mitos-editor/mitos/pull/1202))
- add switch case by kinds ([#1260](https://github.com/mitos-editor/mitos/pull/1260))
- *(term)* select picker results with a click ([#1274](https://github.com/mitos-editor/mitos/pull/1274))
- *(term)* add sidebar keyboard navigation ([#1276](https://github.com/mitos-editor/mitos/pull/1276))
- *(breadcrumb)* add custom separator config ([#1242](https://github.com/mitos-editor/mitos/pull/1242))
- *(editor)* add a delay for keybinding help ([#1291](https://github.com/mitos-editor/mitos/pull/1291))
- *(vcs)* support Jujutsu as a diff provider ([#1194](https://github.com/mitos-editor/mitos/pull/1194))
- *(term)* support CLI line ranges ([#1304](https://github.com/mitos-editor/mitos/pull/1304))
- *(term)* open all matching files from file pickers ([#1319](https://github.com/mitos-editor/mitos/pull/1319))
- *(languages)* add language server rust-glancer ([#1325](https://github.com/mitos-editor/mitos/pull/1325))
- *(direnv)* set $MITOS_RUNTIME to project local ./runtime/ ([#1323](https://github.com/mitos-editor/mitos/pull/1323))
- *(languages)* add goose language support ([#1333](https://github.com/mitos-editor/mitos/pull/1333))
- *(themes)* add gruvbox light/dark hard variants ([#1336](https://github.com/mitos-editor/mitos/pull/1336))
- *(vcs)* resolve Jujutsu and N-way conflicts, their base, or the section at the cursor ([#1198](https://github.com/mitos-editor/mitos/pull/1198))
- name splits by direction ([#1345](https://github.com/mitos-editor/mitos/pull/1345))
- release 0.3.0 ([#1348](https://github.com/mitos-editor/mitos/pull/1348))

### Fixes

- preserve syntax colors for document links ([#1030](https://github.com/mitos-editor/mitos/pull/1030))
- *(statusline)* preserve file identity in narrow views ([#1033](https://github.com/mitos-editor/mitos/pull/1033))
- *(vcs)* share syntax highlighting in changed-file previews ([#1041](https://github.com/mitos-editor/mitos/pull/1041))
- remove loading controls from branch and worktree pickers ([#1085](https://github.com/mitos-editor/mitos/pull/1085))
- *(view)* keep code lenses whose range spans several lines ([#1092](https://github.com/mitos-editor/mitos/pull/1092))
- preserve Git checkout hooks and portable release diagnostics ([#1093](https://github.com/mitos-editor/mitos/pull/1093))
- *(textobjects)* find captures across injected syntax layers ([#697](https://github.com/mitos-editor/mitos/pull/697))
- *(vcs)* tolerate unavailable worktrees during removal ([#1100](https://github.com/mitos-editor/mitos/pull/1100))
- *(theme)* distinguish symbol references from selections ([#1103](https://github.com/mitos-editor/mitos/pull/1103))
- *(health)* explain missing compiled grammars ([#1026](https://github.com/mitos-editor/mitos/pull/1026))
- *(workspace)* report trust storage failures ([#1115](https://github.com/mitos-editor/mitos/pull/1115))
- *(formatting)* report language-server failures ([#1117](https://github.com/mitos-editor/mitos/pull/1117))
- *(lsp)* handle related document diagnostics ([#1129](https://github.com/mitos-editor/mitos/pull/1129))
- *(format)* discard results from detached language servers ([#1118](https://github.com/mitos-editor/mitos/pull/1118))
- *(stdx)* provide thread token output storage ([#1131](https://github.com/mitos-editor/mitos/pull/1131))
- *(quicklist)* clamp stale selections before use ([#1114](https://github.com/mitos-editor/mitos/pull/1114))
- *(lsp)* respect file operation ignoreCase option ([#1147](https://github.com/mitos-editor/mitos/pull/1147))
- *(snippets)* reject nested renders that skip outer instances
- clarify command descriptions and simplify folding shortcuts ([#1166](https://github.com/mitos-editor/mitos/pull/1166))
- *(statusline)* tighten file spacing and move LSP activity ([#1172](https://github.com/mitos-editor/mitos/pull/1172))
- *(search)* keep status line visible when wrapping ([#1173](https://github.com/mitos-editor/mitos/pull/1173))
- *(theme)* show inline blame in comment grey in tokyonight ([#1191](https://github.com/mitos-editor/mitos/pull/1191))
- *(theme)* color language-server doc comments in tokyonight ([#1193](https://github.com/mitos-editor/mitos/pull/1193))
- *(env)* tolerate a deleted working directory ([#691](https://github.com/mitos-editor/mitos/pull/691))
- *(statusline)* retain external file paths ([#1200](https://github.com/mitos-editor/mitos/pull/1200))
- *(vcs)* preserve provider errors and resolve relative worktrees ([#683](https://github.com/mitos-editor/mitos/pull/683))
- *(folding)* conceal complete syntax fold lines ([#1215](https://github.com/mitos-editor/mitos/pull/1215))
- *(languages)* use clang-format as C formatter ([#1216](https://github.com/mitos-editor/mitos/pull/1216))
- *(lsp)* cancel loading menus and prompts when dismissed ([#1208](https://github.com/mitos-editor/mitos/pull/1208))
- *(layout)* honor manual resizing with balanced splits ([#1231](https://github.com/mitos-editor/mitos/pull/1231))
- *(languages)* enable all Ruff and rumdl features ([#1235](https://github.com/mitos-editor/mitos/pull/1235))
- *(search)* keep global result order consistent on refresh ([#1236](https://github.com/mitos-editor/mitos/pull/1236))
- *(lsp)* handle pull diagnostic completion and cancellation correctly ([#1238](https://github.com/mitos-editor/mitos/pull/1238))
- *(term)* hide native cursors beneath opaque overlays ([#1241](https://github.com/mitos-editor/mitos/pull/1241))
- *(spelling)* check individual words in identifiers ([#18](https://github.com/mitos-editor/mitos/pull/18))
- *(health)* color query marks individually ([#1254](https://github.com/mitos-editor/mitos/pull/1254))
- *(lsp)* refresh semantic tokens after config reload ([#1256](https://github.com/mitos-editor/mitos/pull/1256))
- *(lsp)* accept single-slash file URIs ([#1253](https://github.com/mitos-editor/mitos/pull/1253))
- *(vcs)* preserve syntax colors when opening history diffs ([#1109](https://github.com/mitos-editor/mitos/pull/1109))
- *(term)* show documentation in signature help ([#1245](https://github.com/mitos-editor/mitos/pull/1245))
- *(lsp)* preserve semantic highlights through edits ([#1255](https://github.com/mitos-editor/mitos/pull/1255))
- *(term)* refresh frame layout after terminal resize ([#1259](https://github.com/mitos-editor/mitos/pull/1259))
- *(term)* keep prompt completions visible during refresh ([#1263](https://github.com/mitos-editor/mitos/pull/1263))
- *(term)* simplify prompt deletion and word movement ([#1267](https://github.com/mitos-editor/mitos/pull/1267))
- *(lsp)* refresh semantic tokens once after language changes ([#1269](https://github.com/mitos-editor/mitos/pull/1269))
- *(term)* show the picker spinner during paged loads ([#1271](https://github.com/mitos-editor/mitos/pull/1271))
- *(view)* keep buffer history and jumps local to each split ([#1272](https://github.com/mitos-editor/mitos/pull/1272))
- *(languages)* detect direnv .envrc* files as bash ([#1284](https://github.com/mitos-editor/mitos/pull/1284))
- broken main
- *(term)* link the welcome screen GitHub URL ([#1265](https://github.com/mitos-editor/mitos/pull/1265))
- *(view)* keep populated scratch buffers when switching ([#1283](https://github.com/mitos-editor/mitos/pull/1283))
- *(term)* consume mouse clicks inside popups ([#1282](https://github.com/mitos-editor/mitos/pull/1282))
- *(term)* use native editing shortcuts in prompts ([#1306](https://github.com/mitos-editor/mitos/pull/1306))
- *(stdx)* preserve Windows DACL inheritance ([#1320](https://github.com/mitos-editor/mitos/pull/1320))
- *(lsp)* run completion commands on acceptance ([#1326](https://github.com/mitos-editor/mitos/pull/1326))
- *(lsp)* keep scroll position when showDocument targets the focused document ([#1328](https://github.com/mitos-editor/mitos/pull/1328))
- *(vcs)* ignore jj conflict metadata in changed-files status ([#1321](https://github.com/mitos-editor/mitos/pull/1321))
- *(vcs)* distinguish opening files from opening diffs ([#1332](https://github.com/mitos-editor/mitos/pull/1332))
- *(quicklist)* add each selection as a separate entry ([#1337](https://github.com/mitos-editor/mitos/pull/1337))
- *(lsp)* prefer Taplo for TOML ([#1346](https://github.com/mitos-editor/mitos/pull/1346))
- *(brackets)* resolve the node at adjacent bracket boundaries ([#706](https://github.com/mitos-editor/mitos/pull/706))

### Other changes

- *(term)* make runtime grammar tests opt-in ([#1011](https://github.com/mitos-editor/mitos/pull/1011))
- simplify release and site helper scripts ([#1035](https://github.com/mitos-editor/mitos/pull/1035))
- add aws-lc to buildInputs ([#1015](https://github.com/mitos-editor/mitos/pull/1015))
- More mitos ([#1037](https://github.com/mitos-editor/mitos/pull/1037))
- Avoid full tree diffs for ordinary file history edits ([#1043](https://github.com/mitos-editor/mitos/pull/1043))
- *(view)* make document origin authoritative ([#1044](https://github.com/mitos-editor/mitos/pull/1044))
- Fix branch pagination retry after worker failure ([#1042](https://github.com/mitos-editor/mitos/pull/1042))
- Suspend Git picker workers while retaining resumable presentation
- gate Git-only picker helpers with their feature
- Resume suspended picker queries before accepting input
- *(grammar)* bump upstream grammars ([#1014](https://github.com/mitos-editor/mitos/pull/1014))
- *(ui)* share text rendering and keymap subtrees ([#1053](https://github.com/mitos-editor/mitos/pull/1053))
- *(view)* consolidate feature ownership and provider selection ([#1054](https://github.com/mitos-editor/mitos/pull/1054))
- consolidate behavior coverage and shared fixtures ([#1052](https://github.com/mitos-editor/mitos/pull/1052))
- remove unused APIs and finish workspace migration ([#1051](https://github.com/mitos-editor/mitos/pull/1051))
- Consolidate selection reordering tests ([#1057](https://github.com/mitos-editor/mitos/pull/1057))
- *(term)* separate picker preview preparation from cached reads ([#1056](https://github.com/mitos-editor/mitos/pull/1056))
- *(picker)* centralize query scheduling and replacement staging ([#1055](https://github.com/mitos-editor/mitos/pull/1055))
- Move structural selection and join matrices to owners ([#1063](https://github.com/mitos-editor/mitos/pull/1063))
- *(view)* bind document hooks to editor services ([#1058](https://github.com/mitos-editor/mitos/pull/1058))
- *(term)* enqueue ready UI callbacks directly ([#1062](https://github.com/mitos-editor/mitos/pull/1062))
- *(term)* centralize explorer index loading ([#1059](https://github.com/mitos-editor/mitos/pull/1059))
- consolidate closest pair selection cases ([#1069](https://github.com/mitos-editor/mitos/pull/1069))
- *(term)* share deferred input capture and replay ([#1068](https://github.com/mitos-editor/mitos/pull/1068))
- bind document hook scheduling to editor services ([#1067](https://github.com/mitos-editor/mitos/pull/1067))
- recognize `.bazelrc` files ([#1072](https://github.com/mitos-editor/mitos/pull/1072))
- *(view)* separate completion previews from live documents ([#1065](https://github.com/mitos-editor/mitos/pull/1065))
- Share command context and callback adapters ([#1064](https://github.com/mitos-editor/mitos/pull/1064))
- *(deps)* bump peter-evans/create-pull-request from 8.1.1 to 8.1.2 ([#1073](https://github.com/mitos-editor/mitos/pull/1073))
- *(deps)* bump release-plz/action from 0.5.147 to 0.5.148 ([#1075](https://github.com/mitos-editor/mitos/pull/1075))
- *(deps)* bump taiki-e/install-action from 2.87.29 to 2.90.3 ([#1074](https://github.com/mitos-editor/mitos/pull/1074))
- *(deps)* bump smartstring from 1.0.1 to 2.0.0 ([#1077](https://github.com/mitos-editor/mitos/pull/1077))
- Fix prompt updates after pasted text ([#1079](https://github.com/mitos-editor/mitos/pull/1079))
- keep jump revisions with navigation history ([#1080](https://github.com/mitos-editor/mitos/pull/1080))
- reuse terminal screen and debugger fixtures ([#1081](https://github.com/mitos-editor/mitos/pull/1081))
- Simplify current indicators and divergence in Git pickers ([#1083](https://github.com/mitos-editor/mitos/pull/1083))
- *(deps)* bump the rust-dependencies group with 6 updates ([#1076](https://github.com/mitos-editor/mitos/pull/1076))
- *(diff)* consolidate reviews and remove engine settings ([#1096](https://github.com/mitos-editor/mitos/pull/1096))
- Use configured branch mappings when fetching for pull ([#993](https://github.com/mitos-editor/mitos/pull/993))
- Validate path completion prefixes at every cursor ([#1116](https://github.com/mitos-editor/mitos/pull/1116))
- *(ui-core)* share key labels between formatting and widths ([#1122](https://github.com/mitos-editor/mitos/pull/1122))
- Fix stalled clipboard helper timeouts ([#1120](https://github.com/mitos-editor/mitos/pull/1120))
- *(lsp)* remove unused JSON-RPC batch wrappers ([#1126](https://github.com/mitos-editor/mitos/pull/1126))
- *(highlight)* return the active overlay stack directly ([#1123](https://github.com/mitos-editor/mitos/pull/1123))
- *(dap)* make the streams constructor infallible ([#1127](https://github.com/mitos-editor/mitos/pull/1127))
- *(tui)* implement backend traits directly ([#1125](https://github.com/mitos-editor/mitos/pull/1125))
- *(layout)* remove unused wrap indicator fields ([#1124](https://github.com/mitos-editor/mitos/pull/1124))
- *(core)* share string line-ending detection ([#1130](https://github.com/mitos-editor/mitos/pull/1130))
- *(debugger)* remove unused breakpoint wrappers ([#1137](https://github.com/mitos-editor/mitos/pull/1137))
- *(picker)* reuse event and render test setup ([#1144](https://github.com/mitos-editor/mitos/pull/1144))
- *(pane-layout)* share child rectangle construction ([#1139](https://github.com/mitos-editor/mitos/pull/1139))
- *(file-watch)* share ignore filtering context ([#1138](https://github.com/mitos-editor/mitos/pull/1138))
- *(core)* share selected line range handling ([#1134](https://github.com/mitos-editor/mitos/pull/1134))
- *(clipboard)* separate read and command results ([#1140](https://github.com/mitos-editor/mitos/pull/1140))
- *(dap)* separate oneshot replies from wire requests ([#1132](https://github.com/mitos-editor/mitos/pull/1132))
- *(theme)* remove unused icon configuration ([#1141](https://github.com/mitos-editor/mitos/pull/1141))
- *(core)* simplify case switching output ([#1135](https://github.com/mitos-editor/mitos/pull/1135))
- *(language)* simplify resolved indentation state ([#1142](https://github.com/mitos-editor/mitos/pull/1142))
- *(inlay-hints)* make request lifecycle explicit ([#1146](https://github.com/mitos-editor/mitos/pull/1146))
- *(picker)* consolidate hierarchical query ownership ([#1145](https://github.com/mitos-editor/mitos/pull/1145))
- *(commands)* share save option parsing ([#1143](https://github.com/mitos-editor/mitos/pull/1143))
- *(ui)* keep only active progress spinner start times ([#1150](https://github.com/mitos-editor/mitos/pull/1150))
- *(snippets)* keep tabstop ranges with their owners ([#1152](https://github.com/mitos-editor/mitos/pull/1152))
- *(core)* carry block comment removal ranges ([#1153](https://github.com/mitos-editor/mitos/pull/1153))
- *(language)* match highlight scopes from most specific prefix ([#1149](https://github.com/mitos-editor/mitos/pull/1149))
- *(grammar-build)* use the Git hash kind directly ([#1151](https://github.com/mitos-editor/mitos/pull/1151))
- *(core)* remove unimplemented changeset mapping ([#1133](https://github.com/mitos-editor/mitos/pull/1133))
- *(picker)* unify background source updates ([#1066](https://github.com/mitos-editor/mitos/pull/1066))
- *(keymap)* share editor and component keymap engine ([#794](https://github.com/mitos-editor/mitos/pull/794))
- *(lsp)* use Mitos-maintained protocol types
- *(theme)* construct themes directly from parsed keys
- *(core)* trim date format metadata
- Fix stateful encoder finalization at EOF
- *(lsp)* make workspace folder access synchronous ([#1136](https://github.com/mitos-editor/mitos/pull/1136))
- *(lsp)* vendor updated protocol types ([#1181](https://github.com/mitos-editor/mitos/pull/1181))
- *(snippets)* simplify transform parser expectations ([#1189](https://github.com/mitos-editor/mitos/pull/1189))
- *(ui-core)* simplify key notation fixtures ([#1188](https://github.com/mitos-editor/mitos/pull/1188))
- *(panel)* focus coverage on frontend border policy ([#1190](https://github.com/mitos-editor/mitos/pull/1190))
- *(picker)* focus icon matching checks on provider columns ([#1186](https://github.com/mitos-editor/mitos/pull/1186))
- *(config)* trim repetitive schema checks ([#1183](https://github.com/mitos-editor/mitos/pull/1183))
- *(text-io)* replace encoding fixtures with focused checks ([#1184](https://github.com/mitos-editor/mitos/pull/1184))
- *(spelling)* trim redundant scan coverage ([#1185](https://github.com/mitos-editor/mitos/pull/1185))
- remove obsolete boundary and panic checks ([#1187](https://github.com/mitos-editor/mitos/pull/1187))
- *(lsp)* share fixture response and gate plumbing ([#1197](https://github.com/mitos-editor/mitos/pull/1197))
- *(core)* share repeated movement fixtures ([#1195](https://github.com/mitos-editor/mitos/pull/1195))
- replace Criterion with word-index timing harness ([#1206](https://github.com/mitos-editor/mitos/pull/1206))
- *(grammar-build)* replace threadpool with scoped workers ([#1205](https://github.com/mitos-editor/mitos/pull/1205))
- *(view)* own inbound language-server dispatch ([#906](https://github.com/mitos-editor/mitos/pull/906))
- *(keymap)* remove duplicate Git action aliases ([#1232](https://github.com/mitos-editor/mitos/pull/1232))
- *(grammar)* bump upstream grammars ([#1219](https://github.com/mitos-editor/mitos/pull/1219))
- *(deps)* bump cachix/install-nix-action from 31.11.3 to 31.11.5 ([#1246](https://github.com/mitos-editor/mitos/pull/1246))
- *(deps)* bump the rust-dependencies group with 3 updates ([#1249](https://github.com/mitos-editor/mitos/pull/1249))
- *(deps)* bump peter-evans/create-pull-request from 8.1.2 to 8.1.3 ([#1247](https://github.com/mitos-editor/mitos/pull/1247))
- *(term)* simplify statusline rendering and animation ([#1268](https://github.com/mitos-editor/mitos/pull/1268))
- *(term)* use native component downcasts ([#1266](https://github.com/mitos-editor/mitos/pull/1266))
- *(lsp)* share workspace edit traversal ([#1275](https://github.com/mitos-editor/mitos/pull/1275))
- *(view)* share pane geometry with terminal rendering ([#1270](https://github.com/mitos-editor/mitos/pull/1270))
- *(view)* share document mutation notifications and cancellation ([#1277](https://github.com/mitos-editor/mitos/pull/1277))
- *(term)* share native terminal resize handling ([#1286](https://github.com/mitos-editor/mitos/pull/1286))
- *(term)* simplify file preview rendering ([#1278](https://github.com/mitos-editor/mitos/pull/1278))
- *(lsp)* resolve inbound clients once per message ([#1285](https://github.com/mitos-editor/mitos/pull/1285))
- *(term)* clear overlay cells and hyperlinks together ([#1295](https://github.com/mitos-editor/mitos/pull/1295))
- *(view)* share diagnostic jump handling ([#1293](https://github.com/mitos-editor/mitos/pull/1293))
- *(view)* share LSP formatting configuration ([#1294](https://github.com/mitos-editor/mitos/pull/1294))
- *(term)* pass picker data to accept callbacks ([#1296](https://github.com/mitos-editor/mitos/pull/1296))
- *(view)* share LSP document lookup ([#1297](https://github.com/mitos-editor/mitos/pull/1297))
- *(view)* share blame trust refresh ([#1298](https://github.com/mitos-editor/mitos/pull/1298))
- *(term)* share compositor context setup ([#1299](https://github.com/mitos-editor/mitos/pull/1299))
- *(term)* share sidebar width calculation ([#1300](https://github.com/mitos-editor/mitos/pull/1300))
- *(grammar)* bump upstream grammars ([#1303](https://github.com/mitos-editor/mitos/pull/1303))
- *(deps)* bump actions/setup-go from 7.0.0 to 7.1.0 ([#1316](https://github.com/mitos-editor/mitos/pull/1316))
- *(deps)* bump taiki-e/install-action from 2.90.3 to 2.90.8 ([#1314](https://github.com/mitos-editor/mitos/pull/1314))
- *(term)* share symbol picker formatting ([#1301](https://github.com/mitos-editor/mitos/pull/1301))
- *(deps)* bump the rust-dependencies group with 5 updates ([#1317](https://github.com/mitos-editor/mitos/pull/1317))
- *(deps)* bump jiff from 0.2.46 to 1.0.2 ([#1318](https://github.com/mitos-editor/mitos/pull/1318))
- *(deps)* bump cachix/install-nix-action from 31.11.5 to 32.1.0 ([#1341](https://github.com/mitos-editor/mitos/pull/1341))
- *(deps)* bump taiki-e/install-action from 2.90.8 to 2.90.11 ([#1342](https://github.com/mitos-editor/mitos/pull/1342))
- *(deps)* bump the rust-dependencies group with 3 updates ([#1343](https://github.com/mitos-editor/mitos/pull/1343))
- *(deps)* bump gix from 0.90.0 to 0.91.0 ([#1344](https://github.com/mitos-editor/mitos/pull/1344))

### Performance

- *(syntax)* add update attribution and repeatable profiling workloads ([#1046](https://github.com/mitos-editor/mitos/pull/1046))
- *(tooling)* record production terminal workload baselines ([#1049](https://github.com/mitos-editor/mitos/pull/1049))
- move sidebar query matching and row preparation to workers
- *(render)* skip invisible tails of unwrapped lines ([#1047](https://github.com/mitos-editor/mitos/pull/1047))
- *(word-index)* sort lexical matches once ([#866](https://github.com/mitos-editor/mitos/pull/866))
- *(render)* bound work to visible text ([#1217](https://github.com/mitos-editor/mitos/pull/1217))

## [0.2.1](https://github.com/mitos-editor/mitos/compare/v0.2.0...v0.2.1) - 2026-11-09

- Fix release packaging on Windows: omit upstream grammar symlinks that prevented both Windows builds from extracting their sources. The failure also blocked publication of all 0.2.0 downloads; this release includes the [0.2.0 features and upgrade notes](https://github.com/mitos-editor/mitos/blob/v0.2.0/CHANGELOG.md#020---2026-11-08) below.
- New releases stay in draft while artifacts build and upload. A maintainer publishes the completed release manually.
- Fast-forward Git pulls now use [gitoxide](https://github.com/GitoxideLabs/gitoxide) where supported, with explicit fallback to Git for other cases. See [fetch, pull, and push](https://mitos.computer/docs/version-control.html#fetch-pull-and-push).

### Features

- *(vcs)* fast-forward pulls with gix

### Other changes

- *(vcs)* make native fallback outcomes explicit
- release v0.2.1 ([#1007](https://github.com/mitos-editor/mitos/pull/1007))

## [0.2.0](https://github.com/mitos-editor/mitos/compare/v0.1.3...v0.2.0) - 2026-11-08

### Highlights

- New Mitos logo and app icons, with refreshed website and documentation styling. Linux desktop packages include the new app icon.
- Keep a [file explorer sidebar](https://mitos.computer/docs/pickers.html#sidebar) beside your code. Press `Ctrl-e` to focus it, search collapsed folders, and create, rename, copy, or delete files. Expanded folders and your selection stay in place when you return.
- Manage [Git branches and worktrees](https://mitos.computer/docs/version-control.html#branches-and-worktrees) without leaving Mitos. Create and switch branches, open worktrees, and fetch, pull, or push through your configured remotes. Branch and history pickers load results progressively and offer actions on the selected item.
- Preview commits in [repository history](https://mitos.computer/docs/version-control.html#repository-history), restore individual hunks from the [change popup](https://mitos.computer/docs/version-control.html#inspecting-the-current-change), and keep editing merge conflict markers. Blame respects `.git-blame-ignore-revs`.
- [Undo and redo selection changes](https://mitos.computer/docs/usage.html#undo-selection-changes) with `Alt-u` and `Alt-Shift-u`. Recover selections after an accidental collapse or removal without undoing text edits.
- Apply language-server code actions across multiple selections. Diagnostic pickers give messages more room, and inline messages retain their severity colors.
- Command prompts keep drafts while you browse matching history, and completions run without blocking the editor. Interactive shell expansions now work on Windows.
- [Paste every yanked value](https://mitos.computer/docs/registers.html) at each selection with `paste_after_all` or `paste_before_all`. New insert-mode subword deletion commands remove individual parts of compound words.
- Folding queries cover 59 more language configurations. Injected languages can be identified by file extension, and more common tool configuration files are recognized.
- Choose [border styles for individual popups](https://mitos.computer/docs/configuration.html#popup-borders) and a separate theme color for panel borders. Web links are clickable in terminals that support hyperlinks, and the status line shows your position among search matches by default.
- Linux releases now include [AppImages](https://mitos.computer/docs/install.html#appimage) for x86_64 and ARM64, with the executable, runtime, and compiled grammars bundled together.

### Breaking changes and upgrading

- **Command names changed.** Update custom keybindings, custom commands, and scripts using the [command reference](https://mitos.computer/docs/commands.html). Old renamed spellings are no longer accepted. Examples: `move_prev_word_start` becomes `move_previous_word_start`, `:git-push` becomes `:vcs-push`, and `:diff` becomes `:vcs-diff`. Debugger commands use `debug_` or `debug-`, snippet commands use `snippet_` or `snippet-`, and explicit browsing commands use `_picker`. Common shorthands such as `:w`, `:q`, and `:cd` remain available. Configuration migration updates setting names; it does **not** rewrite command names in keybindings or custom commands.
- **Selection history takes over `Alt-u` and `Alt-Shift-u`.** Use `g-` and `g+` to move backward and forward through text edit history, or `:earlier` and `:later`. The usual `u` and `U` text undo and redo bindings stay the same.
- **File browsing bindings changed.** `Space f` opens files from the workspace; `Space F` starts in the current file's directory. `Space e` and `Space E` use the same directory choices for the file explorer.
- **Source builds require explicit grammar preparation.** Use [`cargo xtask install`](https://mitos.computer/docs/building-from-source.html) to install the editor with its runtime. Manual builds must run `cargo run --locked --package grammar-build --bin grammar-fetch` and `cargo run --locked --package grammar-build --bin grammar-build` before building the editor. Ordinary Cargo builds and tests no longer fetch or compile grammars. Downloaded release packages already contain them.
- Normal reload commands now protect unsaved edits. Use `:reload!` or `:reload-all!` only when you intend to discard those edits. See [files and buffers](https://mitos.computer/docs/files.html).
- Upgrade the executable and runtime together, then run `ms --health`. Older grammars in a personal runtime directory can override the bundled grammars; see [runtime precedence](https://mitos.computer/docs/building-from-source.html#multiple-runtime-directories).

### Fixes and performance

- Fixed Unicode selection searches and bracket insertion, selections ending at end of file, adjacent selections when appending, snippet range handling, and completion of punctuation prefixes.
- Selection transformations preserve direction and the primary selection. Reflow keeps saved positions, and indentation respects configured tabs and visual columns.
- Picker previews scroll consistently, empty result headers stay aligned, and popup scrollbars match the visible content. The first requested split receives focus at startup.
- More reliable language-server synchronization and fallback workspace roots. Managed debug adapters no longer share the terminal session.
- Reduced copying in undo history, text edits, folds, and rendering. File pickers update membership incrementally, search reuses file metadata, and redraw work is coalesced.

### Libraries and packaging

- Updated [gitoxide (`gix`)](https://github.com/GitoxideLabs/gitoxide) from 0.85 to 0.90. More Git operations and grammar fetching run through the Rust library; grammar HTTP downloads use rustls. Git integration remains experimental, and some operations still use the Git executable.
- Replaced vendored language-server protocol types with upstream [`lsp-types` 0.97](https://github.com/gluon-lang/lsp-types).
- Added direct use of [`memchr` 2.8](https://github.com/BurntSushi/memchr) for line endings and search coordinates, enabled compact [`SmallVec`](https://github.com/servo/rust-smallvec) storage, and updated [`unicode-width` to 0.2.3](https://github.com/unicode-rs/unicode-width).
- Updated grammar sources and synchronized the Nix grammar lock. Release archives include shell completions; Linux packages include desktop metadata. Downloads are covered by `SHA256SUMS` and release provenance attestations.

### Documentation

- simplify Git menu descriptions ([#849](https://github.com/mitos-editor/mitos/pull/849))
- *(config)* complete popup border reference ([#874](https://github.com/mitos-editor/mitos/pull/874))

### Features

- scroll picker previews consistently ([#847](https://github.com/mitos-editor/mitos/pull/847))
- *(ui)* allow per-feature popup border styles ([#848](https://github.com/mitos-editor/mitos/pull/848))
- *(commands)* support interactive shell expansions on Windows ([#846](https://github.com/mitos-editor/mitos/pull/846))
- *(vcs)* restore inspected hunks from the change popup ([#822](https://github.com/mitos-editor/mitos/pull/822))
- *(vcs)* add theme colours to history and stash pickers ([#850](https://github.com/mitos-editor/mitos/pull/850))
- *(explorer)* create, move, copy, delete and yank paths ([#512](https://github.com/mitos-editor/mitos/pull/512)) ([#879](https://github.com/mitos-editor/mitos/pull/879))
- *(prompt)* preserve drafts and improve history navigation ([#685](https://github.com/mitos-editor/mitos/pull/685))
- *(vcs)* manage branches worktrees and remote operations ([#827](https://github.com/mitos-editor/mitos/pull/827))
- *(editing)* add insert-mode subword deletion commands ([#721](https://github.com/mitos-editor/mitos/pull/721))
- add folding queries for 59 language configurations ([#931](https://github.com/mitos-editor/mitos/pull/931))
- *(registers)* paste every yanked value at each selection ([#919](https://github.com/mitos-editor/mitos/pull/919)) ([#930](https://github.com/mitos-editor/mitos/pull/930))
- *(files)* protect unsaved buffers and add force reload commands ([#757](https://github.com/mitos-editor/mitos/pull/757))
- *(lsp)* apply code actions across selections ([#933](https://github.com/mitos-editor/mitos/pull/933))
- *(diagnostics)* prioritize messages in picker columns ([#732](https://github.com/mitos-editor/mitos/pull/732))
- *(files)* allow Git ignores outside repositories ([#728](https://github.com/mitos-editor/mitos/pull/728))
- *(whitespace)* configure the final tab cell glyph ([#719](https://github.com/mitos-editor/mitos/pull/719))
- *(theme)* add optional panel border scope ([#938](https://github.com/mitos-editor/mitos/pull/938))
- *(ui)* add persistent file explorer sidebar ([#942](https://github.com/mitos-editor/mitos/pull/942))
- *(release)* publish Linux AppImages ([#961](https://github.com/mitos-editor/mitos/pull/961))
- refresh Mitos branding and book styling ([#964](https://github.com/mitos-editor/mitos/pull/964))
- *(tui)* make detected web links clickable ([#962](https://github.com/mitos-editor/mitos/pull/962))
- *(vcs)* apply theme colours consistently across pickers ([#976](https://github.com/mitos-editor/mitos/pull/976))
- *(vcs)* load branch picker progressively with gix ([#975](https://github.com/mitos-editor/mitos/pull/975))
- *(vcs)* add native branch and worktree picker actions ([#980](https://github.com/mitos-editor/mitos/pull/980))
- *(selection)* undo and redo selection changes ([#918](https://github.com/mitos-editor/mitos/pull/918)) ([#922](https://github.com/mitos-editor/mitos/pull/922))
- *(vcs)* stage directory replacements with gix
- *(statusline)* show search position by default ([#1003](https://github.com/mitos-editor/mitos/pull/1003))
- Don't block the UI on prompt completions ([#1005](https://github.com/mitos-editor/mitos/pull/1005))
- *(vcs)* fetch custom branch refspecs with gix
- *(history)* preview commits in the repository picker ([#979](https://github.com/mitos-editor/mitos/pull/979))

### Fixes

- *(ui)* align popup scrollbars with visible content ([#842](https://github.com/mitos-editor/mitos/pull/842))
- handle Unicode in selection search word boundaries ([#841](https://github.com/mitos-editor/mitos/pull/841))
- *(ui)* keep picker header aligned when there are no results ([#852](https://github.com/mitos-editor/mitos/pull/852))
- *(picker)* invalidate ignore cache when repository markers change
- *(languages)* recognize common tool configuration files ([#861](https://github.com/mitos-editor/mitos/pull/861))
- *(vcs)* respect ignored revisions in Git blame ([#873](https://github.com/mitos-editor/mitos/pull/873))
- *(startup)* focus the first requested split ([#716](https://github.com/mitos-editor/mitos/pull/716))
- *(reflow)* retain saved positions with granular text edits ([#758](https://github.com/mitos-editor/mitos/pull/758))
- *(auto-pairs)* preserve Unicode cursors and avoid bracket padding ([#669](https://github.com/mitos-editor/mitos/pull/669))
- custom commands in keybindings ([#929](https://github.com/mitos-editor/mitos/pull/929))
- *(lsp)* provide a URI for fallback workspace roots ([#686](https://github.com/mitos-editor/mitos/pull/686))
- *(prompt)* preserve valid scroll and completion state ([#666](https://github.com/mitos-editor/mitos/pull/666))
- *(indent)* align using configured tabs and visual columns ([#693](https://github.com/mitos-editor/mitos/pull/693))
- *(selection)* preserve primary context and direction through regex transforms ([#723](https://github.com/mitos-editor/mitos/pull/723))
- *(diagnostics)* preserve severity styles in overlay messages ([#935](https://github.com/mitos-editor/mitos/pull/935))
- *(loader)* keep runtime discovery tolerant of executable paths ([#737](https://github.com/mitos-editor/mitos/pull/737))
- *(completion)* replace typed punctuation prefixes ([#743](https://github.com/mitos-editor/mitos/pull/743))
- *(dap)* detach managed adapters from the terminal session ([#741](https://github.com/mitos-editor/mitos/pull/741))
- *(snippets)* handle selections outside active snippet ranges ([#724](https://github.com/mitos-editor/mitos/pull/724))
- *(append)* retain adjacent selections ([#705](https://github.com/mitos-editor/mitos/pull/705))
- *(surround)* accept selections ending at EOF ([#678](https://github.com/mitos-editor/mitos/pull/678))
- *(xtask)* use rustls for grammar update transport ([#939](https://github.com/mitos-editor/mitos/pull/939))
- *(textobjects)* share closest-pair boundaries for inside and around ([#730](https://github.com/mitos-editor/mitos/pull/730))
- *(git)* browse history incrementally with gix
- *(keymap)* align file picker and explorer directory bindings ([#965](https://github.com/mitos-editor/mitos/pull/965))
- *(commands)* standardize VCS command names with compatibility aliases
- *(commands)* spell out diagnostic navigation names
- *(commands)* clarify operation names and search scope
- *(commands)* standardize directions and subsystem names
- *(release)* stop repeating changes from previous releases ([#963](https://github.com/mitos-editor/mitos/pull/963))
- *(ui)* show key hints in the file explorer sidebar ([#972](https://github.com/mitos-editor/mitos/pull/972))
- *(syntax)* resolve injected language tags by file extension ([#978](https://github.com/mitos-editor/mitos/pull/978))
- *(vcs)* remove redundant repository discovery status ([#983](https://github.com/mitos-editor/mitos/pull/983))
- *(ui)* frame confirmation options and mark the selection ([#985](https://github.com/mitos-editor/mitos/pull/985))
- *(vcs)* preserve editable conflict markers and shared line numbers ([#987](https://github.com/mitos-editor/mitos/pull/987))

### Other changes

- *(packaging)* remove duplicate AUR recipe ([#845](https://github.com/mitos-editor/mitos/pull/845))
- *(grammar)* bump upstream grammars ([#875](https://github.com/mitos-editor/mitos/pull/875))
- Simplify core editing, layout and rendering primitives ([#883](https://github.com/mitos-editor/mitos/pull/883))
- Simplify shared IO, configuration and filesystem helpers ([#884](https://github.com/mitos-editor/mitos/pull/884))
- Simplify grammar build and contributor tooling ([#886](https://github.com/mitos-editor/mitos/pull/886))
- Simplify terminal command and component plumbing ([#885](https://github.com/mitos-editor/mitos/pull/885))
- simplify document feature state and request handling ([#888](https://github.com/mitos-editor/mitos/pull/888))
- *(lsp)* replace vendored protocol types with upstream ([#790](https://github.com/mitos-editor/mitos/pull/790))
- Simplify buffer replay and pane child state ([#891](https://github.com/mitos-editor/mitos/pull/891))
- Own event hubs per editor and retire runtime-local registries ([#892](https://github.com/mitos-editor/mitos/pull/892))
- isolate native terminal adapters from shared UI types ([#890](https://github.com/mitos-editor/mitos/pull/890))
- Make configuration sources and workspace context explicit ([#893](https://github.com/mitos-editor/mitos/pull/893))
- Declare command arguments once and simplify committed actions ([#895](https://github.com/mitos-editor/mitos/pull/895))
- keep annotation traversal state in each formatter ([#898](https://github.com/mitos-editor/mitos/pull/898))
- Simplify language configuration, themes, parsers, and VCS dispatch
- Share cached grammars and inspect language query sources
- Share repository discovery across document and watch inspections
- Restore ordered VCS provider dispatch
- Fetch the pinned Cylc grammar from its public fork
- Share terminal modifier transitions across native backends ([#896](https://github.com/mitos-editor/mitos/pull/896))
- Share virtual annotation geometry and fix diagnostic row overlap ([#902](https://github.com/mitos-editor/mitos/pull/902))
- Centralize presentation state and simplify callback delivery ([#899](https://github.com/mitos-editor/mitos/pull/899))
- construct native and injected frontends through one application loop ([#904](https://github.com/mitos-editor/mitos/pull/904))
- prepare components before drawing through one frame scheduler ([#910](https://github.com/mitos-editor/mitos/pull/910))
- prepare grammars explicitly outside editor builds ([#894](https://github.com/mitos-editor/mitos/pull/894))
- Move terminal continuations and cursor output to frontend owners ([#913](https://github.com/mitos-editor/mitos/pull/913))
- *(deps)* bump the rust-dependencies group with 8 updates ([#927](https://github.com/mitos-editor/mitos/pull/927))
- *(deps)* bump release-plz/action from 0.5.146 to 0.5.147 ([#926](https://github.com/mitos-editor/mitos/pull/926))
- Share operation inversion while retaining specialized insertion storage ([#908](https://github.com/mitos-editor/mitos/pull/908))
- simplify debugger request cancellation ownership ([#912](https://github.com/mitos-editor/mitos/pull/912))
- Route configuration requests through the application queue ([#911](https://github.com/mitos-editor/mitos/pull/911))
- Track watcher demand by document and server registration
- Own LSP readiness and document synchronization
- *(vcs)* list branches and worktrees with gix
- *(vcs)* browse stashes with gix
- *(vcs)* resolve fetched commits with gix
- *(vcs)* unstage files with gix
- *(tests)* read indentation fixtures with gix ([#956](https://github.com/mitos-editor/mitos/pull/956))
- *(vcs)* stage ordinary files with gix ([#954](https://github.com/mitos-editor/mitos/pull/954))
- *(loader)* read build revision with gix ([#952](https://github.com/mitos-editor/mitos/pull/952))
- *(vcs)* check worktree removal safety with gix ([#951](https://github.com/mitos-editor/mitos/pull/951))
- *(vcs)* create local branches with gix ([#948](https://github.com/mitos-editor/mitos/pull/948))
- *(grammar)* fetch and check out sources with gix ([#953](https://github.com/mitos-editor/mitos/pull/953))
- *(vcs)* fetch ordinary remotes with gix ([#955](https://github.com/mitos-editor/mitos/pull/955))
- *(commands)* remove renamed command compatibility aliases
- Share worktree blob conversion between diff readers ([#992](https://github.com/mitos-editor/mitos/pull/992))
- Treat Linux PTY shutdown as end of stream in shell tests
- wait for the initial document symbol picker before editing
- *(vcs)* assert stable picker state and report toggle context
- Stage selected file-to-directory replacements with Gix
- Record advertised remote default HEAD during native fetch
- Keep fetch prefix filtering when remote HEAD already exists
- Watch effective global Git attribute files
- Track global attribute symlink targets and metadata retargeting
- *(vcs)* centralize repository access
- release v0.2.0 ([#974](https://github.com/mitos-editor/mitos/pull/974))

### Performance

- *(buffer)* share large deleted ranges in undo history ([#855](https://github.com/mitos-editor/mitos/pull/855))
- *(core)* reuse byte positions while applying replacements ([#854](https://github.com/mitos-editor/mitos/pull/854))
- *(word-index)* compare snapshot windows by rope chunks ([#853](https://github.com/mitos-editor/mitos/pull/853))
- *(core)* enable compact SmallVec union storage ([#856](https://github.com/mitos-editor/mitos/pull/856))
- *(protocol)* reuse Sonic JSON output buffers ([#858](https://github.com/mitos-editor/mitos/pull/858))
- *(search)* reuse cached directory-entry file types
- *(picker)* update file membership incrementally with safe rescans
- *(search)* filter selected replacements before position conversion ([#863](https://github.com/mitos-editor/mitos/pull/863))
- *(layout)* store colored inline annotations in one layer ([#864](https://github.com/mitos-editor/mitos/pull/864))
- *(diagnostics)* retain positions and lines before edits ([#865](https://github.com/mitos-editor/mitos/pull/865))
- *(view)* avoid cloning edit text for each closed fold ([#862](https://github.com/mitos-editor/mitos/pull/862))
- *(ui)* coalesce highlight scheduling and consume redraw requests ([#870](https://github.com/mitos-editor/mitos/pull/870))
- *(render)* cache viewport syntax style prefixes across frames ([#871](https://github.com/mitos-editor/mitos/pull/871))
- *(spelling)* match ignore rules with a regex set ([#960](https://github.com/mitos-editor/mitos/pull/960))
- *(search)* use memchr for match coordinates ([#958](https://github.com/mitos-editor/mitos/pull/958))
- *(core)* scan line endings with memchr ([#959](https://github.com/mitos-editor/mitos/pull/959))

## [0.1.3](https://github.com/mitos-editor/mitos/compare/v0.1.2...v0.1.3) - 2026-10-30

### Highlights

- Experimental [Git diffing](https://mitos.computer/docs/version-control.html#reviewing-changes): review changes in full-screen buffers with syntax highlighting, line numbers, and automatic updates as you edit or stage files. Optional syntax-aware comparison makes reformatted code easier to review. [Share feedback on Git integration](https://github.com/mitos-editor/mitos/discussions/785).
- Stage and unstage files, browse and apply stashes, and explore [file and repository history](https://mitos.computer/docs/version-control.html#git-history) without leaving Mitos. Preview past changes, open older versions, and compare them with your unsaved edits.
- [Resolve merge conflicts](https://mitos.computer/docs/version-control.html#resolving-conflicts) with actions to accept the current side, incoming side, or both. Undo a choice like any other edit, and inspect either side or the base version in a separate split.
- Experimental [global search and replace](https://mitos.computer/docs/pickers.html#replacing-global-search-results), with path filters and regex captures. Replace one match or all matches in the filtered files; open buffers keep replacements unsaved, while unopened files are updated on disk. [Share feedback on search and replace](https://github.com/mitos-editor/mitos/discussions/783).
- [Fold code or selected lines](https://mitos.computer/docs/folding.html) to focus on what you are editing. Folds can be nested, each split keeps its own folds, and searching or jumping into hidden text reveals it automatically.
- [Resize splits](https://mitos.computer/docs/files.html#resize-splits) with directional keys, confirm the layout with Enter, or restore it with Escape. Equalize splits, swap adjacent views with shifted arrow keys, and cycle through splits in either direction.
- Run interactive terminal tools such as `fzf` from commands and keybindings with [interactive shell expansions](https://mitos.computer/docs/command-line.html#expansions) on Unix, then use their output in Mitos commands.
- Move selected lines up and down with `Ctrl-k` and `Ctrl-j`. [Sort selections](https://mitos.computer/docs/commands.html#sorting-selected-text) by number, natural order, length, or a regex key, with options to ignore case and reverse the result.
- Reclaim a screen row by letting the [command line share the statusline](https://mitos.computer/docs/configuration.html#editorcommand-line). The statusline can also show your current search match and total count, and new commands jump between diagnostics of a chosen severity.
- Set [`MITOS_CONFIG_DIR`](https://mitos.computer/docs/configuration.html#configuration-files-and-precedence) to keep your configuration, snippets, and custom runtime files in a directory of your choice. Health checks now show configured tool arguments and respect workspace trust.
- Added Packer HCL support and more language-server choices for KDL, OpenTofu, and Rego, alongside improvements to file detection, highlighting, indentation, textobjects, and theme contrast.
- More reliable picker navigation, Unicode rendering and editing, clipboard access in WezTerm, terminal suspend and resume, and grammar updates. Syntax highlighting appears sooner while embedded-language queries load.

### Upgrade notes

- `Space g` now opens the [Git menu](https://mitos.computer/docs/version-control.html); use `Space g s` to open changed files. The documentation includes a binding to restore the previous shortcut.
- When [installing from source](https://mitos.computer/docs/building-from-source.html), use `cargo xtask install` to install the executable together with its runtime files.

### Added

- *(vcs)* add undoable conflict resolution and source inspection ([#821](https://github.com/mitos-editor/mitos/pull/821))
- *(config)* support MITOS_CONFIG_DIR ([#709](https://github.com/mitos-editor/mitos/pull/709))
- *(ui)* allow the command line to share the statusline ([#838](https://github.com/mitos-editor/mitos/pull/838))
- *(health)* show configured tool arguments ([#681](https://github.com/mitos-editor/mitos/pull/681))
- *(view)* add split resize support ([#807](https://github.com/mitos-editor/mitos/pull/807)) ([#818](https://github.com/mitos-editor/mitos/pull/818))
- add code folding ([#651](https://github.com/mitos-editor/mitos/pull/651))
- *(diagnostics)* add severity-specific navigation commands ([#748](https://github.com/mitos-editor/mitos/pull/748))
- *(vcs)* group Git commands in a discoverable menu ([#820](https://github.com/mitos-editor/mitos/pull/820))
- *(editing)* add moving selected lines up and down ([#819](https://github.com/mitos-editor/mitos/pull/819))
- *(vcs)* refresh live review buffers automatically
- *(vcs)* preview historical file diffs in pickers
- *(vcs)* add native file and repository history browsers
- *(vcs)* keep diff buffer labels concise and stable
- *(vcs)* highlight review buffers with source syntax
- *(vcs)* add full-screen Git diff review
- *(vcs)* add Git picker staging and stash workflows
- *(vcs)* add configurable syntax-aware change review
- *(vcs)* add native change review
- add global search and replace ([#13](https://github.com/mitos-editor/mitos/pull/13))
- *(commands)* add interactive shell expansions ([#780](https://github.com/mitos-editor/mitos/pull/780))
- *(keymap)* add shifted-arrow split swap bindings ([#769](https://github.com/mitos-editor/mitos/pull/769))
- *(search)* show search position and match count in the statusline ([#772](https://github.com/mitos-editor/mitos/pull/772))
- *(vcs)* honor search wrapping in change navigation ([#725](https://github.com/mitos-editor/mitos/pull/725))
- *(editing)* extend selection sorting options ([#773](https://github.com/mitos-editor/mitos/pull/773))
- *(palette)* show typable command aliases ([#731](https://github.com/mitos-editor/mitos/pull/731))
- *(diagnostics)* distinguish plain severity markers by shape ([#767](https://github.com/mitos-editor/mitos/pull/767))
- *(commands)* show Unicode categories in character info ([#682](https://github.com/mitos-editor/mitos/pull/682))
- *(keymap)* bind reverse split rotation ([#698](https://github.com/mitos-editor/mitos/pull/698))
- *(ruby)* add method-call argument textobjects ([#667](https://github.com/mitos-editor/mitos/pull/667))
- *(install)* copy runtime assets when installing from source ([#658](https://github.com/mitos-editor/mitos/pull/658))
- *(picker)* refresh buffers and diagnostics from editor state
- *(debugger)* support breakpoints in adapter-owned sources
- *(debugger)* refresh invalidated inspection data in place
- *(languages)* improve file detection and comment defaults ([#664](https://github.com/mitos-editor/mitos/pull/664))
- *(languages)* add Packer HCL templates ([#694](https://github.com/mitos-editor/mitos/pull/694))
- *(language)* accept file extensions in set-language ([#722](https://github.com/mitos-editor/mitos/pull/722))
- *(debugger)* show inline runtime values in source ([#511](https://github.com/mitos-editor/mitos/pull/511))
- *(theme)* add border style support ([#517](https://github.com/mitos-editor/mitos/pull/517))
- *(vcs)* include merged branches in repository history
- *(vcs)* add pinned history queries and immutable revision sources
- *(snippets)* support split collections and punctuation triggers
- *(snippets)* complete native insertion, workspace scopes, and variables
- *(snippets)* load user definitions into native completion
- *(editor)* support native block cursors ([#623](https://github.com/mitos-editor/mitos/pull/623))
- *(rulers)* port configurable foreground rulers from Helix ([#630](https://github.com/mitos-editor/mitos/pull/630))
- *(picker)* add centered layout preference ([#624](https://github.com/mitos-editor/mitos/pull/624))
- *(editor)* render trailing whitespace independently ([#540](https://github.com/mitos-editor/mitos/pull/540))
- *(debugger)* add session switching and selected-session status

### Fixed

- *(keymap)* stop sequences after closing the last view ([#673](https://github.com/mitos-editor/mitos/pull/673))
- *(windows)* confirm split resizing with Enter ([#835](https://github.com/mitos-editor/mitos/pull/835))
- *(startup)* apply line arguments to piped input ([#713](https://github.com/mitos-editor/mitos/pull/713))
- *(health)* respect workspace trust and constrain grammar names ([#671](https://github.com/mitos-editor/mitos/pull/671))
- make split resizing directional with faster defaults ([#831](https://github.com/mitos-editor/mitos/pull/831))
- *(clipboard)* prefer readable native providers in WezTerm ([#690](https://github.com/mitos-editor/mitos/pull/690))
- *(vcs)* simplify Git menu shortcuts ([#828](https://github.com/mitos-editor/mitos/pull/828))
- *(picker)* keep cursor on its visible row when paging ([#779](https://github.com/mitos-editor/mitos/pull/779)) ([#809](https://github.com/mitos-editor/mitos/pull/809))
- *(term)* reclaim terminal before dispatching resumed events ([#804](https://github.com/mitos-editor/mitos/pull/804))
- *(cli)* handle help and version without a home directory ([#801](https://github.com/mitos-editor/mitos/pull/801))
- *(search)* harden replacement safety and preview updates ([#800](https://github.com/mitos-editor/mitos/pull/800))
- *(search)* replace unopened files in background and add picker hints ([#784](https://github.com/mitos-editor/mitos/pull/784))
- *(vcs)* expose direct Git shortcuts in picker help
- *(vcs)* distinguish opening files from opening diffs
- *(vcs)* clarify comparison controls in the Git picker
- *(picker)* resume source loading after matching settles
- *(vcs)* scope historical review work to native documents
- *(vcs)* adapt picker actions to current quicklist callbacks
- *(vcs)* honor captured document encoding in reviews
- *(vcs)* bound review workers and track conversion inputs
- *(selection)* choose sibling groups by named children ([#680](https://github.com/mitos-editor/mitos/pull/680))
- *(search)* preserve invalid-pattern details and clear stale errors ([#734](https://github.com/mitos-editor/mitos/pull/734))
- *(health)* report runtime problems for language checks ([#740](https://github.com/mitos-editor/mitos/pull/740))
- *(lsp)* reveal the cursor after jumping to a location ([#738](https://github.com/mitos-editor/mitos/pull/738))
- *(macros)* clear pending counts after outermost replay ([#676](https://github.com/mitos-editor/mitos/pull/676))
- *(uri)* recognize file schemes without case sensitivity ([#695](https://github.com/mitos-editor/mitos/pull/695))
- *(render)* keep jump labels above syntax decorations ([#704](https://github.com/mitos-editor/mitos/pull/704))
- *(kotlin)* keep else bodies at the expected indent ([#711](https://github.com/mitos-editor/mitos/pull/711))
- *(picker)* preserve filenames in narrow path columns ([#661](https://github.com/mitos-editor/mitos/pull/661))
- *(popup)* keep clamped scrolling stable across redraws ([#663](https://github.com/mitos-editor/mitos/pull/663))
- *(rulers)* preserve glyphs beneath hidden whitespace ([#656](https://github.com/mitos-editor/mitos/pull/656))
- allow disabling popup borders ([#655](https://github.com/mitos-editor/mitos/pull/655))
- *(buffer)* advance text and history revisions together during replay
- *(render)* display editable control characters safely ([#745](https://github.com/mitos-editor/mitos/pull/745))
- *(comments)* count Unicode tokens in character offsets ([#675](https://github.com/mitos-editor/mitos/pull/675))
- *(wrapping)* keep wide graphemes inside the viewport ([#696](https://github.com/mitos-editor/mitos/pull/696))
- *(increment)* prevent hangs and preserve numeric formatting ([#677](https://github.com/mitos-editor/mitos/pull/677))
- *(debugger)* integrate frame paging and adapter sources into main
- *(debugger)* synchronize breakpoints with saved and renamed sources
- *(debugger)* map source breakpoints through document edits
- *(grammar)* check out the fetched grammar revision ([#684](https://github.com/mitos-editor/mitos/pull/684))
- *(grammar)* write installed grammars to the user data runtime
- *(go)* indent incomplete case bodies on a new line ([#753](https://github.com/mitos-editor/mitos/pull/753))
- *(indent)* in gdscript newline after a block's last line had no indent ([#374](https://github.com/mitos-editor/mitos/pull/374))
- save and format ([#76](https://github.com/mitos-editor/mitos/pull/76))
- *(paths)* exclude trailing sentence punctuation ([#692](https://github.com/mitos-editor/mitos/pull/692))
- *(theme)* use a widely supported unverified breakpoint glyph ([#670](https://github.com/mitos-editor/mitos/pull/670))
- *(picker)* remove extra left padding when using icons ([#640](https://github.com/mitos-editor/mitos/pull/640))
- *(tui)* preserve terminal-managed backgrounds ([#733](https://github.com/mitos-editor/mitos/pull/733))
- *(tui)* restore terminal modes only while claimed ([#668](https://github.com/mitos-editor/mitos/pull/668))
- *(vcs)* simplify Windows paths passed to Git
- *(vcs)* enforce workspace trust for repository filters
- *(vcs)* retain repository identity for historical source labels
- *(vcs)* retain historical source syntax through language refresh
- *(files)* create parent directories before moving a file ([#736](https://github.com/mitos-editor/mitos/pull/736))
- *(dap)* request termination through disconnect when supported ([#712](https://github.com/mitos-editor/mitos/pull/712))
- *(xtask)* enable HTTPS for grammar updates
- *(rulers)* preserve background rulers with explicit styles ([#633](https://github.com/mitos-editor/mitos/pull/633))

### Other

- *(syntax)* color the root language before injections compile ([#104](https://github.com/mitos-editor/mitos/pull/104)) ([#812](https://github.com/mitos-editor/mitos/pull/812))
- *(ui)* share menu and picker list navigation ([#797](https://github.com/mitos-editor/mitos/pull/797))
- *(ci)* speed up test builds and command fixtures ([#805](https://github.com/mitos-editor/mitos/pull/805))
- *(tui)* use Ratatui tables after row preparation ([#795](https://github.com/mitos-editor/mitos/pull/795))
- *(term)* acknowledge interactive shell command completion ([#798](https://github.com/mitos-editor/mitos/pull/798))
- *(highlights)* share styled syntax and overlay spans ([#796](https://github.com/mitos-editor/mitos/pull/796))
- *(ui)* use Ratatui graphics types directly ([#792](https://github.com/mitos-editor/mitos/pull/792))
- *(clipboard)* share native and terminal provider detection ([#791](https://github.com/mitos-editor/mitos/pull/791))
- *(statusline)* wait for current search counts
- *(vcs)* select diff engines from configuration
- *(vcs)* describe review and history workflows in plain English
- *(vcs)* format native stash inspection assertions
- *(vcs)* bound review frame settling after callbacks
- *(vcs)* integrate diff review with native editor buffers
- *(vcs)* keep diff fixtures independent of Git line-ending defaults
- *(vcs)* reuse captured review sources and engine results
- *(compositor)* use type identity for component lookup ([#699](https://github.com/mitos-editor/mitos/pull/699))
- *(buffer)* own text savepoint tracking
- *(buffer)* own text history implementation and navigation types ([#375](https://github.com/mitos-editor/mitos/pull/375))
- *(buffer)* share immutable snapshots across document work
- *(buffer)* extract text state and undo ownership into a crate
- *(clipboard)* extract provider settings and native backends ([#361](https://github.com/mitos-editor/mitos/pull/361))
- *(completion)* isolate previews from live document edits
- *(text)* migrate the workspace to Ropey 2 ([#583](https://github.com/mitos-editor/mitos/pull/583))
- *(diagnostics)* extract shared values and edit-mapped collections
- *(debugger)* bind source operations to live document identities
- *(debugger)* make session lifecycle transitions explicit ([#477](https://github.com/mitos-editor/mitos/pull/477))
- *(debugger)* depend on protocol types without the async client
- *(debugger)* extract editor-independent state models
- *(event)* replace erased hooks with typed callback lists ([#793](https://github.com/mitos-editor/mitos/pull/793))
- *(grammar)* separate native grammar build tooling ([#360](https://github.com/mitos-editor/mitos/pull/360))
- *(textobjects)* move range collection into core and language
- *(symbols)* separate syntax queries from picker presentation
- *(language)* separate semantic coverage from interactive parse deadlines
- *(language)* own query feature metadata ([#404](https://github.com/mitos-editor/mitos/pull/404))
- *(core)* separate text and display coordinates ([#383](https://github.com/mitos-editor/mitos/pull/383))
- *(language)* drop serialization dependencies owned by configuration
- *(language)* extract parser-independent configuration crate
- *(language)* resolve parser state through its owning loader
- *(language)* extract syntax and structural editing from core
- *(debugger)* share launch template resolution across frontends ([#479](https://github.com/mitos-editor/mitos/pull/479))
- *(debugger)* separate launch configuration from DAP types
- *(language-config)* own spelling settings and dictionary identifiers ([#403](https://github.com/mitos-editor/mitos/pull/403))
- *(search)* share workspace traversal policy
- *(search)* extract workspace search engine ([#362](https://github.com/mitos-editor/mitos/pull/362))
- *(text-io)* extract stream encoding and decoding ([#363](https://github.com/mitos-editor/mitos/pull/363))
- *(config)* move border style to editor settings ([#521](https://github.com/mitos-editor/mitos/pull/521))
- *(theme)* own icon lookup and presentation values ([#400](https://github.com/mitos-editor/mitos/pull/400))
- *(core)* separate text primitives from structural editing
- *(theme)* extract theme interpretation from editor state
- *(vcs)* consume filter input in trust regression fixtures
- *(vcs)* isolate history fixtures from Git config and native path spellings
- *(vcs)* share historical worker requests through Arc
- *(workspace)* extract root discovery and trust policy
- *(completion)* index the latest document snapshots
- *(word-index)* check cancellation during input scanning ([#575](https://github.com/mitos-editor/mitos/pull/575))
- *(words)* extract incremental Unicode word indexing ([#414](https://github.com/mitos-editor/mitos/pull/414))
- *(watcher)* extract native file watching into file-watch ([#525](https://github.com/mitos-editor/mitos/pull/525))
- *(layout)* extract document-independent pane layout
- *(symbols)* extract syntax-symbols engine crate ([#613](https://github.com/mitos-editor/mitos/pull/613))
- *(layout)* distinguish display positions from document coordinates
- *(layout)* extract renderer-independent text layout ([#384](https://github.com/mitos-editor/mitos/pull/384))
- *(config)* default to rounded borders and trailing whitespace ([#577](https://github.com/mitos-editor/mitos/pull/577))
- *(rendering)* extract the text-render crate
- *(config)* extract editor settings into editor-config
- *(fuzzy)* extract matching policies and reusable consumer state ([#409](https://github.com/mitos-editor/mitos/pull/409))
- *(diff)* extract text comparison and reusable line differencing ([#413](https://github.com/mitos-editor/mitos/pull/413))

## [0.1.2](https://github.com/mitos-editor/mitos/compare/v0.1.1...v0.1.2) - 2026-10-23

### Highlights

- Define your own snippets without a language server. Insert them through completion, a picker, or keybindings, split collections across files, and share project snippets through trusted workspaces.
- User-defined and language-server snippets can insert selected text, filenames, workspace paths, clipboard contents, dates, and random values, with support for variable transforms.
- More UI customization: native terminal block cursors, centered pickers at any terminal size, and glyph rulers with configurable characters.
- Picker matching ignores decorative icons, icon spacing is tighter, and previews show unsaved changes when opening relative paths.
- Save-and-quit stays responsive while formatting and writing, preserves unsaved edits when writes fail, and waits for saves to finish before closing. External formatters have a configurable timeout, and LSP formatting uses the document's indentation width.
- Completion previews, repeated insertion, and nested snippet placeholders preserve edits, cursor positions, and navigation more reliably.
- Path-based settings refresh more consistently, and workspace symbol searches use the same case-matching rules for open buffers and files.
- Further internal restructuring shares editing, movement, search, and pane operations across frontends, separates rendering from input, and updates the text engine to Ropey 2.

### Upgrade notes

- Ruler settings now use `[editor.rulers]`, with `columns`, `style`, and `character` options. Existing `editor.rulers = [...]` arrays still work; `:config-migrate` updates them to the new format.

### Added

- *(quicklist)* add locations and remove entries from picker ([#638](https://github.com/mitos-editor/mitos/pull/638))
- *(snippets)* support split collections and punctuation triggers
- *(snippets)* complete native insertion, workspace scopes, and variables
- *(snippets)* load user definitions into native completion
- *(editor)* support native block cursors ([#623](https://github.com/mitos-editor/mitos/pull/623))
- *(rulers)* port configurable foreground rulers from Helix ([#630](https://github.com/mitos-editor/mitos/pull/630))
- *(picker)* add centered layout preference ([#624](https://github.com/mitos-editor/mitos/pull/624))
- *(picker)* refresh buffers and diagnostics from editor state
- *(debugger)* support breakpoints in adapter-owned sources
- *(debugger)* refresh invalidated inspection data in place
- *(debugger)* show inline runtime values in source ([#511](https://github.com/mitos-editor/mitos/pull/511))
- *(snippets)* resolve document variables from insertion snapshots ([#642](https://github.com/mitos-editor/mitos/pull/642))
- *(theme)* add border style support ([#517](https://github.com/mitos-editor/mitos/pull/517))
- *(editor)* render trailing whitespace independently ([#540](https://github.com/mitos-editor/mitos/pull/540))
- *(debugger)* add session switching and selected-session status

### Fixed

- *(picker)* preview unsaved buffers for relative paths ([#641](https://github.com/mitos-editor/mitos/pull/641))
- *(picker)* remove extra left padding when using icons ([#640](https://github.com/mitos-editor/mitos/pull/640))
- *(picker)* exclude decorative icons from fuzzy matching ([#637](https://github.com/mitos-editor/mitos/pull/637))
- *(rulers)* preserve background rulers with explicit styles ([#633](https://github.com/mitos-editor/mitos/pull/633))
- save and format ([#76](https://github.com/mitos-editor/mitos/pull/76))
- *(completion)* replay snippet edits and cursor state ([#601](https://github.com/mitos-editor/mitos/pull/601))
- *(buffer)* advance text and history revisions together during replay
- *(debugger)* integrate frame paging and adapter sources into main
- *(debugger)* synchronize breakpoints with saved and renamed sources
- *(debugger)* map source breakpoints through document edits
- *(grammar)* write installed grammars to the user data runtime
- *(indent)* in gdscript newline after a block's last line had no indent ([#374](https://github.com/mitos-editor/mitos/pull/374))
- *(snippets)* skip nested defaults removed by placeholder edits
- *(snippets)* preserve nested navigation and validate placeholder graphs
- *(settings)* refresh path overrides through one document owner ([#612](https://github.com/mitos-editor/mitos/pull/612))
- *(symbols)* apply one case policy to buffers and files

### Other

- *(snippets)* clarify ownership and consolidate editing state
- *(completion)* isolate previews from live document edits
- *(lsp)* keep registry mutation inside the editor
- *(reload)* own file notifications in editor operations
- *(panes)* complete splits and scroll explicit views ([#614](https://github.com/mitos-editor/mitos/pull/614))
- *(editor)* own document setting operations ([#603](https://github.com/mitos-editor/mitos/pull/603))
- *(search)* share buffer matching and editor coordination ([#587](https://github.com/mitos-editor/mitos/pull/587))
- *(editing)* separate view synchronization from text operations
- *(editor)* share snippet session operations ([#588](https://github.com/mitos-editor/mitos/pull/588))
- *(movement)* share ordinary text motions
- *(movement)* share character finds and primary selection rotation
- *(ui)* separate pane rendering from editor input
- *(input)* isolate checked insert replay
- *(buffer)* own text savepoint tracking
- *(editor)* share successful input effects
- *(editing)* use one fallible mutation contract
- *(text)* migrate the workspace to Ropey 2 ([#583](https://github.com/mitos-editor/mitos/pull/583))
- *(buffer)* own text history implementation and navigation types ([#375](https://github.com/mitos-editor/mitos/pull/375))
- *(buffer)* share immutable snapshots across document work
- *(buffer)* extract text state and undo ownership into a crate
- *(clipboard)* extract provider settings and native backends ([#361](https://github.com/mitos-editor/mitos/pull/361))
- *(diagnostics)* extract shared values and edit-mapped collections
- *(debugger)* bind source operations to live document identities
- *(debugger)* make session lifecycle transitions explicit ([#477](https://github.com/mitos-editor/mitos/pull/477))
- *(debugger)* depend on protocol types without the async client
- *(debugger)* extract editor-independent state models
- *(grammar)* separate native grammar build tooling ([#360](https://github.com/mitos-editor/mitos/pull/360))
- *(textobjects)* move range collection into core and language
- *(symbols)* separate syntax queries from picker presentation
- *(language)* separate semantic coverage from interactive parse deadlines
- *(language)* own query feature metadata ([#404](https://github.com/mitos-editor/mitos/pull/404))
- *(core)* separate text and display coordinates ([#383](https://github.com/mitos-editor/mitos/pull/383))
- *(language)* drop serialization dependencies owned by configuration
- *(language)* extract parser-independent configuration crate
- *(language)* resolve parser state through its owning loader
- *(language)* extract syntax and structural editing from core
- *(debugger)* share launch template resolution across frontends ([#479](https://github.com/mitos-editor/mitos/pull/479))
- *(debugger)* separate launch configuration from DAP types
- *(language-config)* own spelling settings and dictionary identifiers ([#403](https://github.com/mitos-editor/mitos/pull/403))
- *(snippets)* use native path components in collection assertions
- *(search)* share workspace traversal policy
- *(search)* extract workspace search engine ([#362](https://github.com/mitos-editor/mitos/pull/362))
- *(text-io)* extract stream encoding and decoding ([#363](https://github.com/mitos-editor/mitos/pull/363))
- *(config)* move border style to editor settings ([#521](https://github.com/mitos-editor/mitos/pull/521))
- *(theme)* own icon lookup and presentation values ([#400](https://github.com/mitos-editor/mitos/pull/400))
- *(core)* separate text primitives from structural editing
- *(theme)* extract theme interpretation from editor state
- *(snippets)* derive workspace source paths from the document
- *(completion)* index the latest document snapshots
- reuse default documents and debugger message framing ([#622](https://github.com/mitos-editor/mitos/pull/622))
- *(symbols)* extract syntax-symbols engine crate ([#613](https://github.com/mitos-editor/mitos/pull/613))
- *(symbols)* separate blocking workspace scans
- *(workspace)* extract root discovery and trust policy
- *(word-index)* check cancellation during input scanning ([#575](https://github.com/mitos-editor/mitos/pull/575))
- *(words)* extract incremental Unicode word indexing ([#414](https://github.com/mitos-editor/mitos/pull/414))
- *(watcher)* extract native file watching into file-watch ([#525](https://github.com/mitos-editor/mitos/pull/525))
- *(layout)* extract document-independent pane layout
- *(layout)* distinguish display positions from document coordinates
- *(layout)* extract renderer-independent text layout ([#384](https://github.com/mitos-editor/mitos/pull/384))
- *(config)* default to rounded borders and trailing whitespace ([#577](https://github.com/mitos-editor/mitos/pull/577))
- *(rendering)* extract the text-render crate
- *(config)* extract editor settings into editor-config
- *(fuzzy)* extract matching policies and reusable consumer state ([#409](https://github.com/mitos-editor/mitos/pull/409))
- *(diff)* extract text comparison and reusable line differencing ([#413](https://github.com/mitos-editor/mitos/pull/413))

## [0.1.1](https://github.com/mitos-editor/mitos/compare/v0.1.0...v0.1.1) - 2026-10-20

### Highlights

- Pickers update as files, Git changes, diagnostics, and search results
  change, while preserving your selection and navigation.
- Inline Git blame shows who last changed a line. A new blame popup
  provides full commit details, and changed-file pickers include staged files.
- Language servers can provide inline completion suggestions and code
  lenses, such as run and test actions beside your code.
- Debugging gains session switching, inline runtime values, expandable
  variables, and more reliable breakpoint tracking.
- More UI customization: configurable statusline layouts, component
  keybindings, menu labels, and border styles. Pickers have clearer titles,
  and the active buffer stays visible in the buffer bar.
- Updated language grammars and syntax queries, broader language-server
  configuration, and support for choosing the first available server.
- Shell commands and more language-server and debugger operations run
  without blocking editing. Startup performance also improves.
- Added shell and PowerShell installers, improved terminal detection,
  and reorganized documentation.
- Extensive internal restructuring separates editor features from the
  terminal interface, alongside fixes to saving, formatting, completion,
  clipboard handling, and asynchronous operations.

### Upgrade notes

- Configuration is now grouped by feature. Older setting names still work;
  `:config-migrate` updates them after confirmation and creates a backup.
- Rounded borders and visible trailing whitespace are now the defaults.
- `Space E` opens the current folder.
- Installed grammars now use the user data runtime directory. Existing
  configuration runtime overrides remain supported and take priority.

### Added

- *(bufferline)* keep the active buffer visible ([#543](https://github.com/mitos-editor/mitos/pull/543))
- *(editor)* render trailing whitespace independently ([#540](https://github.com/mitos-editor/mitos/pull/540))
- *(picker)* label built-in pickers with titles ([#541](https://github.com/mitos-editor/mitos/pull/541))
- *(commands)* evaluate shell expansions without blocking the editor
- *(debugger)* show inline runtime values in source ([#511](https://github.com/mitos-editor/mitos/pull/511))
- *(debugger)* inspect evaluated values through owned variable pages
- *(debugger)* support breakpoints in adapter-owned sources
- *(debugger)* page variable children on demand
- *(debugger)* refresh invalidated inspection data in place
- *(debugger)* browse scopes and nested variables lazily
- *(debugger)* add session switching and selected-session status
- *(picker)* refresh symbols and unsaved search results
- *(picker)* refresh buffers and diagnostics from editor state
- *(picker)* refresh search matches and changed-file status
- *(picker)* refresh file lists without losing selection
- *(vcs)* add blame details and clarify change restoration ([#388](https://github.com/mitos-editor/mitos/pull/388))
- *(lsp)* add ordered server alternatives and expand language coverage ([#342](https://github.com/mitos-editor/mitos/pull/342))
- inline git blame ([#107](https://github.com/mitos-editor/mitos/pull/107))
- *(keymap)* add configurable menu and command labels ([#134](https://github.com/mitos-editor/mitos/pull/134))
- *(all)* restructure configuration ([#122](https://github.com/mitos-editor/mitos/pull/122))
- *(ui)* make statusline layout configurable ([#127](https://github.com/mitos-editor/mitos/pull/127))
- add component keymaps and buffer picker close action ([#126](https://github.com/mitos-editor/mitos/pull/126))
- *(lsp)* code lenses ([#121](https://github.com/mitos-editor/mitos/pull/121))
- *(lsp)* support inline completion ghost text ([#117](https://github.com/mitos-editor/mitos/pull/117))
- *(view)* support undoable document-only transactions ([#303](https://github.com/mitos-editor/mitos/pull/303))
- *(loader)* discover runtimes in the user data directory
- *(lsp)* cancel abandoned and timed-out requests ([#298](https://github.com/mitos-editor/mitos/pull/298))
- *(theme)* add border style support ([#517](https://github.com/mitos-editor/mitos/pull/517))
- *(debugger)* make session selection explicit across adapter lifetimes
- *(terminal)* detect Kitty and Alacritty launchers ([#315](https://github.com/mitos-editor/mitos/pull/315))
- *(config)* configure zellij as terminal.launcher if running inside it ([#314](https://github.com/mitos-editor/mitos/pull/314))
- *(xtask)* automate weekly grammar updates ([#294](https://github.com/mitos-editor/mitos/pull/294))

### Fixed

- *(editing)* propagate interactive edit failures before follow-up effects
- *(completion)* preview additional text edits ([#561](https://github.com/mitos-editor/mitos/pull/561))
- *(ui)* keep key help above the statusline ([#551](https://github.com/mitos-editor/mitos/pull/551))
- *(editor)* scope file preflight guards to affected documents
- *(grammar)* write installed grammars to the user data runtime
- *(debugger)* integrate frame paging and adapter sources into main
- *(debugger)* map source breakpoints through document edits
- *(debugger)* wait for managed TCP adapter readiness
- *(debugger)* model thread execution and honor continue responses ([#460](https://github.com/mitos-editor/mitos/pull/460))
- *(debugger)* normalize UTF-16 source locations and validate lines ([#461](https://github.com/mitos-editor/mitos/pull/461))
- *(debugger)* own reverse requests and support stdio child sessions
- *(debugger)* end sessions when adapter transports close
- *(picker)* preserve navigation during background refreshes
- *(watcher)* track Git index changes without polling
- *(picker)* publish refresh results during continuous changes ([#428](https://github.com/mitos-editor/mitos/pull/428))
- *(keymap)* use space "E" to open current folder (reverts space ".") ([#427](https://github.com/mitos-editor/mitos/pull/427))
- *(picker)* refresh cached previews after filesystem changes
- *(vcs)* include staged changes in changed-file pickers ([#401](https://github.com/mitos-editor/mitos/pull/401))
- *(indent)* in gdscript newline after a block's last line had no indent ([#374](https://github.com/mitos-editor/mitos/pull/374))
- *(term)* bind queued UI work to its originating session ([#354](https://github.com/mitos-editor/mitos/pull/354))
- *(lsp)* open documents after editor initialization exactly once ([#351](https://github.com/mitos-editor/mitos/pull/351))
- *(save)* drain accepted jobs and writes after failures ([#305](https://github.com/mitos-editor/mitos/pull/305))
- *(format)* reject callbacks after view rebinding ([#301](https://github.com/mitos-editor/mitos/pull/301))
- *(term)* initialize frontend destinations and hooks once ([#331](https://github.com/mitos-editor/mitos/pull/331))
- *(term)* race condition on config tests
- *(palette)* deliver command continuations after closing ([#304](https://github.com/mitos-editor/mitos/pull/304))
- *(config)* make configuration migration explicit ([#135](https://github.com/mitos-editor/mitos/pull/135))
- *(lsp)* clear diagnostics when restarting or stopping servers ([#118](https://github.com/mitos-editor/mitos/pull/118))
- *(buffer)* advance text and history revisions together during replay
- *(dap)* preserve and format structured request errors
- *(dap)* sequence all outgoing messages in queue order
- *(debugger)* apply session capability updates
- *(debugger)* synchronize breakpoints with saved and renamed sources
- *(editor)* enforce resource destination policies ([#507](https://github.com/mitos-editor/mitos/pull/507))
- *(formatting)* capture expansion context from the target document
- *(formatting)* own external-tool processes through cancellation
- *(editor)* reserve save paths through completion delivery
- *(editor)* reject malformed document edit groups ([#508](https://github.com/mitos-editor/mitos/pull/508))
- *(debugger)* suspend configuration work during shutdown
- *(debugger)* reject and cancel launch requests during shutdown ([#481](https://github.com/mitos-editor/mitos/pull/481))
- *(debugger)* isolate asynchronous results across session switches
- *(registers)* preserve clipboard contents and failed-write state ([#412](https://github.com/mitos-editor/mitos/pull/412))
- *(view)* preserve document lifecycle event identities ([#300](https://github.com/mitos-editor/mitos/pull/300))
- detect file encoding using only bytes actually read ([#114](https://github.com/mitos-editor/mitos/pull/114))

### Other

- *(editor)* share mode entry and scope append restoration to views
- *(registers)* share editor operations and preflight edits
- *(editing)* extract selection transformation transactions
- *(editing)* share surround edits and validate replacement previews
- *(editing)* share structural selection and navigation
- *(textobjects)* move range collection into core and language
- *(editing)* use document-owned syntax resources
- *(movement)* share visual motion and viewport operations
- *(layout)* prepare view layout once per operation
- *(annotations)* pass explicit diagnostic and preview inputs
- *(syntax)* give documents explicit resource snapshots
- *(rendering)* extract the text-render crate
- *(rendering)* pass explicit text rendering inputs
- *(application)* separate startup configuration and protocol adapters
- *(navigation)* share server-requested document opening
- *(lsp)* coordinate work progress in the shared editor
- *(gutters)* keep terminal presentation with the frontend
- *(rendering)* share document highlighting outside EditorView
- *(workspace)* share change tracking across caches and pickers ([#536](https://github.com/mitos-editor/mitos/pull/536))
- *(layout)* extract document-independent pane layout
- *(picker)* give result publication a dedicated owner ([#529](https://github.com/mitos-editor/mitos/pull/529))
- *(search)* move workspace requests into shared editor features ([#530](https://github.com/mitos-editor/mitos/pull/530))
- *(config)* separate schema composition and trusted loading ([#523](https://github.com/mitos-editor/mitos/pull/523))
- *(symbols)* separate syntax queries from picker presentation
- *(search)* share workspace traversal policy
- *(config)* move border style to editor settings ([#521](https://github.com/mitos-editor/mitos/pull/521))
- *(editor)* clarify file mutation outcomes and effects
- *(debugger)* share adapter protocol fixtures and request gates
- *(debugger)* share launch template resolution across frontends ([#479](https://github.com/mitos-editor/mitos/pull/479))
- *(ui)* settle picker renders and wait for completion providers ([#472](https://github.com/mitos-editor/mitos/pull/472))
- *(debugger)* separate launch configuration from DAP types
- *(debugger)* keep adapter clients behind the session API
- generate the default keymap reference ([#463](https://github.com/mitos-editor/mitos/pull/463))
- *(completion)* own menu and preview lifecycle in the shared service ([#445](https://github.com/mitos-editor/mitos/pull/445))
- *(debugger)* own adapter lifetimes and execution state in editor sessions
- *(debugger)* connect and initialize adapters without blocking the editor
- Use binary placeholders when image protocols are unavailable ([#444](https://github.com/mitos-editor/mitos/pull/444))
- *(symbols)* own document picker queries in the editor
- *(symbols)* own workspace providers and cancel picker queries
- *(actions)* coordinate interactive providers in the editor
- *(rename)* own asynchronous preparation and document-bound edits
- *(completion)* centralize preview and acceptance edits ([#438](https://github.com/mitos-editor/mitos/pull/438))
- *(search)* share execution for picker queries and refreshes
- *(debugger)* synchronize source breakpoints asynchronously
- *(shell)* run selection filters as owned asynchronous tasks ([#437](https://github.com/mitos-editor/mitos/pull/437))
- *(completion)* resolve accepted edits asynchronously ([#435](https://github.com/mitos-editor/mitos/pull/435))
- *(files)* coordinate language-server preflight asynchronously ([#434](https://github.com/mitos-editor/mitos/pull/434))
- *(words)* extract incremental Unicode word indexing ([#414](https://github.com/mitos-editor/mitos/pull/414))
- *(debugger)* own asynchronous controls and session-bound inspection
- *(debugger)* validate and launch sessions through editor operations
- *(fuzzy)* extract matching policies and reusable consumer state ([#409](https://github.com/mitos-editor/mitos/pull/409))
- *(editor)* own document language and dictionary changes
- *(diagnostics)* extract shared values and edit-mapped collections
- *(diagnostics)* own storage mapping and protocol publication
- *(registers)* separate storage from editor context resolution ([#410](https://github.com/mitos-editor/mitos/pull/410))
- *(document)* encapsulate file state and persistence ([#405](https://github.com/mitos-editor/mitos/pull/405))
- *(language)* own query feature metadata ([#404](https://github.com/mitos-editor/mitos/pull/404))
- *(language-config)* own spelling settings and dictionary identifiers ([#403](https://github.com/mitos-editor/mitos/pull/403))
- *(theme)* own icon lookup and presentation values ([#400](https://github.com/mitos-editor/mitos/pull/400))
- *(completion)* own provider-bound item models in editor feature ([#396](https://github.com/mitos-editor/mitos/pull/396))
- *(editing)* share paste and register replacement operations ([#399](https://github.com/mitos-editor/mitos/pull/399))
- *(layout)* distinguish display positions from document coordinates
- *(config)* extract editor settings into editor-config
- *(config)* separate settings data from editor runtime behavior
- *(selection)* share document selection transformations ([#392](https://github.com/mitos-editor/mitos/pull/392))
- *(buffer)* own text history implementation and navigation types ([#375](https://github.com/mitos-editor/mitos/pull/375))
- *(layout)* extract renderer-independent text layout ([#384](https://github.com/mitos-editor/mitos/pull/384))
- *(core)* separate text and display coordinates ([#383](https://github.com/mitos-editor/mitos/pull/383))
- *(lsp)* keep server selection and roots in editor integration
- *(lsp)* move editor edit and snippet conversions into view
- *(language)* extract parser-independent configuration crate
- *(editor)* restrict structural document and view mutations ([#386](https://github.com/mitos-editor/mitos/pull/386))
- *(editing)* share insertion and deletion operations ([#385](https://github.com/mitos-editor/mitos/pull/385))
- *(editing)* share transformations and language-aware operations ([#380](https://github.com/mitos-editor/mitos/pull/380))
- *(document)* own state for each document and view together
- *(text-io)* extract stream encoding and decoding ([#363](https://github.com/mitos-editor/mitos/pull/363))
- *(search)* extract workspace search engine ([#362](https://github.com/mitos-editor/mitos/pull/362))
- *(clipboard)* extract provider settings and native backends ([#361](https://github.com/mitos-editor/mitos/pull/361))
- *(grammar)* separate native grammar build tooling ([#360](https://github.com/mitos-editor/mitos/pull/360))
- *(language)* extract syntax and structural editing from core
- *(core)* separate text primitives from structural editing
- *(theme)* extract theme interpretation from editor state
- *(workspace)* extract root discovery and trust policy
- *(debugger)* delegate terminal launches to the frontend ([#353](https://github.com/mitos-editor/mitos/pull/353))
- *(view)* own mode transitions and session effects in the editor ([#352](https://github.com/mitos-editor/mitos/pull/352))
- *(view)* coordinate scratch-file loading through the editor ([#349](https://github.com/mitos-editor/mitos/pull/349))
- *(picker)* own preview loading and rendering in one module ([#346](https://github.com/mitos-editor/mitos/pull/346))
- *(navigation)* share file-link resolution and validate its origin ([#350](https://github.com/mitos-editor/mitos/pull/350))
- *(save)* own ordered write queues and completion accounting ([#324](https://github.com/mitos-editor/mitos/pull/324))
- *(view)* own workspace edits and preserve rejection causes ([#337](https://github.com/mitos-editor/mitos/pull/337))
- *(term)* own goto previews in command prompt sessions ([#339](https://github.com/mitos-editor/mitos/pull/339))
- *(spelling)* own dictionary resources in feature handler ([#338](https://github.com/mitos-editor/mitos/pull/338))
- *(editing)* separate document history from view selections ([#336](https://github.com/mitos-editor/mitos/pull/336))
- *(save)* own the complete save pipeline in view ([#319](https://github.com/mitos-editor/mitos/pull/319))
- *(view)* finish feature ownership and remove handler aliases ([#333](https://github.com/mitos-editor/mitos/pull/333))
- own editor status and redraw signals ([#326](https://github.com/mitos-editor/mitos/pull/326))
- *(view)* share view-bound request snapshots ([#330](https://github.com/mitos-editor/mitos/pull/330))
- *(view)* coordinate language navigation requests ([#325](https://github.com/mitos-editor/mitos/pull/325))
- *(view)* establish document invariants before observers ([#321](https://github.com/mitos-editor/mitos/pull/321))
- own frontend callbacks and event subscriptions ([#318](https://github.com/mitos-editor/mitos/pull/318))
- *(view)* group feature state and coordination ([#320](https://github.com/mitos-editor/mitos/pull/320))
- *(view)* own hover and inlay hint requests ([#317](https://github.com/mitos-editor/mitos/pull/317))
- *(view)* own debugger state and breakpoint mutations ([#316](https://github.com/mitos-editor/mitos/pull/316))
- startup optimization ([#119](https://github.com/mitos-editor/mitos/pull/119))
- *(buffer)* share immutable snapshots across document work
- *(buffer)* extract text state and undo ownership into a crate
- *(diff)* extract text comparison and reusable line differencing ([#413](https://github.com/mitos-editor/mitos/pull/413))
- *(document)* own EditorConfig discovery outside text core ([#397](https://github.com/mitos-editor/mitos/pull/397))
- *(dap)* exercise a pinned Delve adapter in CI
- *(dap)* validate typed replies for standard commands
- *(debugger)* own capabilities and launch settings in sessions
- *(debugger)* bind source operations to live document identities
- *(debugger)* make session lifecycle transitions explicit ([#477](https://github.com/mitos-editor/mitos/pull/477))
- *(debugger)* depend on protocol types without the async client
- *(debugger)* extract editor-independent state models
- *(language)* separate semantic coverage from interactive parse deadlines
- *(language)* drop serialization dependencies owned by configuration
- *(language)* resolve parser state through its owning loader
- *(loader)* compare runtime override paths by directory identity
- *(deps)* bump the rust-dependencies group across 1 directory with 31 updates ([#129](https://github.com/mitos-editor/mitos/pull/129))
- *(lsp)* organize client lifecycle and protocol implementations ([#418](https://github.com/mitos-editor/mitos/pull/418))
- *(lsp)* keep configured feature selection in editor integration ([#393](https://github.com/mitos-editor/mitos/pull/393))
- *(lsp)* restrict registry key dependency to tests
- *(lsp)* clarify ownership of language server identities
- *(lsp)* make registry lifecycle state explicit ([#345](https://github.com/mitos-editor/mitos/pull/345))
- *(spelling)* scan explicit text regions without parser dependencies ([#398](https://github.com/mitos-editor/mitos/pull/398))
- *(stdx)* isolate current-directory mutations ([#296](https://github.com/mitos-editor/mitos/pull/296))
- *(ui)* depend on ratatui-core for shared rendering types ([#526](https://github.com/mitos-editor/mitos/pull/526))
- *(view)* reuse resolved paths between workspace changes ([#572](https://github.com/mitos-editor/mitos/pull/572))
- *(watcher)* extract native file watching into file-watch ([#525](https://github.com/mitos-editor/mitos/pull/525))
- *(debugger)* separate request ownership from commands
- *(debugger)* separate session and inspection request lifetimes
- *(debugger)* process execution events asynchronously
- *(debugger)* separate source breakpoints from adapter bindings
- *(buffer)* return applied changes before document effects
- *(document)* encapsulate buffer text state and history
- *(editor)* group document lifecycle and filesystem operations ([#340](https://github.com/mitos-editor/mitos/pull/340))
- *(view)* co-locate cached document features ([#329](https://github.com/mitos-editor/mitos/pull/329))
- *(view)* separate document text encoding from model state ([#328](https://github.com/mitos-editor/mitos/pull/328))
- *(diagnostics)* replace language-server findings by provider ([#299](https://github.com/mitos-editor/mitos/pull/299))
- *(word-index)* check cancellation during input scanning ([#575](https://github.com/mitos-editor/mitos/pull/575))
- *(config)* default to rounded borders and trailing whitespace ([#577](https://github.com/mitos-editor/mitos/pull/577))

## [0.1.0](https://github.com/mitos-editor/mitos/releases/tag/v0.1.0) - 2026-10-08

Mitos's first release builds on Helix's selection-first editing, multiple
selections, syntax highlighting, language servers, and debugging. These are
the main additions and changes since the fork, including work adapted from
the upstream Helix PRs linked below.

### Added

- [Built-in spell checking](https://mitos.computer/docs/spell-checking.html) for prose and comments, with correction suggestions,
  personal dictionaries, and temporary or permanent word ignores
  ([Helix #15910](https://github.com/helix-editor/helix/pull/15910)).
- [Image previews](https://mitos.computer/docs/image-previews.html) in editor panes and file pickers for PNG, JPEG, GIF, and WebP
  ([#9](https://github.com/mitos-editor/mitos/pull/9)). Previews automatically use
  [Kitty graphics](https://sw.kovidgoyal.net/kitty/graphics-protocol/),
  [Sixel](https://vt100.net/docs/vt3xx-gp/chapter14.html), or
  [iTerm2 inline images](https://iterm2.com/documentation-images.html), depending
  on terminal support, with a half-block character fallback. GIF and WebP
  previews show a still image.
- A [quicklist](https://mitos.computer/docs/quicklist.html) to collect search results, diagnostics, or symbol locations and
  move through them after closing the picker.
- A [picker for changed Git files](https://mitos.computer/docs/keymap.html#space-mode) in the current workspace.
- [Breadcrumb navigation](https://mitos.computer/docs/editor.html#editorbreadcrumb-section) showing the file path and enclosing symbols
  ([Helix #15573](https://github.com/helix-editor/helix/pull/15573)).
- [Custom `:` commands](https://mitos.computer/docs/custom-commands.html) with aliases, command sequences, macros, and arguments.
- [Automatic reloads](https://mitos.computer/docs/configuration.html#editorauto-reload) when files change outside the editor
  ([Helix #14544](https://github.com/helix-editor/helix/pull/14544)).
- [`Alt-r`](https://mitos.computer/docs/keymap.html#changes) to replace selections with entered text and repeat the edit with `.`.
- [Select all matching text objects](https://mitos.computer/docs/keymap.html#match-mode) within a selection
  ([Helix #16088](https://github.com/helix-editor/helix/pull/16088)) and select
  the matched text when opening global search results
  ([Helix #16061](https://github.com/helix-editor/helix/pull/16061)).
- [Toggle breakpoints](https://mitos.computer/docs/debugging.html#debugging-commands) across multiple selections
  ([Helix #16164](https://github.com/helix-editor/helix/pull/16164)).

### Changed

- Rebuilt the terminal interface with Ratatui, with a welcome screen, optional
  file icons, clearer panels, updated [pickers](https://mitos.computer/docs/pickers.html), and a simpler
  [status line](https://mitos.computer/docs/editor.html#editorstatusline-section).
- Command help supports Markdown, and symbol lists use syntax-aware colors.
- Modus Operandi and Modus Vivendi are the default light and dark
  [themes](https://mitos.computer/docs/themes.html).
  The bundled theme collection is smaller.
- The executable is `ms`. [User configuration](https://mitos.computer/docs/configuration.html#configuration-files-and-precedence) lives in `~/.config/mitos`
  (`%AppData%\mitos` on Windows), and project configuration uses `.mitos/`.
- Custom keymaps that used `replace` for character replacement must use
  `replace_char`. The default `r` binding still replaces characters.
- Reorganized the codebase, updated dependencies, and refreshed the [documentation](https://mitos.computer/docs/)
  ([#75](https://github.com/mitos-editor/mitos/pull/75)).

### Fixed

- Reduced blocking work during startup
  ([#17](https://github.com/mitos-editor/mitos/pull/17)), redraws, and code actions
  ([#84](https://github.com/mitos-editor/mitos/pull/84)).
- Improved terminal cursor handling
  ([#101](https://github.com/mitos-editor/mitos/pull/101)), [file explorer](https://mitos.computer/docs/pickers.html#file-explorer)
  navigation, and Windows file watching
  ([#103](https://github.com/mitos-editor/mitos/pull/103)), state paths, and
  line endings.
- Made comment joining syntax-aware
  ([Helix #15992](https://github.com/helix-editor/helix/pull/15992)) and corrected
  formatting defaults on save.
