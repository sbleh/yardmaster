//! Git access for the app.
//!
//! * Reads (history, refs, status, details, diffs) — `Repo` methods.
//! * Writes — [`GitAction`] executed through the user's `git` binary so hooks,
//!   credentials and SSH behave exactly like the terminal.
//! * [`Repo::fetch`] streams progress.
//! * [`watcher::RepoWatcher`] reports debounced repository changes.
//! * [`multi`] runs pulls / checkouts across a repository's submodules and
//!   other repositories.
//!
//! All methods are blocking; the UI calls them on a background executor.
//! Every type here is `Send + Sync`.
//!
//! Implementation notes: everything goes through the `git` CLI (see
//! [`cmd`]), with NUL-separated machine formats. Independent commands of a
//! snapshot load run on parallel threads. A few things that do not need a
//! process at all (HEAD, in-progress operation markers) are read directly
//! from the git directory.

pub mod actions;
pub mod board;
mod cmd;
mod details;
mod fetch;
pub mod github;
pub mod multi;
mod parse;
mod snapshot;
mod submodules;
pub mod watcher;

pub use actions::{ActionOutput, GitAction, MergeOptions, PushOptions, ResetMode};

use cmd::GitCommand;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use ym_core::*;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a git repository: {0}")]
    NotARepository(PathBuf),
    #[error("git executable not found")]
    GitNotFound,
    /// A git command failed. `stderr`/`stdout` are shown to the user verbatim.
    #[error("git {command} failed: {}", command_message(stdout, stderr))]
    Command {
        command: String,
        stdout: String,
        stderr: String,
        code: Option<i32>,
    },
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

/// The interesting part of a failed command's output: stderr, plus stdout
/// when it carries the explanation (e.g. merge conflicts are on stdout).
fn command_message(stdout: &str, stderr: &str) -> String {
    let (out, err) = (stdout.trim(), stderr.trim());
    match (out.is_empty(), err.is_empty()) {
        (true, _) => err.to_string(),
        (false, true) => out.to_string(),
        (false, false) => format!("{err}\n{out}"),
    }
}

