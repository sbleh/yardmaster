//! `Repo::load_snapshot`: history, refs, stashes, remotes, status, submodules.

use crate::parse::{self, RawRef};
use crate::{Repo, Result, submodules};
use std::collections::BTreeMap;
use std::path::Path;
use ym_core::*;

pub(crate) fn load(repo: &Repo, opts: &LogOptions) -> Result<RepoSnapshot> {
    let head = read_head(repo)?;
    let operation = read_operation(&repo.git_dir);
    let has_gitmodules = repo.root.join(".gitmodules").is_file();

    let head_ref = &head;
    // A pattern filter needs the refs before the log can start.
    let preloaded = match &opts.patterns {
        Some(_) => Some((load_refs(repo)?, load_remotes(repo)?)),
        None => None,
    };
    let pattern_revs: Option<Vec<String>> = match (&opts.patterns, &preloaded) {
        (Some(p), Some((raw, remotes))) => Some(pattern_refs(raw, remotes, p, opts, head_ref)),
        _ => None,
    };
    let pattern_revs = pattern_revs.as_deref();
    std::thread::scope(|scope| {
        // Stashes feed the log's revision list, so they run first on the log thread.
        let log_thread = scope.spawn(|| -> Result<(Vec<Stash>, Vec<Commit>, bool)> {
            let stashes = if opts.include_stashes {
                load_stashes(repo).unwrap_or_default()
            } else {
                Vec::new()
            };
            let (commits, more) = load_commits(repo, opts, head_ref, &stashes, pattern_revs)?;
            Ok((stashes, commits, more))
        });
        let preloaded_ref = &preloaded;
        let refs_thread = scope.spawn(move || match preloaded_ref {
            Some((raw, _)) => Ok(raw.clone()),
            None => load_refs(repo),
        });
        let remotes_thread = scope.spawn(move || match preloaded_ref {
            Some((_, remotes)) => Ok(remotes.clone()),
            None => load_remotes(repo),
        });
        let status_thread = scope.spawn(|| -> Result<Option<WorkingTreeStatus>> {
            if opts.include_uncommitted && !matches!(head_ref, HeadState::Unborn { .. }) {
                Ok(Some(repo.status(opts.include_untracked)?))
            } else {
                Ok(None)
            }
        });
        let submodules_thread = scope.spawn(|| -> Result<Vec<SubmoduleInfo>> {
            if has_gitmodules {
                submodules::load(repo)
            } else {
                Ok(Vec::new())
            }
        });

        let (stashes, commits, more_available) = join(log_thread)?;
        let submodules = join(submodules_thread).unwrap_or_else(|e| {
            log::warn!("loading submodules failed: {e}");
            Vec::new()
        });
        let submodule_updates = if submodules.is_empty() || commits.is_empty() {
            BTreeMap::new()
        } else {
            let paths: Vec<&str> = submodules.iter().map(|s| s.path.as_str()).collect();
            submodules::updates(repo, &commits, &paths).unwrap_or_else(|e| {
                log::warn!("loading submodule updates failed: {e}");
                BTreeMap::new()
            })
        };
        let raw_refs = join(refs_thread)?;
        let remotes = join(remotes_thread)?;
        let status = join(status_thread)?;
        let refs = classify_refs(raw_refs, &remotes, opts);

        Ok(RepoSnapshot {
            root: repo.root.clone(),
            head: head.clone(),
            refs,
            stashes,
            remotes,
            commits,
            more_available,
            status,
            submodules,
            submodule_updates,
            operation,
        })
    })
}

fn join<T>(h: std::thread::ScopedJoinHandle<'_, Result<T>>) -> Result<T> {
    h.join()
        .unwrap_or_else(|_| Err(crate::Error::Other("git worker thread panicked".into())))
}

