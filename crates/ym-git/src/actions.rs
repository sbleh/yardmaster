//! Write actions, executed through the git CLI.

use crate::{Error, Repo, Result};
use ym_core::Oid;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeOptions {
    /// `--no-ff`
    pub no_fast_forward: bool,
    /// `--squash`
    pub squash: bool,
    /// `--no-commit`
    pub no_commit: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PushOptions {
    pub set_upstream: bool,
    /// `--force-with-lease`
    pub force_with_lease: bool,
    /// `--force` (only if the user explicitly enabled it in settings)
    pub force: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

/// Every write the app can perform. `target`s are commit ids or ref names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitAction {
    // Checkout
    CheckoutBranch {
        name: String,
    },
    /// Create a local tracking branch `local` for `remote_branch` (`origin/x`) and check it out.
    CheckoutRemoteBranch {
        remote_branch: String,
        local: String,
    },
    CheckoutCommit {
        id: Oid,
    },

    // Branches
    CreateBranch {
        name: String,
        at: String,
        checkout: bool,
        force: bool,
    },
    DeleteBranch {
        name: String,
        force: bool,
    },
    RenameBranch {
        old: String,
        new: String,
    },
    DeleteRemoteBranch {
        remote: String,
        name: String,
    },

    // Merge
    Merge {
        target: String,
        options: MergeOptions,
    },
    MergeAbort,
    MergeContinue,

    // Sync
    Pull {
        remote: String,
        branch: String,
        no_fast_forward: bool,
        squash: bool,
    },
    Push {
        remote: String,
        branch: String,
        options: PushOptions,
    },
    /// `git fetch <remote> <remote_branch>:<local_branch>` (fast-forward a non-checked-out branch).
    FetchIntoLocal {
        remote: String,
        remote_branch: String,
        local_branch: String,
        force: bool,
    },

    // Tags
    CreateTag {
        name: String,
        at: String,
        message: Option<String>,
        force: bool,
    },
    DeleteTag {
        name: String,
    },
    PushTag {
        remote: String,
        name: String,
    },
    DeleteRemoteTag {
        remote: String,
        name: String,
    },

    // Stash
    StashPush {
        message: Option<String>,
        include_untracked: bool,
    },
    StashApply {
        index: usize,
        reinstate_index: bool,
    },
    StashPop {
        index: usize,
        reinstate_index: bool,
    },
    StashDrop {
        index: usize,
    },
    StashBranch {
        index: usize,
        branch: String,
    },

    // Misc (small, low-risk)
    CherryPick {
        id: Oid,
        record_origin: bool,
        no_commit: bool,
    },
    Revert {
        id: Oid,
    },
    Reset {
        target: String,
        mode: ResetMode,
    },
}

impl GitAction {
    /// Human-readable progress title, e.g. "Merging main into feature".
    ///
    /// The current branch is not known here, so merge-like titles say
    /// "into the current branch"; use [`GitAction::title_with_head`] when the
    /// branch name is at hand.
    pub fn title(&self) -> String {
        self.title_with_head(None)
    }

    /// Like [`GitAction::title`], naming `head` (the current branch) where it
    /// helps: "Merging feature/login into dev".
    pub fn title_with_head(&self, head: Option<&str>) -> String {
        let into = match head {
            Some(h) => h.to_string(),
            None => "the current branch".to_string(),
        };
        let short = |id: &str| ym_core::short_oid(id, 8).to_string();
        match self {
            GitAction::CheckoutBranch { name } => format!("Checking out {name}"),
            GitAction::CheckoutRemoteBranch {
                remote_branch,
                local,
            } => format!("Checking out {remote_branch} as {local}"),
            GitAction::CheckoutCommit { id } => format!("Checking out commit {}", short(id)),
            GitAction::CreateBranch { name, at, .. } => {
                format!("Creating branch {name} at {}", short_ref(at))
            }
            GitAction::DeleteBranch { name, .. } => format!("Deleting branch {name}"),
            GitAction::RenameBranch { old, new } => format!("Renaming branch {old} to {new}"),
            GitAction::DeleteRemoteBranch { remote, name } => {
                format!("Deleting branch {name} on {remote}")
            }
            GitAction::Merge { target, options } => {
                let verb = if options.squash {
                    "Squash-merging"
                } else {
                    "Merging"
                };
                format!("{verb} {} into {into}", short_ref(target))
            }
            GitAction::MergeAbort => "Aborting merge".to_string(),
            GitAction::MergeContinue => "Committing merge".to_string(),
            GitAction::Pull { remote, branch, .. } => {
                format!("Pulling {remote}/{branch} into {into}")
            }
            GitAction::Push { remote, branch, .. } => format!("Pushing {branch} to {remote}"),
            GitAction::FetchIntoLocal {
                remote,
                remote_branch,
                local_branch,
                ..
            } => format!("Fetching {remote}/{remote_branch} into {local_branch}"),
            GitAction::CreateTag { name, at, .. } => {
                format!("Creating tag {name} at {}", short_ref(at))
            }
            GitAction::DeleteTag { name } => format!("Deleting tag {name}"),
            GitAction::PushTag { remote, name } => format!("Pushing tag {name} to {remote}"),
            GitAction::DeleteRemoteTag { remote, name } => {
                format!("Deleting tag {name} on {remote}")
            }
            GitAction::StashPush { .. } => "Stashing uncommitted changes".to_string(),
            GitAction::StashApply { index, .. } => format!("Applying stash@{{{index}}}"),
            GitAction::StashPop { index, .. } => format!("Popping stash@{{{index}}}"),
            GitAction::StashDrop { index } => format!("Dropping stash@{{{index}}}"),
            GitAction::StashBranch { index, branch } => {
                format!("Creating branch {branch} from stash@{{{index}}}")
            }
            GitAction::CherryPick { id, .. } => format!("Cherry-picking {}", short(id)),
            GitAction::Revert { id } => format!("Reverting {}", short(id)),
            GitAction::Reset { target, mode } => {
                let m = match mode {
                    ResetMode::Soft => "soft",
                    ResetMode::Mixed => "mixed",
                    ResetMode::Hard => "hard",
                };
                format!("Resetting {into} to {} ({m})", short_ref(target))
            }
        }
    }

    /// Whether the action contacts a remote (may take long / need credentials).
    pub fn is_network(&self) -> bool {
        matches!(
            self,
            GitAction::DeleteRemoteBranch { .. }
                | GitAction::Pull { .. }
                | GitAction::Push { .. }
                | GitAction::FetchIntoLocal { .. }
                | GitAction::PushTag { .. }
                | GitAction::DeleteRemoteTag { .. }
        )
    }

    /// Arguments (after `git`) of the main command of this action. A few
    /// actions add follow-up steps in [`crate::Repo::run`] (squash commit,
    /// stale remote-branch cleanup, `-m 1` for merge commits).
    pub fn args(&self) -> Vec<String> {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        match self {
            GitAction::CheckoutBranch { name } => v(&["checkout", name, "--"]),
            GitAction::CheckoutRemoteBranch {
                remote_branch,
                local,
            } => v(&["checkout", "-b", local, "--track", remote_branch, "--"]),
            GitAction::CheckoutCommit { id } => v(&["checkout", "--detach", id, "--"]),
            GitAction::CreateBranch {
                name,
                at,
                checkout,
                force,
            } => match (checkout, force) {
                (true, false) => v(&["checkout", "-b", name, at, "--"]),
                (true, true) => v(&["checkout", "-B", name, at, "--"]),
                (false, false) => v(&["branch", name, at]),
                (false, true) => v(&["branch", "-f", name, at]),
            },
            GitAction::DeleteBranch { name, force } => {
                v(&["branch", if *force { "-D" } else { "-d" }, name])
            }
            GitAction::RenameBranch { old, new } => v(&["branch", "-m", old, new]),
            GitAction::DeleteRemoteBranch { remote, name } => {
                v(&["push", remote, "--delete", name])
            }
            GitAction::Merge { target, options } => {
                let mut a = v(&["merge", "--no-edit"]);
                if options.squash {
                    a.push("--squash".into());
                } else if options.no_fast_forward {
                    a.push("--no-ff".into());
                }
                if options.no_commit {
                    a.push("--no-commit".into());
                }
                a.push(target.clone());
                a
            }
            GitAction::MergeAbort => v(&["merge", "--abort"]),
            GitAction::MergeContinue => v(&["commit", "--no-edit"]),
            GitAction::Pull {
                remote,
                branch,
                no_fast_forward,
                squash,
            } => {
                let mut a = v(&["pull", "--no-edit"]);
                if *squash {
                    // A squash is a merge; without --no-rebase git refuses
                    // divergent branches when `pull.rebase` is unset.
                    a.push("--no-rebase".into());
                    a.push("--squash".into());
                } else if *no_fast_forward {
                    a.push("--no-ff".into());
                }
                a.push(remote.clone());
                a.push(branch.clone());
                a
            }
            GitAction::Push {
                remote,
                branch,
                options,
            } => {
                let mut a = v(&["push", remote, branch]);
                if options.set_upstream {
                    a.push("--set-upstream".into());
                }
                if options.force {
                    a.push("--force".into());
                } else if options.force_with_lease {
                    a.push("--force-with-lease".into());
                }
                a
            }
            GitAction::FetchIntoLocal {
                remote,
                remote_branch,
                local_branch,
                force,
            } => {
                let mut a = v(&["fetch"]);
                if *force {
                    a.push("-f".into());
                }
                a.push(remote.clone());
                a.push(format!("{remote_branch}:{local_branch}"));
                a
            }
            GitAction::CreateTag {
                name,
                at,
                message,
                force,
            } => {
                let mut a = v(&["tag"]);
                if *force {
                    a.push("-f".into());
                }
                match message {
                    Some(m) => a.extend(v(&["-a", name, "-m", m, at])),
                    None => a.extend(v(&[name, at])),
                }
                a
            }
            GitAction::DeleteTag { name } => v(&["tag", "-d", name]),
            GitAction::PushTag { remote, name } => {
                v(&["push", remote, &format!("refs/tags/{name}")])
            }
            GitAction::DeleteRemoteTag { remote, name } => {
                v(&["push", remote, "--delete", &format!("refs/tags/{name}")])
            }
            GitAction::StashPush {
                message,
                include_untracked,
            } => {
                let mut a = v(&["stash", "push"]);
                if *include_untracked {
                    a.push("--include-untracked".into());
                }
                if let Some(m) = message.as_deref().filter(|m| !m.is_empty()) {
                    a.extend(v(&["--message", m]));
                }
                a
            }
            GitAction::StashApply {
                index,
                reinstate_index,
            } => stash_args("apply", *index, *reinstate_index),
            GitAction::StashPop {
                index,
                reinstate_index,
            } => stash_args("pop", *index, *reinstate_index),
            GitAction::StashDrop { index } => v(&["stash", "drop", &format!("stash@{{{index}}}")]),
            GitAction::StashBranch { index, branch } => {
                v(&["stash", "branch", branch, &format!("stash@{{{index}}}")])
            }
            GitAction::CherryPick {
                id,
                record_origin,
                no_commit,
            } => {
                let mut a = v(&["cherry-pick"]);
                if *no_commit {
                    a.push("--no-commit".into());
                }
                if *record_origin {
                    a.push("-x".into());
                }
                a.push(id.clone());
                a
            }
            GitAction::Revert { id } => v(&["revert", "--no-edit", id]),
            GitAction::Reset { target, mode } => {
                let m = match mode {
                    ResetMode::Soft => "--soft",
                    ResetMode::Mixed => "--mixed",
                    ResetMode::Hard => "--hard",
                };
                v(&["reset", m, target, "--"])
            }
        }
    }
}

fn stash_args(verb: &str, index: usize, reinstate_index: bool) -> Vec<String> {
    let mut a = vec!["stash".to_string(), verb.to_string()];
    if reinstate_index {
        a.push("--index".into());
    }
    a.push(format!("stash@{{{index}}}"));
    a
}

/// Ref names are shown as-is, commit ids abbreviated.
fn short_ref(r: &str) -> String {
    if r.len() >= 40 && r.bytes().all(|b| b.is_ascii_hexdigit()) {
        ym_core::short_oid(r, 8).to_string()
    } else {
        r.to_string()
    }
}

/// Execute `action` in `repo`.
pub(crate) fn run(repo: &Repo, action: &GitAction) -> Result<ActionOutput> {
    let git = |args: &[String]| -> Result<ActionOutput> {
        let cmd = if action.is_network() {
            repo.git_network()
        } else {
            repo.git()
        };
        let out = cmd.args(args).output_raw()?;
        if out.success {
            Ok(ActionOutput {
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            })
        } else {
            Err(out.into_error())
        }
    };
    let args = action.args();
    match action {
        GitAction::DeleteRemoteBranch { remote, name } => match git(&args) {
            Err(Error::Command { stderr, .. }) if stderr.contains("remote ref does not exist") => {
                // Already gone on the remote: drop the stale remote-tracking branch.
                let mut out = git(&[
                    "branch".into(),
                    "-d".into(),
                    "-r".into(),
                    format!("{remote}/{name}"),
                ])?;
                out.stderr = format!("{stderr}{}", out.stderr);
                Ok(out)
            }
            other => other,
        },
        GitAction::Merge { target, options } if options.squash && !options.no_commit => {
            let mut out = git(&args)?;
            let msg = format!("Merge {}", describe_target(repo, target));
            commit_squash(repo, &msg, &mut out)?;
            Ok(out)
        }
        GitAction::Pull {
            remote,
            branch,
            squash: true,
            ..
        } => {
            let mut out = git(&args)?;
            commit_squash(repo, &format!("Merge branch '{remote}/{branch}'"), &mut out)?;
            Ok(out)
        }
        GitAction::MergeAbort if !repo.git_dir().join("MERGE_HEAD").exists() => {
            // Squash merges leave no MERGE_HEAD; `reset --merge` undoes them.
            git(&["reset".into(), "--merge".into()])
        }
        GitAction::CherryPick { id, .. } | GitAction::Revert { id } if is_merge(repo, id)? => {
            // Merge commits need a mainline parent; use the first.
            let mut a = args;
            let pos = a.len() - 1;
            a.insert(pos, "1".into());
            a.insert(pos, "-m".into());
            git(&a)
        }
        _ => git(&args),
    }
}

/// "branch 'x'", "remote-tracking branch 'origin/x'" or "commit 'abc'".
fn describe_target(repo: &Repo, target: &str) -> String {
    let exists = |r: &str| {
        repo.git_ro()
            .args(["show-ref", "--verify", "--quiet", r])
            .output_raw()
            .map(|o| o.success)
            .unwrap_or(false)
    };
    if exists(&format!("refs/heads/{target}")) {
        format!("branch '{target}'")
    } else if exists(&format!("refs/remotes/{target}")) {
        format!("remote-tracking branch '{target}'")
    } else {
        format!("commit '{target}'")
    }
}

/// After `--squash`: commit the staged result, if anything is staged.
fn commit_squash(repo: &Repo, message: &str, out: &mut ActionOutput) -> Result<()> {
    let staged = repo
        .git()
        .args(["diff-index", "--quiet", "--cached", "HEAD", "--"])
        .output_raw()?;
    if staged.success {
        // Nothing staged (already up to date).
        return Ok(());
    }
    let c = repo.git().args(["commit", "-m", message]).output_raw()?;
    if !c.success {
        return Err(c.into_error());
    }
    out.stdout.push_str(&String::from_utf8_lossy(&c.stdout));
    out.stderr.push_str(&String::from_utf8_lossy(&c.stderr));
    Ok(())
}

fn is_merge(repo: &Repo, id: &str) -> Result<bool> {
    let out = repo
        .git_ro()
        .args(["rev-list", "--parents", "-n", "1", id, "--"])
        .output_string()?;
    Ok(out.split_whitespace().count() > 2)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActionOutput {
    pub stdout: String,
    pub stderr: String,
}
