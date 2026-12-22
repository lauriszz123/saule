---
title: Installation
description: Install the Saule toolchain with one command, or build it from source.
sidebar:
  order: 2
---

:::tip[Just want to try the language?]
The [playground](/saule/play/) runs Saule in the browser with nothing to
install.
:::

## One command

**macOS and Linux**

```sh
curl -fsSL https://lauriszz123.github.io/saule/install.sh | sh
```

**Windows**

```powershell
irm https://lauriszz123.github.io/saule/install.ps1 | iex
```

Then open a new terminal:

```sh
saule --version
```

The installer picks the right build for the machine, verifies it against the
release's `SHA256SUMS`, installs both binaries into `~/.saule/bin`
(`%USERPROFILE%\.saule\bin` on Windows), and puts that directory on the
`PATH`. `saule upgrade`, or running it again, upgrades in place.

## Two channels

That command installs the **stable** channel, which is the one to want unless
there is a reason otherwise.

| Channel | What it installs |
|---|---|
| `stable` | The newest release that has been blessed as stable. Moves only when somebody decides it should. **The default.** |
| `latest` | The newest release of any kind — whatever the last push to `main` built. New features arrive here first, and so do new bugs. |

Both channels carry the same kind of version number: `26.7` is `26.7` on
either one. Stability is a property of the *release*, not of the version, so
there is no `-stable` suffix to parse and `min_saule_version` keeps working
unchanged.

To take the `latest` channel:

**macOS and Linux**

```sh
curl -fsSL https://lauriszz123.github.io/saule/install.sh | SAULE_CHANNEL=latest sh
```

**Windows**

```powershell
$env:SAULE_CHANNEL='latest'; irm https://lauriszz123.github.io/saule/install.ps1 | iex
```

The choice is remembered in `~/.saule/channel`, so **re-running the installer
upgrades within the chosen channel** rather than quietly moving to
the other one. To switch, set `SAULE_CHANNEL` again, or run
`saule upgrade --channel latest` (or `stable`). To see which one is
in use, read that file — and `saule --version` reports the version either way.

:::caution[Reporting a bug]
Say which channel is in use. "The latest" means two different builds
depending on the answer, and that is usually the first thing worth knowing.
:::

### Reading it first

Piping a script into a shell is worth being suspicious of. Both scripts are
short and are served from this site over HTTPS; read either before running it:

```sh
curl -fsSL https://lauriszz123.github.io/saule/install.sh | less
```

### Options

Both installers are configured by environment variables. On macOS and
Linux they go on `sh`, after the pipe: the installer is the `sh`, and a
variable written before `curl` is given to `curl` alone, so the installer
never sees it and quietly installs the default.