impl Error {
    /// The command failed because of merge conflicts (merge, pull, cherry-pick,
    /// revert, stash apply/pop). The repository is left in the conflicted
    /// state; see [`RepoSnapshot::operation`] and [`GitAction::MergeAbort`].
    pub fn is_conflict(&self) -> bool {
        match self {
            Error::Command { stdout, stderr, .. } => {
                stdout.contains("CONFLICT")
                    || stderr.contains("CONFLICT")
                    || stdout.contains("fix conflicts")
                    || stderr.contains("fix conflicts")
            }
            _ => false,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// A handle to one repository on disk. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Repo {
    root: PathBuf,
    /// Per-worktree git directory (`.git`, or `.git/worktrees/x`, or
    /// `.git/modules/x` for submodules).
    git_dir: PathBuf,
    /// Shared git directory (refs, objects, config).
    common_dir: PathBuf,
    /// Lazily computed id of the empty tree (differs between SHA-1/SHA-256).
    empty_tree: Arc<OnceLock<String>>,
}

impl Repo {
    /// Open the repository containing `path` (resolves to the top level of the work tree).
    pub fn open(path: impl AsRef<Path>) -> Result<Repo> {
        let path = path.as_ref();
        let dir = if path.is_file() {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        if !dir.is_dir() {
            return Err(Error::NotARepository(path.to_path_buf()));
        }
        let out = GitCommand::new(dir)
            .read_only()
            .args([
                "rev-parse",
                "--show-toplevel",
                "--absolute-git-dir",
                "--git-common-dir",
            ])
            .output_raw()?;
        if !out.success {
            return Err(Error::NotARepository(path.to_path_buf()));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut it = cmd::lines(&text);
        let (Some(root), Some(git_dir), Some(common)) = (it.next(), it.next(), it.next()) else {
            // Bare repositories have no work tree to show.
            return Err(Error::NotARepository(path.to_path_buf()));
        };
        let root = PathBuf::from(root);
        let git_dir = PathBuf::from(git_dir);
        let common = PathBuf::from(common);
        let common_dir = if common.is_absolute() {
            common
        } else {
            dir.join(common)
        };
        Ok(Repo {
            root,
            git_dir,
            common_dir,
            empty_tree: Arc::default(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The per-worktree git directory (usually `<root>/.git`).
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The git directory shared by all worktrees (refs, objects, config).
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    pub(crate) fn git(&self) -> GitCommand {
        GitCommand::new(&self.root)
    }

    /// Read-only git command (no optional locks).
    pub(crate) fn git_ro(&self) -> GitCommand {
        GitCommand::new(&self.root).read_only()
    }

    /// Load everything the graph needs (head, refs, stashes, remotes, commits,
    /// status, submodules, in-progress operation) in one go.
    /// Every branch against `base` (see [`board::load`]).
    pub fn load_board(&self, base: &str) -> Result<board::BoardData> {
        board::load(self, base)
    }

    pub fn load_snapshot(&self, opts: &LogOptions) -> Result<RepoSnapshot> {
        snapshot::load(self, opts)
    }

    /// Cheap check used for loading indicators: just the working tree status.
    pub fn status(&self, include_untracked: bool) -> Result<WorkingTreeStatus> {
        let untracked = if include_untracked {
            "--untracked-files=all"
        } else {
            "--untracked-files=no"
        };
        let out = self
            .git_ro()
            .args(["status", "--porcelain=v1", "-z", untracked])
            .output()?;
        Ok(parse::parse_status(&out))
    }

    pub fn submodules(&self) -> Result<Vec<SubmoduleInfo>> {
        submodules::load(self)
    }

    /// Current HEAD, read directly from the git directory (no process).
    pub fn head(&self) -> Result<HeadState> {
        snapshot::read_head(self)
    }

    /// The multi-step operation the repository is in the middle of, if any.
    pub fn operation(&self) -> Option<RepoOperation> {
        snapshot::read_operation(&self.git_dir)
    }

    /// Files changed by `target`, with line stats.
    pub fn details(&self, target: &DiffTarget) -> Result<CommitDetails> {
        details::details(self, target)
    }

    /// Unified diff of one file of `target`.
    pub fn file_diff(
        &self,
        target: &DiffTarget,
        path: &str,
        context_lines: u32,
    ) -> Result<FileDiff> {
        details::file_diff(self, target, path, context_lines)
    }

    /// Contents of `path` at `rev` (`None` rev = working tree).
    pub fn file_contents(&self, rev: Option<&str>, path: &str) -> Result<Vec<u8>> {
        match rev {
            Some(rev) => self
                .git_ro()
                .args(["cat-file", "blob", &format!("{rev}:{path}")])
                .output(),
            None => Ok(std::fs::read(self.root.join(path))?),
        }
    }

    /// Fetch one remote (or all when `remote` is None) with `--prune` if asked.
    /// `on_progress` is called from the calling thread as git reports progress.
    pub fn fetch(
        &self,
        remote: Option<&str>,
        prune: bool,
        prune_tags: bool,
        on_progress: &mut dyn FnMut(FetchProgress),
    ) -> Result<()> {
        fetch::fetch(self, remote, prune, prune_tags, on_progress)
    }

    /// Run a write action through the git CLI.
    pub fn run(&self, action: &GitAction) -> Result<ActionOutput> {
        actions::run(self, action)
    }

    /// Number of commits reachable from `to` but not from `from`
    /// (`git rev-list --count from..to`).
    pub fn count_commits(&self, from: &str, to: &str) -> Result<usize> {
        let out = self
            .git_ro()
            .args(["rev-list", "--count", &format!("{from}..{to}"), "--"])
            .output_string()?;
        out.trim()
            .parse()
            .map_err(|_| Error::Other(format!("unexpected rev-list output: {out}")))
    }

    /// Whether `ancestor` is an ancestor of (or equal to) `descendant`.
    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool> {
        let out = self
            .git_ro()
            .args(["merge-base", "--is-ancestor", ancestor, descendant])
            .output_raw()?;
        Ok(out.success)
    }

    /// Upstream of local `branch` as (remote, branch on the remote); `None`
    /// when unset or gone.
    pub fn upstream_of(&self, branch: &str) -> Result<Option<(String, String)>> {
        multi::upstream_of(self, branch)
    }

    /// The repository's default branch: `override_` (a user setting) →
    /// for submodules the `branch` in the parent's `.gitmodules` →
    /// `origin/HEAD` (or another remote's HEAD) → the first existing of
    /// main / master / dev / develop. Cheap: file reads plus at most two
    /// git calls.
    pub fn default_branch(&self, override_: Option<&str>) -> Option<multi::DefaultBranch> {
        if override_.is_some_and(|o| !o.trim().is_empty()) {
            return multi::resolve_default(self, None, override_);
        }
        let sub = multi::superproject_gitmodules_branch(self);
        multi::resolve_default(self, sub.as_deref(), None)
    }

    /// Paths with unresolved merge conflicts.
    pub fn conflicted_paths(&self) -> Result<Vec<String>> {
        Ok(self
            .status(false)?
            .files
            .into_iter()
            .filter(|e| parse::is_conflict(e.index, e.worktree))
            .map(|e| e.path)
            .collect())
    }

    /// Id of the empty tree object for this repository's hash algorithm.
    pub(crate) fn empty_tree(&self) -> Result<String> {
        if let Some(t) = self.empty_tree.get() {
            return Ok(t.clone());
        }
        let id = self
            .git_ro()
            .args(["hash-object", "-t", "tree", "--stdin"])
            .stdin(Vec::new())
            .output_string()?
            .trim()
            .to_string();
        let _ = self.empty_tree.set(id.clone());
        Ok(id)
    }

    /// Whether the user configured `core.sshCommand` (then we must not
    /// override it with our non-interactive default).
    pub(crate) fn has_ssh_command(&self) -> bool {
        self.git_ro()
            .args(["config", "--get", "core.sshCommand"])
            .output()
            .map(|o| !o.is_empty())
            .unwrap_or(false)
    }

    /// A git command that may talk to a remote (fetch/pull/push).
    pub(crate) fn git_network(&self) -> GitCommand {
        self.git().network(self.has_ssh_command())
    }
}
