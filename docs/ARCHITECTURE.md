# Yardmaster — architecture

A standalone, keyboard-first desktop app (Rust + GPUI) for managing code
repositories in the age of AI agents: a branch board of where every branch
stands, the full commit graph, and the git actions to move work along.

## Product decisions

| Topic | Decision |
|---|---|
| UI | GPUI via `gpui-kit` 0.12 (gpui-pre 0.3.15 + gpui-component). Toolchain pinned to Rust 1.100.1. |
| Git | Reads via git CLI / gix where it pays off; **all writes via the user's `git` binary** (hooks, credentials, SSH behave like the terminal). |
| Platforms | macOS, Linux, Windows. `secondary-` modifier = Cmd on macOS, Ctrl elsewhere. |
| Scope v1 | Viewer + common actions: checkout, create/delete/rename branch, **merge** (no-ff / squash / no-commit), fetch / pull / push, tags, stash, plus small extras (cherry-pick, revert, reset). |
| Repos | Added manually (folder picker / drag-and-drop), reorderable, persisted. `secondary-1..9` switch. |
| Submodules | Sidebar tree under each repo (checked-out commit/branch, dirty, out-of-sync), badge in the parent graph on commits that move a submodule pointer; click to jump to the submodule. |
| Diffs | Built-in diff viewer (unified + side-by-side, syntax highlighting). |
| Fetch | Auto-fetch every N minutes (configurable) for all open repos + manual; per-repo spinner, progress and last-fetched time. |
| Config | Everything configurable in settings, including every keybinding. |

## Crates

```
crates/
  ym-core   Data model only (serde types). The contract between all crates.
  ym-git    Repo access: load_snapshot, details, file_diff, fetch(progress), run(GitAction), RepoWatcher.
  ym-graph  Pure lane layout + edge geometry. No I/O, heavily unit tested.
  ym-app    GPUI binary `yardmaster`.
```

### ym-app modules and owners

| Module | Owner (work stream) | Purpose |
|---|---|---|
| `main.rs`, `actions.rs` | integration | App start, the list of all commands. New actions are appended. |
| `repo_model.rs` | shell (core API is fixed) | Per-repo entity: snapshot loading with generation ids, fetch with progress, run_action, details/diff tasks. Shell adds watcher + auto-fetch. |
| `settings/mod.rs`, `settings/keymap.rs` | shell | Persisted JSON settings (`<config>/yardmaster/settings.json`): global preferences (appearance, fetch, graph, board, keybindings) and `repos` — per repository / submodule path: default branch, branch order, branch filter (`RepoSettings`). Keymap defaults + overrides. |
| `settings/graph.rs` | graph | Graph/table/diff settings. |
| `theme.rs` | shell | Colours / fonts on top of gpui-component's theme. |
| `workspace/` | shell | Title bar, toolbar, sidebar (repos + submodules), repo switching, settings page, command palette, status bar, notifications. |
| `graph_view/` | graph | Virtualised commit table, graph painting, ref badges, selection + keyboard nav, find. |
| `details/` | graph | Commit details panel, file tree, diff viewer. |
| `git_actions/` (phase 2) | actions | Context menus, dialogs (merge, branch, tag, push…), action progress/error UI. |
| `board_view/` (v2) | board | Branch board: `classify.rs` (pure column/owner/filter rules, unit tested), `card.rs` (cards), `mod.rs` (loading, keyboard, actions). Data from `ym_git::board` (refs + ahead/behind vs the base in one `for-each-ref`, per-ref `rev-list` before git 2.41) and `ym_git::github` (`gh api` REST: PRs, check runs + statuses, reviews). |

Rules for parallel work: only edit files your stream owns. If you need a change
in a shared file (`ym-core`, `repo_model.rs` public API, `actions.rs`), keep it
additive and mention it in your final report.

## Data flow

```
Workspace ──owns──▶ RepoModel (Entity) ──background──▶ ym_git::Repo
    │                    │  emits RepoEvent::{SnapshotChanged, LoadStateChanged, FetchStateChanged, ActionStateChanged}
    └──owns──▶ GraphView ┘  observes model, builds display rows (commits + stash rows + uncommitted row),
                            runs ym_graph::layout, paints visible rows only.
```

* Loads never block the UI; the previous snapshot stays visible while reloading.
* Stale load results are dropped (generation counter).
* After any action: refresh. Watcher events (debounced 750 ms, muted during
  our own actions) → refresh.

## Design direction

Dark-first modern desktop look (light theme too): dense but calm, like the
reference screenshot but cleaner. Rounded ref "pills" tinted with the lane
colour, the HEAD branch emphasised, muted merge commits, monospace hashes,
subtle row hover/selection, skeleton/spinner states for every async load.
Every command reachable from the keyboard and the command palette, and shown
with its shortcut in menus and tooltips.

## Dev loop

```bash
cargo build -p ym-app && scripts/screenshot.sh /tmp/shot.png 8 path/to/settings.json
cargo test -p ym-git -p ym-graph
```

`scripts/screenshot.sh` runs the app under Xvfb with Mesa's lavapipe Vulkan
driver in an isolated config dir and captures the window.