/// Read HEAD from the git directory; falls back to the CLI for unusual
/// layouts (e.g. the reftable backend).
pub(crate) fn read_head(repo: &Repo) -> Result<HeadState> {
    let content = std::fs::read_to_string(repo.git_dir.join("HEAD")).unwrap_or_default();
    let content = content.trim();
    if let Some(r) = content.strip_prefix("ref:") {
        let full = r.trim();
        if full != "refs/heads/.invalid" {
            let name = full.strip_prefix("refs/heads/").unwrap_or(full).to_string();
            return Ok(
                match read_ref_file(repo, full)
                    .map_or_else(|| resolve_commit(repo, full), |t| Ok(Some(t)))?
                {
                    Some(target) => HeadState::Branch { name, target },
                    None => HeadState::Unborn { name },
                },
            );
        }
    } else if content.len() >= 40 && content.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(HeadState::Detached {
            target: content.to_string(),
        });
    }
    // Generic path through git itself.
    let sym = repo
        .git_ro()
        .args(["symbolic-ref", "-q", "HEAD"])
        .output_raw()?;
    let target = resolve_commit(repo, "HEAD")?;
    if sym.success {
        let full = String::from_utf8_lossy(&sym.stdout).trim().to_string();
        let name = full
            .strip_prefix("refs/heads/")
            .unwrap_or(&full)
            .to_string();
        Ok(match target {
            Some(target) => HeadState::Branch { name, target },
            None => HeadState::Unborn { name },
        })
    } else {
        match target {
            Some(target) => Ok(HeadState::Detached { target }),
            None => Err(crate::Error::Other("cannot resolve HEAD".into())),
        }
    }
}

/// Fast path: a loose or packed ref read straight from disk.
fn read_ref_file(repo: &Repo, full: &str) -> Option<Oid> {
    let is_oid = |s: &str| s.len() >= 40 && s.bytes().all(|b| b.is_ascii_hexdigit());
    if let Ok(c) = std::fs::read_to_string(repo.common_dir.join(full)) {
        let c = c.trim();
        return is_oid(c).then(|| c.to_string());
    }
    let packed = std::fs::read_to_string(repo.common_dir.join("packed-refs")).ok()?;
    packed.lines().find_map(|l| {
        let (oid, name) = l.trim_end().split_once(' ')?;
        (name == full && is_oid(oid)).then(|| oid.to_string())
    })
}

impl Repo {
    /// The commit HEAD points at, `None` when HEAD is unborn.
    pub fn head_commit(&self) -> Result<Option<Oid>> {
        resolve_commit(self, "HEAD")
    }
}

/// Resolve a ref to a commit id, `None` if it does not exist.
fn resolve_commit(repo: &Repo, rev: &str) -> Result<Option<Oid>> {
    let out = repo
        .git_ro()
        .args(["rev-parse", "-q", "--verify", &format!("{rev}^{{commit}}")])
        .output_raw()?;
    Ok(out
        .success
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|s| !s.is_empty()))
}

pub(crate) fn read_operation(git_dir: &Path) -> Option<RepoOperation> {
    let has = |p: &str| git_dir.join(p).exists();
    if has("rebase-merge") || has("rebase-apply/rebasing") {
        Some(RepoOperation::Rebase)
    } else if has("MERGE_HEAD") {
        Some(RepoOperation::Merge)
    } else if has("CHERRY_PICK_HEAD") {
        Some(RepoOperation::CherryPick)
    } else if has("REVERT_HEAD") {
        Some(RepoOperation::Revert)
    } else if has("rebase-apply") {
        // `git am` in progress; closest match.
        Some(RepoOperation::Rebase)
    } else if has("BISECT_LOG") {
        Some(RepoOperation::Bisect)
    } else {
        None
    }
}

fn load_stashes(repo: &Repo) -> Result<Vec<Stash>> {
    // Fast path for the common case: with the files backend, stashes live in
    // the reflog of refs/stash. No reflog file → no stashes, no process.
    let files_backend = !repo.common_dir.join("reftable").exists();
    if files_backend && !repo.common_dir.join("logs/refs/stash").is_file() {
        return Ok(Vec::new());
    }
    let out = repo
        .git_ro()
        .args(["log", "-g", parse::STASH_FORMAT, "refs/stash", "--"])
        .output_raw()?;
    if !out.success {
        // No stash ref.
        return Ok(Vec::new());
    }
    Ok(parse::parse_stashes(&out.stdout))
}

