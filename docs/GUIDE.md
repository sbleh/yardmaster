# Yardmaster guide

How the branch board, the graph and the filters work in detail, and every
default shortcut. All shortcuts can be changed in Settings → Keyboard.

## Shortcuts

All shortcuts are listed (and editable) in Settings → Keyboard and in the command palette. Highlights:

| Shortcut | Action |
|---|---|
| Cmd/Ctrl+1…9 | Switch repository |
| Cmd/Ctrl+Shift+P | Command palette |
| Cmd/Ctrl+F, Enter / Shift+Enter | Find, next / previous |
| ↑ ↓ / j k, Enter, Esc | Move selection, open / close details |
| Cmd/Ctrl+↓ / ↑ | Go to parent / child commit |
| Cmd/Ctrl+R | Refresh |
| Cmd/Ctrl+Shift+F | Fetch |
| Cmd/Ctrl+Shift+L | Pull |
| Cmd/Ctrl+Alt+Shift+L (⌘⌥⇧L) | Pull incl. submodules (every submodule on a branch with an upstream) |
| ⌃⌥⇧⌘L (macOS) / Ctrl+Alt+Shift+A | Pull all repositories, each incl. submodules (also the ↓ button next to *Fetch all* in the sidebar) |
| c | Checkout selected (dialog: Alt+S also in submodules, Alt+R also in other repositories, Alt+T create tracking branches, Alt+D fall back to the default branch) |
| Shift+C or Cmd/Ctrl+Alt+O (⌘⌥O) | Checkout selected incl. submodules |
| Alt+C or Cmd/Ctrl+Alt+Shift+O (⌥C / ⌘⌥⇧O) | Checkout selected in all repositories (+ their submodules) |
| Cmd/Ctrl+Alt+D (⌘⌥D) | Check out default branches (repository + submodules) |
| Cmd/Ctrl+Alt+Shift+D (⌘⌥⇧D) | Check out default branches in all repositories |
| Cmd/Ctrl+Alt+B (⌘⌥B) | Branch pattern filter on / off |
| Cmd/Ctrl+Alt+Shift+B (⌘⌥⇧B) | Edit branch patterns (Enter applies and turns the filter on) |
| Cmd/Ctrl+Alt+X (⌘⌥X) | Branch patterns: switch between Only and Hide |
| Cmd/Ctrl+Shift+V | Switch between graph and branch board |
| Cmd/Ctrl+B | Toggle sidebar |
| Cmd/Ctrl+Alt+U | Check for updates |
| Cmd/Ctrl+, | Settings |

## Branch order (pinned lanes)

Each repository has an order of its long-lived branches, production first (default: `main, master, production, nightly, staging, develop, dev`; names it doesn't have are skipped). They sit on fixed tracks at the left of the graph, form the top row of the board, and "Merge into …" follows them.

* A name uses the local branch or `origin/<name>` (or the first remote's, without `origin`), whichever tip is newer, so a stale local `master` doesn't push an up-to-date `origin/master` out of its lane. Branches a repository doesn't have (or whose tip isn't loaded) get no lane, so there are no empty gaps.
* Each pinned lane follows its branch's first-parent chain from the tip down. A commit already claimed by an earlier pin stays there, and the later branch's line curves into that lane where it forked (e.g. `dev` into `main`). The lanes are reserved on every row, so they keep their position while scrolling; above a tip the lane is empty. Pinned lane *n* always has colour *n*; other branches use the rest of the palette.
* When a lane's tip is scrolled out of view, a small label with the branch name shows at the top of the graph; hovering a pinned commit's dot shows the lane too.
* Edit it per repository in Settings → Repositories (select the repository; add, remove, drag or arrows to reorder, back to the default order, or none), for any repository or submodule via right-click in the sidebar → **Branch Order…**, or right-click a branch label in the graph → **Pin … to Lane** / **Unpin … from Lane**.

## Branch board (Graph ↔ Board)

The **Graph | Board** switch at the left of the toolbar (Cmd/Ctrl+Shift+V) swaps the commit graph for a board of where every branch stands. It is built for working through AI agents, where the individual commits matter less than the state of each branch:

* **Top strip:** the base branch (the repository's default branch, e.g. `dev`) and the pinned branches (`master`, `staging`, `nightly`, …), each with how far it is ahead of / behind the base.
* **Columns** for every other branch:
  * **Active:** commits within the stale limit, no PR open for review yet (drafts stay here).
  * **In review:** an open pull request.
  * **Stale:** no new commits for 14+ days (configurable), or the PR was closed.
  * **Merged:** nothing beyond the base, or the PR was merged; these are safe to delete.
* **Each card shows:**
  * the owner: the PR author, else the branch prefix (`alice/…`), else the last commit's author, since agents like Claude often write the commits;
  * when the branch last changed;
  * ↑ commits beyond / ↓ commits behind the base;
  * whether the branch exists only locally or only on the remote, and whether your local copy is in sync (unpushed, behind, diverged);
  * its pull request: state, checks and review.
* **Pull requests** come from GitHub through the [GitHub CLI](https://cli.github.com) with your own login (`gh auth login`). They reload after every fetch and every few minutes. Without `gh` the board still works and only lacks PR data.
* **Merge into …** on the top row (Shift+M) follows the pinned order, e.g. `dev` → **Merge into staging** → `nightly` → `master`. It checks out the target (as a tracking branch if needed), fast-forwards it, merges `origin/<source>`, pushes and returns to your branch; each step can be turned off in the dialog, and a conflict stops it with the usual conflict dialog.
* **Delete** (🗑 / d / Delete key): the local branch, the remote branch and / or the same branch in every submodule that has it. Remote deletion and force are preselected only for merged branches; the checked-out branch is skipped. Not offered for the top row (base and pinned branches).
* **Actions are deliberately few:** **Check out** (Enter / c; creates a tracking branch for remote-only branches and fast-forwards a local copy that is behind), with submodules (Shift+Enter / Shift+C), **open PR** (o), **show in graph** (g), **only mine** (m), **reload PRs** (p). Arrow keys or h j k l move between cards. Fetching, pulling and the pattern filter work as in the graph.
* Settings → Branch Board: stale limit, Merged column, only mine, PRs on/off.

## Branch pattern filter

The **Patterns** switch and field in the toolbar limit the graph to the branches you care about, per repository. **Only** shows just the matching branches; **Hide** shows everything except them (Cmd/Ctrl+Alt+X switches):

* Comma-separated rules, `*` matches anything (including `/`), `?` one character, `!rule` makes an exception: with Only, `alice/*, !alice/old-*` leaves out the old ones; with Hide, `bob/*, renovate/*, !bob/keep` still shows `bob/keep`.
* Rules match local and remote branches alike (`alice/*` also shows `origin/alice/x`); `origin/bob/x` matches that remote branch only.
* The repository's pinned branches (its branch order) and the checked-out branch always show, in both modes. With Only and an empty field, only those do.
* Other branches' labels are hidden; tags and stashes stay. Switch it off to see everything again; the rules are kept.
