//! Operations across several repositories: a repository plus its
//! submodules (recursively), and other top-level repositories.
//!
//! * [`pull_with_submodules`] — pull the current branch of a repository and
//!   of every initialised submodule that is on a branch with an upstream.
//! * [`plan_checkout`] / [`run_steps`] — check out a branch of the same name
//!   in submodules and other repositories, where it exists.
//!
//! Everything is blocking; callers run it on a background thread. A failure
//! in one repository never stops the others: every repository gets a
//! [`StepResult`].

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::cmd::{GitCommand, lines, s, split_nul};
use crate::{GitAction, Repo, Result, parse};

/// A repository discovered for a multi-repo operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoTarget {
    pub path: PathBuf,
    /// Short label for progress and results: the repository's name for
    /// top-level repositories, `<root label>/<submodule path>` for
    /// submodules (just the submodule path under the main repository).
    pub label: String,
    /// 0 = a top-level repository, 1 = its submodule, 2 = nested, …
    pub depth: usize,
    /// Submodule that is declared but not checked out.
    pub uninitialized: bool,
    /// `submodule.<name>.branch` in the parent's `.gitmodules` (not `.`).
    pub gitmodules_branch: Option<String>,
}

/// What happens in one repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlannedAction {
    /// `git pull --no-edit <remote> <branch>` on the checked-out branch.
    Pull { remote: String, branch: String },
    /// `git checkout <name>` (local branch exists).
    Checkout { name: String },
    /// `git checkout -b <local> --track <remote_branch>`.
    CreateTracking {
        remote_branch: String,
        local: String,
    },
    /// `git branch -d|-D <name>`.
    DeleteLocal { name: String, force: bool },
    /// `git push <remote> --delete <name>`.
    DeleteRemote { remote: String, name: String },
    /// Nothing to do (e.g. "already on dev").
    Nothing { reason: String },
    /// Not applicable (e.g. "detached HEAD", "no branch dev").
    Skip { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedStep {
    pub path: PathBuf,
    pub label: String,
    pub depth: usize,
    pub action: PlannedAction,
    /// The branch acted on is this repository's default branch (rather
    /// than the requested name).
    pub via_default: bool,
}

impl PlannedStep {
    /// Whether the step runs git (not a skip / no-op).
    pub fn is_work(&self) -> bool {
        matches!(
            self.action,
            PlannedAction::Pull { .. }
                | PlannedAction::Checkout { .. }
                | PlannedAction::CreateTracking { .. }
                | PlannedAction::DeleteLocal { .. }
                | PlannedAction::DeleteRemote { .. }
        )
    }

    /// The git action this step runs, if any.
    pub fn git_action(&self) -> Option<GitAction> {
        match &self.action {
            PlannedAction::Pull { remote, branch } => Some(GitAction::Pull {
                remote: remote.clone(),
                branch: branch.clone(),
                no_fast_forward: false,
                squash: false,
            }),
            PlannedAction::Checkout { name } => {
                Some(GitAction::CheckoutBranch { name: name.clone() })
            }
            PlannedAction::CreateTracking {
                remote_branch,
                local,
            } => Some(GitAction::CheckoutRemoteBranch {
                remote_branch: remote_branch.clone(),
                local: local.clone(),
            }),
            PlannedAction::DeleteLocal { name, force } => Some(GitAction::DeleteBranch {
                name: name.clone(),
                force: *force,
            }),
            PlannedAction::DeleteRemote { remote, name } => Some(GitAction::DeleteRemoteBranch {
                remote: remote.clone(),
                name: name.clone(),
            }),
            PlannedAction::Nothing { .. } | PlannedAction::Skip { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepStatus {
    /// The git command succeeded; a short past-tense summary
    /// ("pulled origin/dev", "already up to date", "created dev tracking origin/dev").
    Done(String),
    /// Nothing needed doing ("already on dev").
    Unchanged(String),
    Skipped(String),
    /// Git failed; its full output.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepResult {
    pub path: PathBuf,
    pub label: String,
    pub depth: usize,
    pub status: StepStatus,
}

impl StepResult {
    pub fn is_failure(&self) -> bool {
        matches!(self.status, StepStatus::Failed(_))
    }
    pub fn is_skip(&self) -> bool {
        matches!(self.status, StepStatus::Skipped(_))
    }
}

/// Progress of a multi-repo run: the step about to run (1-based `index` of
/// `total` steps that run git).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiProgress {
    pub index: usize,
    pub total: usize,
    pub label: String,
}

// ---------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------

/// A submodule declared in a `.gitmodules` file.
struct Declared {
    rel: String,
    abs: PathBuf,
    initialized: bool,
    branch: Option<String>,
}

/// Submodules declared in `.gitmodules` of the repository at `root`.
/// Cheap: one `git config` call, no status.
fn declared_submodules(root: &Path) -> Vec<Declared> {
    if !root.join(".gitmodules").is_file() {
        return Vec::new();
    }
    let Ok(out) = GitCommand::new(root)
        .read_only()
        .args(["config", "-z", "--file", ".gitmodules", "--list"])
        .output()
    else {
        return Vec::new();
    };
    let branches = gitmodules_branches(&out);
    parse::parse_gitmodules_config(&out)
        .into_iter()
        .map(|(name, rel, _)| {
            let abs = root.join(&rel);
            // `.git` is a file (gitdir pointer) for submodules cloned by
            // modern git, a directory for old-style ones.
            let initialized = abs.join(".git").exists();
            let branch = branches
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, b)| b.clone());
            Declared {
                rel,
                abs,
                initialized,
                branch,
            }
        })
        .collect()
}

/// `submodule.<name>.branch` values (except `.`, "same as the parent")
/// from `git config -z --list` output.
fn gitmodules_branches(out: &[u8]) -> Vec<(String, String)> {
    split_nul(out)
        .filter_map(|tok| {
            let tok = s(tok);
            let (key, value) = tok.split_once('\n')?;
            let name = key.strip_prefix("submodule.")?.strip_suffix(".branch")?;
            let value = value.trim();
            (!value.is_empty() && value != ".").then(|| (name.to_string(), value.to_string()))
        })
        .collect()
}

/// `root` and, when `recurse`, all of its submodules depth-first (nested
/// ones included; uninitialised ones are listed but not descended into).
/// `label` names `root`; submodules are labelled with their path below the
/// root, prefixed with `label/` unless `bare_sub_labels`.
pub fn discover(root: &Path, label: &str, recurse: bool, bare_sub_labels: bool) -> Vec<RepoTarget> {
    let mut out = vec![RepoTarget {
        path: root.to_path_buf(),
        label: label.to_string(),
        depth: 0,
        uninitialized: false,
        gitmodules_branch: None,
    }];
    if recurse {
        let prefix = if bare_sub_labels {
            String::new()
        } else {
            format!("{label}/")
        };
        walk(root, &prefix, 1, &mut out);
    }
    out
}

fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<RepoTarget>) {
    if depth > 16 {
        return;
    }
    for d in declared_submodules(dir) {
        let label = format!("{prefix}{}", d.rel);
        out.push(RepoTarget {
            path: d.abs.clone(),
            label: label.clone(),
            depth,
            uninitialized: !d.initialized,
            gitmodules_branch: d.branch,
        });
        if d.initialized {
            walk(&d.abs, &format!("{label}/"), depth + 1, out);
        }
    }
}

// ---------------------------------------------------------------------------
// Small reads
// ---------------------------------------------------------------------------

/// Upstream of a local branch: (remote, branch on the remote), `None` when
/// unset or gone.
pub(crate) fn upstream_of(repo: &Repo, branch: &str) -> Result<Option<(String, String)>> {
    let out = repo
        .git_ro()
        .args([
            "for-each-ref",
            "--format=%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream:track)",
            &format!("refs/heads/{branch}"),
        ])
        .output()?;
    let text = s(&out);
    let Some(line) = lines(&text).next() else {
        return Ok(None);
    };
    let mut f = line.split('\0');
    let (remote, remote_ref, track) = (
        f.next().unwrap_or(""),
        f.next().unwrap_or(""),
        f.next().unwrap_or(""),
    );
    if remote.is_empty() || remote_ref.is_empty() || track.contains("gone") {
        return Ok(None);
    }
    // A local upstream (`.`) is not something to pull from a remote.
    if remote == "." {
        return Ok(None);
    }
    let branch = remote_ref
        .strip_prefix("refs/heads/")
        .unwrap_or(remote_ref)
        .to_string();
    Ok(Some((remote.to_string(), branch)))
}

/// Local branch names and remote-tracking branch names (short form).
fn branch_names(repo: &Repo) -> Result<(HashSet<String>, HashSet<String>)> {
    let out = repo
        .git_ro()
        .args([
            "for-each-ref",
            "--format=%(refname)%00",
            "refs/heads",
            "refs/remotes",
        ])
        .output()?;
    let mut locals = HashSet::new();
    let mut remotes = HashSet::new();
    // One "<refname>\0\n" per ref (ref names cannot contain newlines).
    for tok in split_nul(&out) {
        let r = s(tok);
        let r = r.trim_matches('\n');
        if let Some(n) = r.strip_prefix("refs/heads/") {
            locals.insert(n.to_string());
        } else if let Some(n) = r.strip_prefix("refs/remotes/") {
            remotes.insert(n.to_string());
        }
    }
    Ok((locals, remotes))
}

fn remote_names(repo: &Repo) -> Vec<String> {
    repo.git_ro()
        .args(["remote"])
        .output_string()
        .map(|t| {
            lines(&t)
                .map(str::to_string)
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Pull
// ---------------------------------------------------------------------------

/// What pulling `target` would do.
pub fn plan_pull(target: &RepoTarget) -> PlannedStep {
    let step = |action| PlannedStep {
        path: target.path.clone(),
        label: target.label.clone(),
        depth: target.depth,
        action,
        via_default: false,
    };
    let skip = |reason: &str| {
        step(PlannedAction::Skip {
            reason: reason.to_string(),
        })
    };
    if target.uninitialized {
        return skip("not initialised");
    }
    let repo = match Repo::open(&target.path) {
        Ok(r) => r,
        Err(e) => return skip(&format!("cannot open: {e}")),
    };
    let head = match repo.head() {
        Ok(h) => h,
        Err(e) => return skip(&format!("cannot read HEAD: {e}")),
    };
    let branch = match head {
        ym_core::HeadState::Branch { name, .. } => name,
        ym_core::HeadState::Detached { .. } => return skip("detached"),
        ym_core::HeadState::Unborn { .. } => return skip("no commits"),
    };
    match upstream_of(&repo, &branch) {
        Ok(Some((remote, rb))) => step(PlannedAction::Pull { remote, branch: rb }),
        Ok(None) => skip(&format!("{branch} has no upstream")),
        Err(e) => skip(&format!("cannot read upstream: {e}")),
    }
}

/// Plan a pull of `root` (labelled `label`) and, when `recurse`, of all its
/// submodules. Submodule labels are their paths below `root`.
pub fn plan_pull_with_submodules(root: &Path, label: &str, recurse: bool) -> Vec<PlannedStep> {
    discover(root, label, recurse, true)
        .iter()
        .map(plan_pull)
        .collect()
}

/// Pull `root` and every initialised submodule (recursively) that is on a
/// branch with an upstream. Skips detached / upstream-less / uninitialised
/// ones; failures don't stop the others.
pub fn pull_with_submodules(
    root: &Path,
    label: &str,
    on_progress: &mut dyn FnMut(MultiProgress),
) -> Vec<StepResult> {
    let steps = plan_pull_with_submodules(root, label, true);
    run_steps(&steps, on_progress)
}

// ---------------------------------------------------------------------------
// Checkout
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckoutRoot {
    pub path: PathBuf,
    pub label: String,
    /// Plan the root itself too (false for the main repository of a branch
    /// checkout, which the caller checks out first on its own).
    pub include_self: bool,
}

/// User-chosen default branches, keyed by canonical repository path.
pub type DefaultOverrides = BTreeMap<PathBuf, String>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckoutOptions {
    /// Descend into submodules (recursively).
    pub submodules: bool,
    /// Create a local tracking branch when only `<remote>/<branch>` exists.
    pub create_tracking: bool,
    /// When a repository doesn't have the branch: check out its default
    /// branch instead of skipping it.
    pub fallback_to_default: bool,
    pub overrides: DefaultOverrides,
}

/// What to check out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckoutGoal {
    /// Branch `name`, checked out in the first root (the main repository).
    /// If it is the main repository's default branch, every other
    /// repository goes to *its own* default branch instead ("default ↔
    /// default"); otherwise to the same name.
    Branch(String),
    /// Every repository to its own default branch.
    Defaults,
}

/// The branch to check out in one repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchTarget {
    Same(String),
    Default(String),
    Skip(String),
}

/// Where a default branch came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultSource {
    /// Set by the user.
    Override,
    /// `branch = …` in the parent's `.gitmodules`.
    Gitmodules,
    /// `refs/remotes/<remote>/HEAD` (e.g. `origin/HEAD`).
    RemoteHead,
    /// First existing of main / master / dev / develop.
    Guess,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultBranch {
    pub name: String,
    pub source: DefaultSource,
}

/// Branch names tried, in order, when nothing else says what the default is.
pub const GUESSED_DEFAULTS: [&str; 4] = ["main", "master", "dev", "develop"];

/// Default branch of `repo`: `override_` → `gitmodules_branch` →
/// `<remote>/HEAD` (origin first) → first existing guessed name.
pub(crate) fn resolve_default(
    repo: &Repo,
    gitmodules_branch: Option<&str>,
    override_: Option<&str>,
) -> Option<DefaultBranch> {
    let found = |name: &str, source| {
        Some(DefaultBranch {
            name: name.to_string(),
            source,
        })
    };
    if let Some(o) = override_.map(str::trim).filter(|o| !o.is_empty()) {
        return found(o, DefaultSource::Override);
    }
    if let Some(b) = gitmodules_branch.filter(|b| !b.is_empty() && *b != ".") {
        return found(b, DefaultSource::Gitmodules);
    }
    if let Some(b) = remote_head(repo) {
        return found(&b, DefaultSource::RemoteHead);
    }
    let (locals, remotes) = branch_names(repo).ok()?;
    GUESSED_DEFAULTS
        .iter()
        .find(|g| {
            locals.contains(**g)
                || remotes
                    .iter()
                    .any(|r| r.rsplit_once('/').is_some_and(|(_, b)| b == **g))
        })
        .and_then(|g| found(g, DefaultSource::Guess))
}

/// The branch `refs/remotes/<remote>/HEAD` points at (origin first, then
/// any remote). Read from the file system: symbolic refs are never packed.
fn remote_head(repo: &Repo) -> Option<String> {
    let dir = repo.common_dir().join("refs").join("remotes");
    let mut remotes: Vec<String> = std::fs::read_dir(&dir)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("HEAD").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    remotes.sort();
    if let Some(ix) = remotes.iter().position(|r| r == "origin") {
        let o = remotes.remove(ix);
        remotes.insert(0, o);
    }
    remotes.into_iter().find_map(|r| {
        let text = std::fs::read_to_string(dir.join(&r).join("HEAD")).ok()?;
        let target = text.trim().strip_prefix("ref: ")?;
        target
            .strip_prefix(&format!("refs/remotes/{r}/"))
            .map(str::to_string)
    })
}

/// For a submodule: the `branch` its parent's `.gitmodules` sets for it.
pub(crate) fn superproject_gitmodules_branch(repo: &Repo) -> Option<String> {
    // Only submodules have their git dir under a `modules` directory.
    let in_modules = repo
        .git_dir()
        .components()
        .any(|c| c.as_os_str() == "modules");
    if !in_modules {
        return None;
    }
    let out = repo
        .git_ro()
        .args(["rev-parse", "--show-superproject-working-tree"])
        .output_string()
        .ok()?;
    let parent = PathBuf::from(out.trim());
    if parent.as_os_str().is_empty() {
        return None;
    }
    let me = canonical(repo.root());
    declared_submodules(&parent)
        .into_iter()
        .find(|d| canonical(&d.abs) == me)
        .and_then(|d| d.branch)
}

/// Which branch `target` should check out for `goal`. `main_default`:
/// for [`CheckoutGoal::Branch`], whether the name is the main repository's
/// default branch.
pub fn branch_target(
    repo: &Repo,
    target: &RepoTarget,
    goal: &CheckoutGoal,
    main_is_default: bool,
    opts: &CheckoutOptions,
) -> BranchTarget {
    let default = || {
        let o = opts
            .overrides
            .get(&canonical(&target.path))
            .map(String::as_str);
        resolve_default(repo, target.gitmodules_branch.as_deref(), o)
    };
    match goal {
        CheckoutGoal::Defaults => match default() {
            Some(d) => BranchTarget::Default(d.name),
            None => BranchTarget::Skip("no default branch".into()),
        },
        CheckoutGoal::Branch(name) if main_is_default => match default() {
            Some(d) => BranchTarget::Default(d.name),
            None => BranchTarget::Same(name.clone()),
        },
        CheckoutGoal::Branch(name) => BranchTarget::Same(name.clone()),
    }
}

/// What checking out `name` in `target` would do (no fallback).
pub fn plan_checkout_one(target: &RepoTarget, name: &str, create_tracking: bool) -> PlannedStep {
    match open_target(target) {
        Ok(repo) => plan_branch(&repo, target, name, create_tracking),
        Err(step) => step,
    }
}

fn open_target(target: &RepoTarget) -> std::result::Result<Repo, PlannedStep> {
    let skip = |reason: String| PlannedStep {
        path: target.path.clone(),
        label: target.label.clone(),
        depth: target.depth,
        action: PlannedAction::Skip { reason },
        via_default: false,
    };
    if target.uninitialized {
        return Err(skip("not initialised".into()));
    }
    Repo::open(&target.path).map_err(|e| skip(format!("cannot open: {e}")))
}

fn plan_branch(repo: &Repo, target: &RepoTarget, name: &str, create_tracking: bool) -> PlannedStep {
    let step = |action| PlannedStep {
        path: target.path.clone(),
        label: target.label.clone(),
        depth: target.depth,
        action,
        via_default: false,
    };
    let skip = |reason: String| step(PlannedAction::Skip { reason });
    if let Ok(ym_core::HeadState::Branch { name: head, .. }) = repo.head()
        && head == name
    {
        return step(PlannedAction::Nothing {
            reason: format!("already on {name}"),
        });
    }
    let (locals, remote_branches) = match branch_names(repo) {
        Ok(b) => b,
        Err(e) => return skip(format!("cannot list branches: {e}")),
    };
    if locals.contains(name) {
        return step(PlannedAction::Checkout {
            name: name.to_string(),
        });
    }
    // Remote branch of the same name: prefer origin, then remotes in order.
    let mut remotes = remote_names(repo);
    if let Some(ix) = remotes.iter().position(|r| r == "origin") {
        let o = remotes.remove(ix);
        remotes.insert(0, o);
    }
    let remote_branch = remotes
        .iter()
        .map(|r| format!("{r}/{name}"))
        .find(|rb| remote_branches.contains(rb));
    match remote_branch {
        Some(rb) if create_tracking => step(PlannedAction::CreateTracking {
            remote_branch: rb,
            local: name.to_string(),
        }),
        Some(rb) => skip(format!("only {rb} exists")),
        None => skip(format!("no branch {name}")),
    }
}

/// Plan one repository for `goal`, with the fallback to its default branch.
fn plan_target(
    target: &RepoTarget,
    goal: &CheckoutGoal,
    main_is_default: bool,
    opts: &CheckoutOptions,
) -> PlannedStep {
    let repo = match open_target(target) {
        Ok(r) => r,
        Err(step) => return step,
    };
    let with_default = |mut s: PlannedStep| {
        s.via_default = true;
        s
    };
    match branch_target(&repo, target, goal, main_is_default, opts) {
        BranchTarget::Skip(reason) => PlannedStep {
            path: target.path.clone(),
            label: target.label.clone(),
            depth: target.depth,
            action: PlannedAction::Skip { reason },
            via_default: false,
        },
        BranchTarget::Default(name) => {
            with_default(plan_branch(&repo, target, &name, opts.create_tracking))
        }
        BranchTarget::Same(name) => {
            let step = plan_branch(&repo, target, &name, opts.create_tracking);
            let missing = matches!(step.action, PlannedAction::Skip { .. });
            if !(missing && opts.fallback_to_default) {
                return step;
            }
            let o = opts
                .overrides
                .get(&canonical(&target.path))
                .map(String::as_str);
            match resolve_default(&repo, target.gitmodules_branch.as_deref(), o) {
                Some(d) if d.name != name => {
                    with_default(plan_branch(&repo, target, &d.name, opts.create_tracking))
                }
                _ => step,
            }
        }
    }
}

/// Plan checking out `goal` in `roots` (and, with `opts.submodules`, in
/// their submodules, recursively). Repositories that appear twice (a
/// top-level repository that is also someone's submodule) are planned once.
pub fn plan_checkout(
    roots: &[CheckoutRoot],
    goal: &CheckoutGoal,
    opts: &CheckoutOptions,
) -> Vec<PlannedStep> {
    let main_is_default = match (goal, roots.first()) {
        (CheckoutGoal::Branch(name), Some(main)) => Repo::open(&main.path)
            .ok()
            .and_then(|r| {
                let o = opts
                    .overrides
                    .get(&canonical(&main.path))
                    .map(String::as_str);
                let sub = superproject_gitmodules_branch(&r);
                resolve_default(&r, sub.as_deref(), o)
            })
            .is_some_and(|d| d.name == *name),
        _ => false,
    };
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut steps = Vec::new();
    for (i, root) in roots.iter().enumerate() {
        // Submodules of the first root (the main repository) are labelled
        // with their bare paths; those of other repositories carry the
        // repository's name.
        let targets = discover(&root.path, &root.label, opts.submodules, i == 0);
        for mut t in targets {
            if t.depth == 0 && !root.include_self {
                seen.insert(canonical(&t.path));
                continue;
            }
            if !seen.insert(canonical(&t.path)) {
                continue;
            }
            if t.depth == 0 {
                // A top-level repository may itself be a submodule.
                if let Ok(r) = Repo::open(&t.path) {
                    t.gitmodules_branch = superproject_gitmodules_branch(&r);
                }
            }
            steps.push(plan_target(&t, goal, main_is_default, opts));
        }
    }
    steps
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

// ---------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------

/// Run `steps` in order. `on_progress` is called before each step that runs
/// git. Never stops early.
pub fn run_steps(
    steps: &[PlannedStep],
    on_progress: &mut dyn FnMut(MultiProgress),
) -> Vec<StepResult> {
    let total = steps.iter().filter(|s| s.is_work()).count();
    let mut index = 0;
    steps
        .iter()
        .map(|step| {
            if step.is_work() {
                index += 1;
                on_progress(MultiProgress {
                    index,
                    total,
                    label: step.label.clone(),
                });
            }
            run_step(step)
        })
        .collect()
}

/// Run one step.
pub fn run_step(step: &PlannedStep) -> StepResult {
    let status = match (&step.action, step.git_action()) {
        (PlannedAction::Nothing { reason }, _) if step.via_default => {
            StepStatus::Unchanged(format!("{reason} (default)"))
        }
        (PlannedAction::Nothing { reason }, _) => StepStatus::Unchanged(reason.clone()),
        (PlannedAction::Skip { reason }, _) => StepStatus::Skipped(reason.clone()),
        (action, Some(git_action)) => match Repo::open(&step.path).and_then(|r| r.run(&git_action))
        {
            Ok(out) => {
                let text = done_text(action, &out.stdout);
                StepStatus::Done(if step.via_default {
                    format!("{text} (default)")
                } else {
                    text
                })
            }
            Err(e) => StepStatus::Failed(e.to_string()),
        },
        (_, None) => StepStatus::Skipped("nothing to do".into()),
    };
    StepResult {
        path: step.path.clone(),
        label: step.label.clone(),
        depth: step.depth,
        status,
    }
}

fn done_text(action: &PlannedAction, stdout: &str) -> String {
    match action {
        PlannedAction::Pull { remote, branch } => {
            if stdout.contains("Already up to date") || stdout.contains("Already up-to-date") {
                "already up to date".into()
            } else {
                format!("pulled {remote}/{branch}")
            }
        }
        PlannedAction::Checkout { name } => format!("checked out {name}"),
        PlannedAction::CreateTracking {
            remote_branch,
            local,
        } => format!("created {local} tracking {remote_branch}"),
        PlannedAction::DeleteLocal { name, .. } => format!("deleted local {name}"),
        PlannedAction::DeleteRemote { remote, name } => format!("deleted {remote}/{name}"),
        PlannedAction::Nothing { reason } | PlannedAction::Skip { reason } => reason.clone(),
    }
}

// ---------------------------------------------------------------------------
// Delete
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeleteOptions {
    /// Delete the local branch.
    pub local: bool,
    /// Delete the branch on the default remote (`git push --delete`).
    pub remote: bool,
    /// `git branch -D`: also when not merged.
    pub force: bool,
    /// The same in every submodule (recursively) that has the branch.
    pub submodules: bool,
}

/// What deleting branch `name` does in `root` (labelled `label`) and, with
/// `submodules`, in each submodule: up to two steps per repository (local,
/// then remote). Submodules without the branch are left out; the checked
/// out branch is skipped (git refuses to delete it).
pub fn plan_delete(root: &Path, label: &str, name: &str, opts: &DeleteOptions) -> Vec<PlannedStep> {
    let mut steps = Vec::new();
    for target in discover(root, label, opts.submodules, false) {
        let is_root = target.depth == 0;
        let step = |action| PlannedStep {
            path: target.path.clone(),
            label: target.label.clone(),
            depth: target.depth,
            action,
            via_default: false,
        };
        if target.uninitialized {
            continue;
        }
        let repo = match Repo::open(&target.path) {
            Ok(r) => r,
            Err(e) if is_root => {
                steps.push(step(PlannedAction::Skip {
                    reason: e.to_string(),
                }));
                continue;
            }
            Err(_) => continue,
        };
        let (locals, remotes) = branch_names(&repo).unwrap_or_default();
        let remote_names = remote_names(&repo);
        let remote = remote_names
            .iter()
            .find(|r| *r == "origin")
            .or(remote_names.first())
            .cloned();
        let head = repo
            .head()
            .ok()
            .and_then(|h| h.branch_name().map(str::to_string));
        let mut any = false;
        if opts.local && locals.contains(name) {
            any = true;
            steps.push(step(if head.as_deref() == Some(name) {
                PlannedAction::Skip {
                    reason: format!("{name} is checked out"),
                }
            } else {
                PlannedAction::DeleteLocal {
                    name: name.to_string(),
                    force: opts.force,
                }
            }));
        }
        if opts.remote
            && let Some(r) = &remote
            && remotes.contains(&format!("{r}/{name}"))
        {
            any = true;
            steps.push(step(PlannedAction::DeleteRemote {
                remote: r.clone(),
                name: name.to_string(),
            }));
        }
        if !any && is_root {
            steps.push(step(PlannedAction::Nothing {
                reason: "nothing to delete".into(),
            }));
        }
    }
    steps
}

/// Which repositories (root + submodules) have branch `name`: (label,
/// local, on the default remote), for the delete dialog.
pub fn branch_presence(root: &Path, label: &str, name: &str) -> Vec<(String, bool, bool)> {
    let all = DeleteOptions {
        local: true,
        remote: true,
        force: false,
        submodules: true,
    };
    let mut out: Vec<(String, bool, bool)> = Vec::new();
    for s in plan_delete(root, label, name, &all) {
        let (l, r) = match &s.action {
            PlannedAction::DeleteLocal { .. } | PlannedAction::Skip { .. } => (true, false),
            PlannedAction::DeleteRemote { .. } => (false, true),
            _ => continue,
        };
        match out.iter_mut().find(|(lab, _, _)| *lab == s.label) {
            Some(e) => {
                e.1 |= l;
                e.2 |= r;
            }
            None => out.push((s.label.clone(), l, r)),
        }
    }
    out
}
