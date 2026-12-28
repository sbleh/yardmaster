# Contributing to Yardmaster

Thanks for helping! Bug reports, ideas and pull requests are all welcome.

## Reporting bugs and ideas

- Search the existing issues first.
- For bugs, include your OS, the Yardmaster version (or commit), your `git --version`,
  what you did, what you expected and what happened. A screenshot helps.
- Security problems: please don't open a public issue — see [SECURITY.md](SECURITY.md).

## Development setup

1. Install the prerequisites listed in the [README](README.md#build-from-source)
   (Rust via rustup, git, and the platform libraries). The toolchain version is
   pinned in `rust-toolchain.toml` and installs automatically.
2. Build and run:

   ```bash
   cargo run
   ```

3. Sample repositories to play with (remote, submodules, stash, branches):

   ```bash
   scripts/make-fixtures.sh       # /tmp/ym-fixtures + settings.json
   scripts/make-demo.sh           # /tmp/ym-demo: the repository used for the README screenshots
   ```

## Project layout

| Crate | What it does |
|---|---|
| `crates/ym-core` | Data model shared by all crates (no I/O). |
| `crates/ym-git` | Everything that talks to git: snapshots, actions, fetch, watcher, branch board data, GitHub pull requests via `gh`. |
| `crates/ym-graph` | Lane layout and edge geometry of the commit graph (pure, heavily tested). |
| `crates/ym-app` | The GPUI desktop app: workspace, branch board, graph view, dialogs, settings. |

The website and its docs page are the plain HTML in `site/`; preview them with
`python3 -m http.server -d site`. Pushing to `master` publishes them.

More in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

Releases are described in [RELEASING.md](RELEASING.md).

## Before you open a pull request

```bash
cargo fmt --all
cargo clippy --all-targets
cargo test
```

CI runs the same on Linux and macOS.

- Keep changes focused; one topic per pull request.
- Add or update tests: git behaviour in `crates/ym-git/tests`, layout in
  `crates/ym-graph/tests`, pure UI logic (like the board's column rules) as unit
  tests next to the code.
- Every user-facing command needs a default shortcut in
  `crates/ym-app/src/settings/keymap.rs` (all commands are rebindable).
- UI changes: include a before/after screenshot. On Linux you can take one
  headlessly with `scripts/screenshot.sh` (Xvfb + Mesa).
- Git writes always go through the user's `git` binary, so hooks, credentials
  and SSH configuration behave exactly like in the terminal.

## License

By contributing you agree that your contributions are licensed under the
[MIT License](LICENSE).
