# Installation

Mitos runs on Linux, macOS, and Windows. The executable is called `ms`.
Use the [installer](#installer), install with [Homebrew](#homebrew-linux-and-macos),
download a [release archive](#release-archives), or use a Linux
[AppImage](#appimage) or [Debian package](#debian-and-ubuntu).
You can also [build from source](./building-from-source.md).

## Installer

### Linux and macOS

```sh
curl -fsSL https://mitos.computer/install.sh | sh
```

The installer selects the right archive, verifies its SHA-256 checksum, and
keeps the executable and runtime together in `$XDG_DATA_HOME/mitos/`
(default: `~/.local/share/mitos/`).
It links `ms` into `~/.local/bin`, without sudo or changes to your shell files.
If that directory is missing from your `PATH`, it prints the command to add it.

To install a specific version:

```sh
curl -fsSL https://mitos.computer/install.sh | sh -s -- --version 0.2.0
```

Rerun the installer to upgrade. Previous versions stay installed, so running
it with an older `--version` switches back. Use `--install-dir` and `--bin-dir`
to choose other directories. The installer leaves an existing `ms` from another
installation alone. View the [shell installer source](https://github.com/mitos-editor/mitos/blob/main/book/install/install.sh).

### Windows

Run in PowerShell 5.1 or newer:

```powershell
& ([scriptblock]::Create((Invoke-RestMethod https://mitos.computer/install.ps1)))
```

To pin a version, add `-Version 0.2.0`:

```powershell
& ([scriptblock]::Create((Invoke-RestMethod https://mitos.computer/install.ps1))) -Version 0.2.0
```

The installer verifies the ZIP's checksum, keeps each version and its runtime
under `%LOCALAPPDATA%\Mitos\versions`, and creates an `ms.cmd` launcher in
`%LOCALAPPDATA%\Mitos\bin`. It adds that directory to your user `Path` and the
current PowerShell session. No administrator access is needed.
Use `-InstallDir` for another location, or `-NoModifyPath` to manage `Path`
yourself. Rerun to upgrade or select another version.
View the [PowerShell installer source](https://github.com/mitos-editor/mitos/blob/main/book/install/install.ps1).

### Nightly builds

Nightlies contain recent changes from `main` and may have bugs. The installer
uses stable releases by default. To try the latest successful nightly:

```sh
curl -fsSL https://mitos.computer/install.sh | sh -s -- --channel nightly
```

Selecting a nightly on Linux or macOS requires Python 3. On Windows:

```powershell
& ([scriptblock]::Create((Invoke-RestMethod https://mitos.computer/install.ps1))) -Channel nightly
```

Run the installer without a channel option to return to stable. To select a
particular build, pass its full tag, such as `nightly-2026-11-09-abcdef123456`,
as `--version` or `-Version`. An explicit version overrides the channel.
The last 14 nightly builds remain available on GitHub. Previously installed
versions remain on your machine.

### Uninstall

On Linux/macOS, remove the installer-created `~/.local/bin/ms` symlink and
`~/.local/share/mitos` directory. On Windows, remove `%LOCALAPPDATA%\Mitos` and
its `bin` entry from your user `Path`. Adjust these paths for custom installs.
Your configuration and personal dictionaries remain in the Mitos configuration
and state directories.

## Homebrew (Linux and macOS)

```sh
brew install mitos
```

## Release archives

Download the archive for your system from
[GitHub Releases](https://github.com/mitos-editor/mitos/releases/latest):

| System | Intel / AMD (x86_64) | ARM64 (aarch64) |
| --- | --- | --- |
| Linux | `mitos-vVERSION-x86_64-linux.tar.xz` | `mitos-vVERSION-aarch64-linux.tar.xz` |
| macOS | `mitos-vVERSION-x86_64-macos.tar.xz` | `mitos-vVERSION-aarch64-macos.tar.xz` |
| Windows | `mitos-vVERSION-x86_64-windows.zip` | `mitos-vVERSION-aarch64-windows.zip` |

`VERSION` is the release number, such as `0.2.0`. Apple Silicon Macs use
`aarch64-macos`; Intel Macs use `x86_64-macos`. Linux archives use glibc.

Extract the archive and keep `runtime/` beside `ms` (`ms.exe` on Windows).
It contains the themes, language queries, dictionaries, and compiled grammars.
No Rust toolchain or grammar compilation is needed.

### Linux and macOS

For example, install version `0.2.0` on an Apple Silicon Mac, using
[GitHub CLI](https://cli.github.com/):

```sh
gh release download v0.2.0 --repo mitos-editor/mitos \
  --pattern 'mitos-v0.2.0-aarch64-macos.tar.xz'
mkdir -p "$HOME/.local/share/mitos" "$HOME/.local/bin"
tar -xJf mitos-v0.2.0-aarch64-macos.tar.xz -C "$HOME/.local/share/mitos"
ln -sfn "$HOME/.local/share/mitos/mitos-v0.2.0-aarch64-macos/ms" \
  "$HOME/.local/bin/ms"
```

For another platform or release, replace the archive and directory names
using the table above. You can also download the archive in your browser.
Add `~/.local/bin` to your shell's `PATH` if it is not already there.
Mitos follows the executable's symlink to find the bundled runtime.

### Windows

Extract the ZIP to a permanent directory, such as
`$HOME\Apps\Mitos\mitos-v0.2.0-x86_64-windows`. Add that directory to your
user `Path` through **Environment Variables**, then open a new terminal.
Keep `ms.exe` and `runtime/` together.

## AppImage

Linux releases include `mitos-vVERSION-x86_64.AppImage` and
`mitos-vVERSION-aarch64.AppImage`. Download the file for your architecture from
[GitHub Releases](https://github.com/mitos-editor/mitos/releases/latest), make it
executable, and run it from a terminal:

```sh
chmod +x mitos-vVERSION-x86_64.AppImage
./mitos-vVERSION-x86_64.AppImage path/to/file
```

Replace `VERSION` with the release number and use `aarch64` on ARM64 Linux.
The AppImage bundles the executable and runtime, including compiled grammars.
It uses the same glibc baseline as the Linux release archives; it requires
glibc 2.35 or newer. Language servers are installed separately.

If FUSE is unavailable, run with extraction enabled:

```sh
APPIMAGE_EXTRACT_AND_RUN=1 ./mitos-vVERSION-x86_64.AppImage path/to/file
```

## Debian and Ubuntu

On x86_64 Debian or Ubuntu, download the `.deb` asset from
[GitHub Releases](https://github.com/mitos-editor/mitos/releases/latest), then
install it from the download directory:

```sh
sudo apt install ./mitos_0.2.0-1_amd64.deb
```

Use the downloaded package's filename if it differs. The package includes the
runtime, shell completions, and desktop entry. ARM64 users can use the release
archive or the installer. If your system's glibc is too old, see
[building the Debian package](./building-from-source.md#building-the-debian-package).

## Package managers

For package-manager availability, check the Mitos package's source and version.
The release `.deb` is described above; the hosted installers and release
archives are the installation methods maintained in this repository.

## Nix

Install the default flake package from `main`:

```sh
nix profile install github:mitos-editor/mitos/main
```

Nix must have the `nix-command` and `flakes` experimental features enabled.
The package includes the runtime and compiled grammars.

Once the project's public Cachix cache is enabled, configure it before
installing to download prebuilt packages for x86_64 and ARM64 Linux and macOS.
Replace `CACHE_NAME` with the cache name configured by the maintainers:

```sh
nix run nixpkgs#cachix -- use CACHE_NAME
```

On NixOS, follow the command's instructions to add the cache URL and public
signing key to your system configuration, then rebuild your system. A package
is available from the cache after CI has finished building that revision.
Older revisions, overridden packages, and other systems may build from source.

## Configuration after upgrading

Mitos loads known legacy settings without rewriting your configuration. Use
`:config-migrate` or `:config-migrate-workspace` to update a file after confirmation,
with a backup. Generated and read-only files can be migrated to stdout instead.
See [configuration migration](./configuration-migration.md) for details.
`languages.toml` is left unchanged.

## Verify the installation

```sh
ms --version
ms --health
```

If the runtime is missing, keep it beside the executable or set `MITOS_RUNTIME`
to its full path. See [runtime configuration](./building-from-source.md#configuring-mitoss-runtime-files)
for the complete search order. Older runtime files in your user configuration
can override those bundled with a release.
If you previously installed runtime assets there, see
[migrating an existing config runtime](./building-from-source.md#migrating-an-existing-config-runtime).

Language servers are installed separately. See [language-server setup](./lsp.md)
to enable completion, diagnostics, and other language features.