| Variable | Effect |
|---|---|
| `SAULE_CHANNEL` | `stable` (the default) or `latest` — see [Two channels](#two-channels) |
| `SAULE_VERSION` | Install one exact version, e.g. `26.7`. Overrides `SAULE_CHANNEL`, and does **not** change the remembered channel |
| `SAULE_HOME` | Install root. Used **verbatim** — it *is* the directory, not a parent to append `.saule` to. Defaults to `~/.saule` |
| `SAULE_NO_MODIFY_PATH=1` | Install the binaries but leave the shell profile and `PATH` alone |
| `SAULE_RESOLVE_ONLY=1` | Print the version that would be installed and stop, downloading nothing. `saule upgrade` uses it |

```sh
curl -fsSL https://lauriszz123.github.io/saule/install.sh | SAULE_VERSION=26.7 sh
```

### What gets installed

| Binary | Purpose |
|---|---|
| `saule` | The compiler and runtime, plus `check`, `test`, `fmt`, `init` and the package commands |
| `saule-lsp` | The language server, used by every editor plugin |

Both, always. The editor plugins find the language server on `PATH` or in
`~/.saule/bin`. Without `saule-lsp` installed there is syntax highlighting and
indentation (which are client-side) but no formatting, hover, or diagnostics.

## Installing by hand

Every release publishes a signed-checksum archive per platform on the
[releases page](https://github.com/lauriszz123/saule/releases).

```sh
# Verify before unpacking — SHA256SUMS covers every archive in the release.
shasum -a 256 -c SHA256SUMS --ignore-missing

tar xzf saule-<version>-<triple>.tar.gz
mkdir -p ~/.saule/bin
cp saule-<version>-<triple>/saule saule-<version>-<triple>/saule-lsp ~/.saule/bin/
export PATH="$HOME/.saule/bin:$PATH"
```

Supported triples:

| Platform | Triple |
|---|---|
| macOS, Apple Silicon | `aarch64-apple-darwin` |
| macOS, Intel | `x86_64-apple-darwin` |
| Linux x86-64, glibc | `x86_64-unknown-linux-gnu` |
| Linux x86-64, musl (Alpine, or an older glibc than the build's) | `x86_64-unknown-linux-musl` |
| Linux ARM64 | `aarch64-unknown-linux-gnu` |
| Windows x86-64 | `x86_64-pc-windows-msvc` |

:::caution[macOS quarantine]
If the archive was downloaded in a browser rather than with `curl`, macOS
flags it: `xattr -dr com.apple.quarantine ~/.saule/bin`. The one-line
installer is not affected, because `curl` does not set the flag.
:::

## Building from source

Saule is written in Rust and needs a toolchain on **edition 2024** — Rust 1.85
or newer.

```sh
git clone https://github.com/lauriszz123/saule.git
cd saule
cargo build --release -p saule-cli -p saule-lsp
```

That produces both binaries in `target/release/`. Copy them into
`~/.saule/bin`, or add `target/release` to the `PATH`.

:::caution[macOS GUI applications]
The plugins also look in `~/.saule/bin` directly, so an IDE started from the Dock
or Finder finds the toolchain even though it never read `~/.zshrc`.
:::

## Updating

To update, run:

```sh
saule upgrade
```

It runs the installer again on the same channel, and says so when there is
nothing newer. `saule upgrade --check` only reports, and `--version 26.35` goes
back to an earlier release. See [`saule upgrade`](/saule/reference/cli/#saule-upgrade).
Saule 26.35 and older have no `saule upgrade`: run the install command again.

## Uninstalling

```sh
saule uninstall
```

Or, without a working `saule`, the uninstaller served next to the installer:

```sh
curl -fsSL https://lauriszz123.github.io/saule/uninstall.sh | sh
```

```powershell
irm https://lauriszz123.github.io/saule/uninstall.ps1 | iex
```

It removes what the installer put in `~/.saule` (`SAULE_HOME`, honoured as the
installer honours it), the line the installer added to `~/.zshrc`, `~/.bashrc` and
`~/.profile`, and the fish snippet. On Windows it removes `.saule\bin` from the user
`Path`. Every profile keeps the rest of its text exactly, and a second run finds
nothing to remove.

Only what Saule wrote is removed. Anything else in `SAULE_HOME` stays, and so does
the folder then. A folder with no `saule` in its `bin` is not taken for a Saule
home, so a mistyped `SAULE_HOME` cannot empty another one.

Installed packages (`packages/` and `native_packages/`) go only when confirmed.
Without a terminal to ask on, they stay. To answer in advance:

| Run as | Remove packages too | Keep packages |
|---|---|---|
| `saule uninstall` | `--yes` | `--keep-packages` |
| `uninstall.sh` | `\| sh -s -- --yes`, or `SAULE_UNINSTALL_YES=1` | `--keep-packages`, or `SAULE_KEEP_PACKAGES=1` |
| `uninstall.ps1` | `$env:SAULE_UNINSTALL_YES='1'` | `$env:SAULE_KEEP_PACKAGES='1'` |

On Windows, close any running `saule` and any editor running `saule-lsp` first:
Windows cannot delete a program that is running.

Editor plugins are installed by each editor, and removed there: the Extensions
view in VS Code, Settings › Plugins in JetBrains IDEs, and the plugin manager's
list in Neovim.

## Editor support

Each editor plugin has its own repository —
[saule-vscode](https://github.com/lauriszz123/saule-vscode),
[saule-nvim](https://github.com/lauriszz123/saule-nvim) and
[saule-intellij](https://github.com/lauriszz123/saule-intellij). See
[Editor Support](/saule/reference/editors/) for per-editor setup.

## Next steps

Write something: **[A First Program](/saule/guides/first-program/)**.
