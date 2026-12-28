//! Shared, I/O-free data model used by every crate of the app.
//!
//! This is the contract between `ym-git` (produces these values), `ym-graph`
//! (lays them out) and `ym-app` (renders them). Change it deliberately: all
//! crates depend on it.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Full 40/64-char hex object id.
pub type Oid = String;

/// Abbreviate an object id for display.
pub fn short_oid(oid: &str, len: usize) -> &str {
    &oid[..oid.len().min(len)]
}

// ---------------------------------------------------------------------------
// Commits and references
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub id: Oid,
    /// Parent ids in git order (first parent first). May reference commits
    /// that are not part of the loaded set.
    pub parents: Vec<Oid>,
    pub author_name: String,
    pub author_email: String,
    /// Unix seconds.
    pub author_time: i64,
    pub committer_name: String,
    pub committer_email: String,
    /// Unix seconds.
    pub committer_time: i64,
    /// First line of the message.
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RefKind {
    LocalBranch,
    /// `remote` is the remote name (e.g. `origin`); `GitRef::name` is the
    /// short name including the remote prefix (e.g. `origin/main`).
    RemoteBranch {
        remote: String,
    },
    Tag {
        annotated: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitRef {
    /// Short name: `main`, `origin/main`, `v1.2.3`.
    pub name: String,
    /// Full ref name: `refs/heads/main`.
    pub full_name: String,
    pub kind: RefKind,
    /// Commit the ref points at (annotated tags are peeled to the commit).
    pub target: Oid,
    /// For local branches: tracking info, if an upstream is configured.
    pub upstream: Option<Upstream>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upstream {
    /// Short name of the upstream, e.g. `origin/main`.
    pub name: String,
    pub ahead: u32,
    pub behind: u32,
    /// The upstream ref is configured but no longer exists.
    pub gone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stash {
    /// `n` in `stash@{n}`.
    pub index: usize,
    pub id: Oid,
    /// The commit the stash was created on (first parent of the stash commit).
    pub base: Oid,
    /// Third parent holding untracked files, if any.
    pub untracked: Option<Oid>,
    pub message: String,
    pub author_name: String,
    pub author_email: String,
    pub time: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HeadState {
    Branch {
        name: String,
        target: Oid,
    },
    Detached {
        target: Oid,
    },
    /// Repository without commits yet.
    Unborn {
        name: String,
    },
}

impl HeadState {
    pub fn target(&self) -> Option<&str> {
        match self {
            HeadState::Branch { target, .. } | HeadState::Detached { target } => Some(target),
            HeadState::Unborn { .. } => None,
        }
    }
    pub fn branch_name(&self) -> Option<&str> {
        match self {
            HeadState::Branch { name, .. } | HeadState::Unborn { name } => Some(name),
            HeadState::Detached { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remote {
    pub name: String,
    pub fetch_url: Option<String>,
    pub push_url: Option<String>,
}

/// A multi-step operation the repository is in the middle of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepoOperation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Bisect,
}

// ---------------------------------------------------------------------------
// Working tree
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingTreeStatus {
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub conflicted: u32,
    pub files: Vec<StatusEntry>,
}

impl WorkingTreeStatus {
    /// Number of changed paths (what "Uncommitted Changes (N)" shows).
    pub fn changed_paths(&self) -> usize {
        self.files.len()
    }
    pub fn is_clean(&self) -> bool {
        self.files.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusEntry {
    pub path: String,
    pub old_path: Option<String>,
    /// Porcelain v1 `X` (index) and `Y` (worktree) codes, e.g. 'M', 'A', '?', ' '.
    pub index: char,
    pub worktree: char,
}

// ---------------------------------------------------------------------------
// Submodules
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmoduleInfo {
    pub name: String,
    /// Path relative to the parent repo root.
    pub path: String,
    /// Absolute path on disk.
    pub abs_path: PathBuf,
    pub url: Option<String>,
    /// Commit recorded in the parent's HEAD tree (gitlink).
    pub recorded: Option<Oid>,
    /// Commit currently checked out in the submodule (None if not initialised).
    pub checked_out: Option<Oid>,
    /// Branch checked out in the submodule (None when detached / not initialised).
    pub branch: Option<String>,
    pub initialized: bool,
    /// Submodule has uncommitted changes of its own.
    pub dirty: bool,
    /// `checked_out` differs from `recorded`.
    pub out_of_sync: bool,
}

// ---------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommitOrder {
    #[default]
    Date,
    AuthorDate,
    Topo,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BranchFilter {
    #[default]
    All,
    /// Short ref names (`main`, `origin/main`) or globs.
    Selected(Vec<String>),
}

/// Branch pattern filter (local and remote branches alike). Include mode:
/// only HEAD, the `always` branches and branches matching `rules` are
/// followed. Exclude mode: every branch but those matching `rules` (HEAD and
/// `always` branches still show).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefPatterns {
    /// Globs (`*` matches anything, `/` included; `?` one character).
    /// A rule starting with `!` excludes what it matches.
    pub rules: Vec<String>,
    /// Exact branch names shown whatever the rules say (pinned branches).
    pub always: Vec<String>,
    /// Hide what the rules match instead of showing only that. A `!rule`
    /// then makes an exception (shows what it matches).
    #[serde(default)]
    pub exclude: bool,
}

impl RefPatterns {
    /// Split `"alice/*, !alice/old-*, release/*"` into rules.
    pub fn parse_rules(text: &str) -> Vec<String> {
        text.split([',', '\n'])
            .map(str::trim)
            .filter(|r| !r.is_empty() && *r != "!")
            .map(str::to_string)
            .collect()
    }

    /// Whether the branch is shown. `branch` is the name without the remote
    /// (`dev` for both `dev` and `origin/dev`); `remote` the remote's name for
    /// a remote branch, so rules like `origin/alice/*` work too.
    pub fn matches(&self, branch: &str, remote: Option<&str>) -> bool {
        if self.always.iter().any(|a| a == branch) {
            return true;
        }
        let full = remote.map(|r| format!("{r}/{branch}"));
        let hit = |pat: &str| {
            glob_match(pat, branch) || full.as_deref().is_some_and(|f| glob_match(pat, f))
        };
        if self.exclude {
            let (mut hidden, mut excepted) = (false, false);
            for rule in &self.rules {
                match rule.strip_prefix('!') {
                    Some(neg) => excepted |= hit(neg.trim()),
                    None => hidden |= hit(rule),
                }
            }
            return !hidden || excepted;
        }
        let mut included = false;
        for rule in &self.rules {
            if let Some(neg) = rule.strip_prefix('!') {
                if hit(neg.trim()) {
                    return false;
                }
            } else if !included && hit(rule) {
                included = true;
            }
        }
        included
    }
}

/// Glob match: `*` any run of characters (including `/`), `?` one character,
/// everything else literal.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogOptions {
    pub max_count: usize,
    pub order: CommitOrder,
    pub first_parent_only: bool,
    pub branches: BranchFilter,
    /// When set, only branches these patterns allow are followed.
    #[serde(default)]
    pub patterns: Option<RefPatterns>,
    pub include_remotes: bool,
    /// Also show commits that are only reachable from tags.
    pub include_tags: bool,
    pub include_stashes: bool,
    pub include_uncommitted: bool,
    pub include_untracked: bool,
    /// Remotes whose branches are hidden.
    pub hidden_remotes: Vec<String>,
    /// Show `origin/HEAD`-style symbolic remote refs.
    pub show_remote_heads: bool,
}

impl Default for LogOptions {
    fn default() -> Self {
        Self {
            max_count: 300,
            order: CommitOrder::Date,
            first_parent_only: false,
            branches: BranchFilter::All,
            patterns: None,
            include_remotes: true,
            include_tags: true,
            include_stashes: true,
            include_uncommitted: true,
            include_untracked: true,
            hidden_remotes: Vec::new(),
            show_remote_heads: false,
        }
    }
}

/// Everything the graph view needs for one repository, loaded in one go.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSnapshot {
    pub root: PathBuf,
    pub head: HeadState,
    pub refs: Vec<GitRef>,
    pub stashes: Vec<Stash>,
    pub remotes: Vec<Remote>,
    /// Commits in display order (newest first, per `LogOptions::order`).
    pub commits: Vec<Commit>,
    /// More commits exist beyond `max_count`.
    pub more_available: bool,
    /// `None` when uncommitted changes are disabled or HEAD is unborn.
    pub status: Option<WorkingTreeStatus>,
    pub submodules: Vec<SubmoduleInfo>,
    /// Loaded commits that move a submodule pointer: commit id -> submodule paths.
    pub submodule_updates: std::collections::BTreeMap<Oid, Vec<String>>,
    pub operation: Option<RepoOperation>,
}

// ---------------------------------------------------------------------------
// Details and diffs
// ---------------------------------------------------------------------------

/// What a details panel / diff compares.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiffTarget {
    /// A commit against its first parent (root commits against the empty tree).
    Commit(Oid),
    /// `from..to` (from = older).
    Range { from: Oid, to: Oid },
    /// Working tree (incl. index, incl. untracked) against HEAD.
    Uncommitted,
    /// A commit against the working tree.
    CommitToWorkingTree(Oid),
    /// A stash against its base, plus its untracked files.
    Stash {
        id: Oid,
        base: Oid,
        untracked: Option<Oid>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Untracked,
    Conflicted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    /// `None` when unknown or binary.
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
    pub binary: bool,
    /// The path is a submodule (gitlink) whose pointer changed.
    pub submodule: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitDetails {
    pub target: DiffTarget,
    /// `None` for `Uncommitted` / ranges.
    pub commit: Option<Commit>,
    /// Full commit message (subject + body).
    pub message: String,
    /// Branches/tags containing the commit are resolved lazily by the UI; not here.
    pub files: Vec<FileChange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
    /// "\ No newline at end of file"
    NoNewline,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    /// The `@@ -a,b +c,d @@ section` line.
    pub header: String,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
}

// ---------------------------------------------------------------------------
// Fetch progress
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FetchProgress {
    /// Remote currently being fetched.
    pub remote: String,
    /// e.g. "Receiving objects".
    pub phase: String,
    /// 0.0..=1.0 within the phase, if git reported a percentage.
    pub fraction: Option<f32>,
}

#[cfg(test)]
mod pattern_tests {
    use super::*;

    #[test]
    fn glob() {
        assert!(glob_match("alice/*", "alice/a"));
        assert!(glob_match("alice/*", "alice/a/b"));
        assert!(!glob_match("alice/*", "bob/a"));
        assert!(glob_match("*fix*", "alice/fix-login"));
        assert!(glob_match("release-?", "release-1"));
        assert!(!glob_match("release-?", "release-10"));
        assert!(glob_match("dev", "dev"));
        assert!(!glob_match("dev", "develop"));
        assert!(glob_match("*", ""));
    }

    #[test]
    fn rules() {
        assert_eq!(
            RefPatterns::parse_rules(" alice/* ,, !alice/old-*,release/*, "),
            vec!["alice/*", "!alice/old-*", "release/*"]
        );
        let p = RefPatterns {
            rules: RefPatterns::parse_rules("alice/*, !alice/old-*, origin/bob/x"),
            always: vec!["dev".into(), "master".into()],
            exclude: false,
        };
        assert!(p.matches("dev", None));
        assert!(p.matches("dev", Some("origin")));
        assert!(!p.matches("develop", None));
        assert!(p.matches("alice/new", Some("origin")));
        assert!(!p.matches("alice/old-thing", None));
        assert!(!p.matches("bob/x", None), "remote-qualified rule");
        assert!(p.matches("bob/x", Some("origin")));
        assert!(!p.matches("bob/y", Some("origin")));
        // Only exclusions: nothing but the pinned ones.
        let only_neg = RefPatterns {
            rules: vec!["!x".into()],
            always: vec!["dev".into()],
            exclude: false,
        };
        // Exclude mode: hide matches, `!` makes exceptions, pinned stay.
        let hide = RefPatterns {
            rules: RefPatterns::parse_rules("bob/*, renovate/*, !bob/keep"),
            always: vec!["dev".into()],
            exclude: true,
        };
        assert!(hide.matches("alice/x", None));
        assert!(!hide.matches("bob/x", None));
        assert!(!hide.matches("bob/x", Some("origin")));
        assert!(hide.matches("bob/keep", Some("origin")));
        assert!(!hide.matches("renovate/deps", None));
        assert!(hide.matches("dev", None));
        assert!(only_neg.matches("dev", None));
        assert!(!only_neg.matches("y", None));
    }
}
