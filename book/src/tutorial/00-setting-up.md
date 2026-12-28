# Setting up

You’ll install Plenty in two steps with the manager.

- Install `plenty-manager`, the tool that downloads and updates the Plenty compiler.
- Use `plenty-manager` to download and install the stable Plenty compiler.

## Install with plenty-manager

**Linux x86_64 (glibc 2.28 or later) and Apple Silicon macOS** use the same shell installer.

```sh
curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL \
  https://github.com/plentylang/plenty-manager/releases/latest/download/install.sh \
  | sh
```

On **Windows x64**, download and run [plenty-manager-init.exe](https://github.com/plentylang/plenty-manager/releases/latest/download/plenty-manager-init.exe).

Put the directory printed by setup first on `PATH`. In Bash or Zsh, run the
following line with that directory and add it to `~/.bashrc` or `~/.zshrc`.

```sh
export PATH="/path/printed/by/setup:$PATH"
```

In Fish, use `fish_add_path --prepend --move "/path/printed/by/setup"`.
On Windows, add the printed directory to **Path** in your user environment
variables and open a new terminal.

With the updated `PATH`, install the stable compiler and check its version.

```sh
plenty-manager update
plenty --version
```

The version output names your compiler version and target. Run
`plenty-manager update` again when you want to update the compiler.

Try `plenty help ownership` for a runnable example of borrowing a slice or
`plenty help std.text.join` for a standard library signature. Both work
[offline](../design/toolchain/01-building/commands.md#offline-help).

To compile [your first program](01-first-program/index.md), install the native
linker for your system. For Linux packages, see the
[installation requirements](../design/toolchain/01-building/installing.md#requirements).
On macOS, install the Xcode Command Line Tools with `xcode-select --install`.
On Windows, install the Visual Studio Build Tools with **Desktop development
with C++** and the Windows SDK, then use an x64 Developer Command Prompt.

Once setup is complete, continue to [Your first program](01-first-program/index.md).

## Optional editor and coding agent setup

Follow the [Neovim setup guide](../design/toolchain/01-building/neovim.md) to
connect your editor to the Plenty language server. Hover over a variable to see
its type, or enable [inlay hints](../design/toolchain/01-building/neovim.md#inferred-type-hints)
to display inferred types such as `: i64` alongside your code.

If you use a coding agent, the `plenty` skill gives it language guidance and
reference examples. Run `plenty --version` and choose the matching skill release.
See the [skill installation guide](https://github.com/plentylang/skills#install)
for the Claude Code plugin or project setup for Codex and other agents.

## Manual compiler installation

Only do this if the previous setup with `plenty-manager` doesn't work for you.

Use an archive on ARM64 Linux or to install manually on any supported system.
For a source checkout, [build locally](../development/workflow.md#build-a-complete-local-installation)
with `just build` and put `target/release/` on PATH. The build includes both
optional engines and their licenses and metadata.

### Check your system

Linux archives require glibc 2.28 or later, which most glibc-based distributions
already provide. Debian 10, for example, shipped glibc 2.28 in 2019.
Alpine and other musl systems are unsupported. Install your distribution’s
[linker packages](../design/toolchain/01-building/installing.md#requirements).
On macOS or Windows, follow the README in the
[experimental archive](../design/toolchain/01-building/installing.md#experimental-macos-and-windows-downloads).

### Download and extract Plenty

From the [release assets](https://github.com/plentylang/plenty/releases),
download `plenty-VERSION-x86_64-unknown-linux-gnu.tar.gz` and its matching
`.tar.gz.sha256` file to
`~/Downloads`. Replace `VERSION` throughout with the release version.
If `uname -m` prints `aarch64`, replace `x86_64` with `aarch64` throughout.

```sh
cd "$HOME/Downloads"
sha256sum -c plenty-VERSION-x86_64-unknown-linux-gnu.tar.gz.sha256
```

After the checksum reports `OK`, extract the archive.

```sh
mkdir -p "$HOME/.local/opt"
tar -xzf plenty-VERSION-x86_64-unknown-linux-gnu.tar.gz -C "$HOME/.local/opt"
```

### Add Plenty to your PATH

Keep the extracted directory. Its `bin/` contains `plenty` and `plentyc`.
In Bash or Zsh, run this line in your terminal, substituting your version and
architecture. Save the same line in your shell’s startup file.

```sh
export PATH="$HOME/.local/opt/plenty-VERSION-x86_64-unknown-linux-gnu/bin:$PATH"
```

#### Bash

Use `~/.bashrc`. For login shells, ensure your
[Bash startup file](https://www.gnu.org/software/bash/manual/html_node/Bash-Startup-Files.html) sources it.

#### Zsh

Use `~/.zshrc`, or `$ZDOTDIR/.zshrc` if you set
[`ZDOTDIR`](https://zsh.sourceforge.io/Doc/Release/Files.html).

#### Fish

After extraction, run this once with your version and architecture.
[`fish_add_path`](https://fishshell.com/docs/current/cmds/fish_add_path.html)
updates current and future sessions.

```fish
fish_add_path --universal --prepend --move "$HOME/.local/opt/plenty-VERSION-x86_64-unknown-linux-gnu/bin"
```

### Check the installation

```sh
command -v plenty
plenty --version
cc --version
```

The first command should point into the extracted archive. If it finds another
compiler or none at all, check that the correct `bin/` comes first on PATH.
The second command prints the version and target. If `cc` is missing, install
the [linker packages](../design/toolchain/01-building/installing.md#requirements).

Run [your first program](01-first-program/index.md) from any working directory.
To [switch releases](../design/toolchain/01-building/installing.md#upgrade-and-switch-versions),
point PATH at the new directory.