/// The full ref names a pattern filter keeps: matching local and remote
/// branches (remotes only when shown and not hidden) and the HEAD branch.
pub(crate) fn pattern_refs(
    raw: &[RawRef],
    remotes: &[Remote],
    patterns: &RefPatterns,
    opts: &LogOptions,
    head: &HeadState,
) -> Vec<String> {
    let head_branch = head.branch_name();
    let mut out = Vec::new();
    for r in raw {
        if r.symref.is_some() {
            continue;
        }
        let keep = if let Some(n) = r.full_name.strip_prefix("refs/heads/") {
            head_branch == Some(n) || patterns.matches(n, None)
        } else if let Some(n) = r.full_name.strip_prefix("refs/remotes/") {
            if !opts.include_remotes {
                continue;
            }
            let remote = remotes
                .iter()
                .map(|rm| rm.name.as_str())
                .filter(|rm| {
                    n.len() > rm.len() && n.starts_with(rm) && n.as_bytes()[rm.len()] == b'/'
                })
                .max_by_key(|rm| rm.len())
                .or_else(|| n.split_once('/').map(|(a, _)| a));
            match remote {
                Some(rm) if !opts.hidden_remotes.iter().any(|h| h == rm) => {
                    let branch = &n[rm.len() + 1..];
                    branch != "HEAD" && patterns.matches(branch, Some(rm))
                }
                _ => false,
            }
        } else {
            false
        };
        if keep {
            out.push(r.full_name.clone());
        }
    }
    out
}

/// The revision arguments for `git log` implementing `LogOptions`.
/// `pattern_revs`: the refs a pattern filter keeps (see [`pattern_refs`]).
pub(crate) fn revision_args(
    opts: &LogOptions,
    head: &HeadState,
    stashes: &[Stash],
    pattern_revs: Option<&[String]>,
) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(revs) = pattern_revs {
        args.extend(revs.iter().cloned());
        // Exclude mode hides branches only: tag-only history stays as with no filter.
        if opts.include_tags && opts.patterns.as_ref().is_some_and(|p| p.exclude) {
            args.push("--tags".to_string());
        }
        if let BranchFilter::Selected(names) = &opts.branches {
            selected_args(names, opts, &mut args);
        }
        if opts.include_stashes {
            let mut seen = std::collections::HashSet::new();
            for s in stashes {
                if seen.insert(&s.base) {
                    args.push(s.base.clone());
                }
            }
        }
        if head.target().is_some() {
            args.push("HEAD".to_string());
        }
        return args;
    }
    match &opts.branches {
        BranchFilter::All => {
            args.push("--branches".to_string());
            if opts.include_tags {
                args.push("--tags".to_string());
            }
            if opts.include_remotes {
                for r in &opts.hidden_remotes {
                    args.push(format!("--exclude=refs/remotes/{r}/*"));
                }
                args.push("--remotes".to_string());
            }
            if opts.include_stashes {
                let mut seen = std::collections::HashSet::new();
                for s in stashes {
                    if seen.insert(&s.base) {
                        args.push(s.base.clone());
                    }
                }
            }
            if head.target().is_some() {
                args.push("HEAD".to_string());
            }
        }
        BranchFilter::Selected(names) => selected_args(names, opts, &mut args),
    }
    args
}

fn selected_args(names: &[String], opts: &LogOptions, args: &mut Vec<String>) {
    {
        {
            for n in names {
                if n.contains(['*', '?', '[']) {
                    if n.starts_with("refs/") {
                        args.push(format!("--glob={n}"));
                    } else {
                        args.push(format!("--branches={n}"));
                        if opts.include_remotes {
                            args.push(format!("--remotes={n}"));
                        }
                        if opts.include_tags {
                            args.push(format!("--tags={n}"));
                        }
                    }
                } else if !n.is_empty() && !n.starts_with('-') {
                    args.push(n.clone());
                }
            }
        }
    }
}

