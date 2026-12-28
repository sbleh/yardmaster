<p align="center">
  <img src="assets/icon/AppIcon.png" width="96" alt="Yardmaster icon">
</p>

<h1 align="center">Yardmaster</h1>

<p align="center">
  <b>Every branch, every agent, one board.</b><br>
  A fast, keyboard-first desktop app for managing git repositories in the age of AI agents.<br><br>
  <a href="https://getyardmaster.dev">Website</a> · <a href="https://getyardmaster.dev/docs/">Docs</a> · <a href="CONTRIBUTING.md">Contributing</a>
</p>

When agents write most of the commits, the interesting question is no longer
*what changed in this commit* but *where does every branch stand*: who owns it,
is it ahead of or behind `dev`, is its pull request green and approved, is it
stale, can it be deleted, and what goes from `dev` to `staging` next.
Yardmaster answers that at a glance for all your repositories and their
submodules, and keeps the full commit graph one keystroke away.

![Branch board](docs/screenshots/board.png)

## Features

- **Branch board.** Every branch as a card in *Active*, *In review*, *Stale*
  or *Merged*, with its owner, age, commits ahead of / behind the base branch,
  local vs. remote sync state, and its pull request with checks and review
  state. The long-lived branches (`main`, `staging`, `dev`, …) sit on top with
  **Merge into …** following your promotion order.
- **Commit graph.** Coloured lanes with fixed tracks for long-lived branches,
  ref badges, tags, stashes, uncommitted changes, commit details and a built-in
  diff viewer (unified / side by side, syntax highlighting).
- **Many repositories, with submodules.** Add repositories once, switch with
  <kbd>Cmd/Ctrl</kbd>+<kbd>1…9</kbd>. Submodules show what is checked out
  where. Pull, check out a branch or go back to the default branches across
  submodules and repositories in one go.
- **Git actions without the terminal.** Checkout, branches, merge (no-ff /
  squash / no-commit), pull / push, tags, stash, cherry-pick, revert, reset,
  delete branches locally, remotely and in submodules.
- **Keyboard first.** Every command has a shortcut and is rebindable; command
  palette with <kbd>Cmd/Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>.
- **Stays current.** Auto-fetch with progress, file watching, pull requests
  refreshed after every fetch.
- **Your git, your credentials.** Yardmaster runs your own `git` (and `gh` for
  pull requests), so hooks, credential helpers and SSH config behave exactly
  like in the terminal. No account, no telemetry; a daily check for new versions
  can be turned off.

| Commit graph | Per-repository settings |
|---|---|
| ![Commit graph](docs/screenshots/graph.png) | ![Settings](docs/screenshots/settings.png) |

## Install

**macOS**, with [Homebrew](https://brew.sh):

```bash
brew tap sbleh/yardmaster https://github.com/sbleh/yardmaster
brew install sbleh/yardmaster/yardmaster
```

Then run `yardmaster`. Update with `brew upgrade yardmaster`.

**Linux** (x86-64 and ARM; needs a Vulkan driver such as `mesa-vulkan-drivers`):

```bash
curl -L https://github.com/sbleh/yardmaster/releases/latest/download/yardmaster-linux-$(uname -m).tar.gz | tar xz
yardmaster-linux-$(uname -m)/install.sh
```

**Windows** (new, please report problems): download
[yardmaster-windows-x86_64.zip](https://github.com/sbleh/yardmaster/releases/latest/download/yardmaster-windows-x86_64.zip),
unpack it and start `yardmaster.exe`. It isn't signed yet, so SmartScreen may
ask: **More info** → **Run anyway**.

### Build from source

| OS | Install |
|---|---|
| **macOS** | Xcode Command Line Tools: `xcode-select --install` (full Xcode is *not* needed) |
| **Linux** | Debian/Ubuntu: `sudo apt install build-essential libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev libvulkan-dev libfontconfig-dev libfreetype-dev libssl-dev` plus a Vulkan driver (`mesa-vulkan-drivers` for Intel/AMD) |
| **Windows** | Visual Studio Build Tools with the "Desktop development with C++" workload |

Everywhere:

- **git** on your `PATH` (the app runs your git, so hooks, credentials and SSH config work exactly like in the terminal)
- **Rust** via [rustup](https://rustup.rs). The required toolchain (1.100.1) is pinned in `rust-toolchain.toml` and installs automatically on the first build.

Then:

```bash
git clone https://github.com/sbleh/yardmaster.git
cd yardmaster
cargo run --release
```

To install the `yardmaster` binary into `~/.cargo/bin`:

```bash
cargo install --path crates/ym-app
```

### macOS app bundle

```bash
scripts/macos/build-dmg.sh
```

builds `dist/Yardmaster.app` (universal) and `dist/Yardmaster-<version>.dmg`.
Without an Apple Developer ID the app is only ad-hoc signed: open it once with
right-click → **Open**. With `SIGN_IDENTITY` and `NOTARY_PROFILE` set, the
script signs and notarizes it (see the script header). Started from Finder,
the app picks up `PATH` from your login shell, so Homebrew's `git`, `gh` and
credential helpers are found.

### Pull requests on the board

Install the [GitHub CLI](https://cli.github.com) and sign in once with
`gh auth login`. Yardmaster uses it (with your login) to show pull requests,
checks and reviews of GitHub repositories. Everything else works without it.

## Getting started

1. **Add a repository:** the button on the welcome screen,
   <kbd>Cmd/Ctrl</kbd>+<kbd>O</kbd>, or drop a folder onto the window.
2. **Board or graph:** switch with the toolbar's **Board | Graph** or
   <kbd>Cmd/Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd>. On the board, arrow keys
   move between cards, <kbd>Enter</kbd> checks out, <kbd>o</kbd> opens the pull
   request, <kbd>g</kbd> shows the branch in the graph.
3. **Tune a repository:** Settings → Repositories sets its default branch,
   its branch order (production first, e.g. `main, staging, dev`) and its
   branch filter. Global preferences (appearance, fetching, graph, board,
   shortcuts) are in the other sections.

Settings are stored as JSON:

| OS | Path |
|---|---|
| macOS | `~/Library/Application Support/yardmaster/settings.json` |
| Linux | `~/.config/yardmaster/settings.json` |
| Windows | `%APPDATA%\yardmaster\settings.json` |

The [guide](docs/GUIDE.md) explains the board, the branch order, the branch
filter and lists every default shortcut.

## Contributing

Issues and pull requests are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md)
for the setup, the project layout and the checks CI runs. Please report
security problems privately as described in [SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE).

Built with [GPUI](https://www.gpui.rs/) and
[gpui-kit / gpui-component](https://github.com/longbridge/gpui-kit) (Apache-2.0);
icons from [Lucide](https://lucide.dev) (ISC).