fn load_commits(
    repo: &Repo,
    opts: &LogOptions,
    head: &HeadState,
    stashes: &[Stash],
    pattern_revs: Option<&[String]>,
) -> Result<(Vec<Commit>, bool)> {
    let revs = revision_args(opts, head, stashes, pattern_revs);
    if revs.is_empty() {
        return Ok((Vec::new(), false));
    }
    let order = match opts.order {
        CommitOrder::Date => "--date-order",
        CommitOrder::AuthorDate => "--author-date-order",
        CommitOrder::Topo => "--topo-order",
    };
    let mut cmd = repo.git_ro().args([
        "log",
        parse::LOG_FORMAT,
        order,
        "--no-color",
        "--ignore-missing",
        &format!("--max-count={}", opts.max_count.saturating_add(1)),
    ]);
    if opts.first_parent_only {
        cmd = cmd.arg("--first-parent");
    }
    // Many explicit refs (a broad pattern filter): pass them on stdin so the
    // command line stays short (Windows caps it at 32k characters).
    let cmd = if revs.len() > 200 {
        let mut input = revs.join("\n");
        input.push('\n');
        cmd.arg("--stdin").stdin(input.into_bytes())
    } else {
        cmd.args(&revs)
    };
    let out = cmd.arg("--").output()?;
    let mut commits = parse::parse_log(&out);
    let more = commits.len() > opts.max_count;
    commits.truncate(opts.max_count);
    Ok((commits, more))
}

fn load_refs(repo: &Repo) -> Result<Vec<RawRef>> {
    let out = repo
        .git_ro()
        .args([
            "for-each-ref",
            parse::REF_FORMAT,
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ])
        .output()?;
    Ok(parse::parse_refs(&out))
}

pub(crate) fn load_remotes(repo: &Repo) -> Result<Vec<Remote>> {
    let out = repo
        .git_ro()
        .args([
            "config",
            "-z",
            "--get-regexp",
            r"^remote\..*\.(url|pushurl)$",
        ])
        .output_raw()?;
    // Exit code 1 = no matching keys.
    if !out.success && out.code != Some(1) {
        return Err(out.into_error());
    }
    Ok(parse::parse_remotes_config(&out.stdout))
}

/// Turn raw refs into `GitRef`s, applying the visibility options.
pub(crate) fn classify_refs(
    raw: Vec<RawRef>,
    remotes: &[Remote],
    opts: &LogOptions,
) -> Vec<GitRef> {
    let mut refs = Vec::with_capacity(raw.len());
    for r in raw {
        let (name, kind) = if let Some(n) = r.full_name.strip_prefix("refs/heads/") {
            (n.to_string(), RefKind::LocalBranch)
        } else if let Some(n) = r.full_name.strip_prefix("refs/tags/") {
            (
                n.to_string(),
                RefKind::Tag {
                    annotated: r.annotated,
                },
            )
        } else if let Some(n) = r.full_name.strip_prefix("refs/remotes/") {
            if !opts.include_remotes {
                continue;
            }
            // Longest known remote name that prefixes the ref (remote names may contain '/').
            let remote = remotes
                .iter()
                .filter(|rm| {
                    n.len() > rm.name.len()
                        && n.starts_with(&rm.name)
                        && n.as_bytes()[rm.name.len()] == b'/'
                })
                .max_by_key(|rm| rm.name.len())
                .map(|rm| rm.name.clone())
                .unwrap_or_else(|| n.split('/').next().unwrap_or(n).to_string());
            if opts.hidden_remotes.contains(&remote) {
                continue;
            }
            let branch = &n[remote.len().min(n.len())..].trim_start_matches('/');
            if *branch == "HEAD" && !opts.show_remote_heads {
                continue;
            }
            (n.to_string(), RefKind::RemoteBranch { remote })
        } else {
            continue;
        };
        refs.push(GitRef {
            name,
            full_name: r.full_name,
            kind,
            target: r.target,
            upstream: r.upstream,
        });
    }
    refs
}
