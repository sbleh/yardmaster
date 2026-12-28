//! Commit details (changed files with stats) and per-file diffs.

use crate::cmd::split_nul;
use crate::{Error, Repo, Result, parse};
use ym_core::*;

/// The two sides of a comparison. `to == None` means the working tree.
struct Sides {
    from: String,
    to: Option<String>,
    /// Include untracked work tree files.
    worktree: bool,
    /// Stash: tree of untracked files (a root commit).
    untracked_commit: Option<String>,
}

fn sides(repo: &Repo, target: &DiffTarget, parents: Option<&[Oid]>) -> Result<Sides> {
    Ok(match target {
        DiffTarget::Commit(id) => {
            let first_parent = match parents {
                Some(p) => p.first().cloned(),
                None => commit_parents(repo, id)?.into_iter().next(),
            };
            Sides {
                from: match first_parent {
                    Some(p) => p,
                    None => repo.empty_tree()?,
                },
                to: Some(id.clone()),
                worktree: false,
                untracked_commit: None,
            }
        }
        DiffTarget::Range { from, to } => Sides {
            from: from.clone(),
            to: Some(to.clone()),
            worktree: false,
            untracked_commit: None,
        },
        DiffTarget::Uncommitted => Sides {
            from: match repo.head()?.target() {
                Some(_) => "HEAD".to_string(),
                None => repo.empty_tree()?,
            },
            to: None,
            worktree: true,
            untracked_commit: None,
        },
        DiffTarget::CommitToWorkingTree(id) => Sides {
            from: id.clone(),
            to: None,
            worktree: true,
            untracked_commit: None,
        },
        DiffTarget::Stash {
            id,
            base,
            untracked,
        } => Sides {
            from: base.clone(),
            to: Some(id.clone()),
            worktree: false,
            untracked_commit: untracked.clone(),
        },
    })
}

fn commit_parents(repo: &Repo, id: &str) -> Result<Vec<Oid>> {
    let out = repo
        .git_ro()
        .args(["rev-list", "--parents", "-n", "1", id, "--"])
        .output_string()?;
    Ok(out.split_whitespace().skip(1).map(str::to_string).collect())
}

/// Commit header plus full message.
fn read_commit(repo: &Repo, id: &str) -> Result<(Commit, String)> {
    let out = repo
        .git_ro()
        .args([
            "show",
            "-s",
            "--format=%H%x00%P%x00%an%x00%ae%x00%at%x00%cn%x00%ce%x00%ct%x00%s%x00%B",
            id,
            "--",
        ])
        .output()?;
    let parts: Vec<&[u8]> = out.splitn(10, |b| *b == 0).collect();
    if parts.len() < 10 {
        return Err(Error::Other(format!(
            "unexpected `git show` output for {id}"
        )));
    }
    let st = |i: usize| crate::cmd::s(parts[i]);
    let commit = Commit {
        id: st(0).trim().to_string(),
        parents: st(1).split_whitespace().map(str::to_string).collect(),
        author_name: st(2),
        author_email: st(3),
        author_time: st(4).trim().parse().unwrap_or(0),
        committer_name: st(5),
        committer_email: st(6),
        committer_time: st(7).trim().parse().unwrap_or(0),
        summary: st(8),
    };
    let message = st(9).replace("\r\n", "\n").trim_end().to_string();
    Ok((commit, message))
}

fn diff_files(repo: &Repo, from: &str, to: Option<&str>) -> Result<Vec<FileChange>> {
    let mut cmd = repo.git_ro().args([
        "diff",
        "--raw",
        "--numstat",
        "-z",
        "-M",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        from,
    ]);
    if let Some(to) = to {
        cmd = cmd.arg(to);
    }
    let out = cmd.arg("--").output()?;
    Ok(parse::parse_raw_numstat(&out))
}

/// Untracked and conflicted paths of the work tree.
fn worktree_extras(repo: &Repo, files: &mut Vec<FileChange>) -> Result<()> {
    let status = repo.status(true)?;
    for e in status.files {
        if parse::is_conflict(e.index, e.worktree) {
            match files.iter_mut().find(|f| f.path == e.path) {
                Some(f) => f.kind = ChangeKind::Conflicted,
                None => files.push(FileChange {
                    path: e.path,
                    old_path: None,
                    kind: ChangeKind::Conflicted,
                    additions: None,
                    deletions: None,
                    binary: false,
                    submodule: false,
                }),
            }
        } else if e.index == '?' && !files.iter().any(|f| f.path == e.path) {
            let (additions, binary) = untracked_stats(&repo.root.join(&e.path));
            files.push(FileChange {
                path: e.path,
                old_path: None,
                kind: ChangeKind::Untracked,
                additions,
                deletions: additions.map(|_| 0),
                binary,
                submodule: false,
            });
        }
    }
    Ok(())
}

/// Line count / binary flag of an untracked file (skipped for huge files).
fn untracked_stats(path: &std::path::Path) -> (Option<u32>, bool) {
    const MAX: u64 = 16 * 1024 * 1024;
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() <= MAX => match std::fs::read(path) {
            Ok(c) if parse::is_binary(&c) => (None, true),
            Ok(c) => (Some(parse::count_lines(&c)), false),
            Err(_) => (None, false),
        },
        _ => (None, false),
    }
}

pub(crate) fn details(repo: &Repo, target: &DiffTarget) -> Result<CommitDetails> {
    let (commit, message) = match target {
        DiffTarget::Commit(id) => {
            let (c, m) = read_commit(repo, id)?;
            (Some(c), m)
        }
        DiffTarget::Stash { id, .. } => {
            // The stash commit's message; no `Commit` (it is not a graph row).
            let (_, m) = read_commit(repo, id)?;
            (None, m)
        }
        _ => (None, String::new()),
    };
    let sides = sides(repo, target, commit.as_ref().map(|c| c.parents.as_slice()))?;
    let mut files = diff_files(repo, &sides.from, sides.to.as_deref())?;
    if sides.worktree {
        worktree_extras(repo, &mut files)?;
    }
    if let Some(u) = &sides.untracked_commit {
        let empty = repo.empty_tree()?;
        for mut f in diff_files(repo, &empty, Some(u))? {
            if files.iter().any(|x| x.path == f.path) {
                continue;
            }
            f.kind = ChangeKind::Untracked;
            files.push(f);
        }
    }
    Ok(CommitDetails {
        target: target.clone(),
        commit,
        message,
        files,
    })
}

fn unified(
    repo: &Repo,
    from: &str,
    to: Option<&str>,
    paths: &[&str],
    context_lines: u32,
) -> Result<Vec<u8>> {
    let mut cmd = repo.git_ro().args([
        "diff",
        "--no-color",
        "--no-ext-diff",
        "-M",
        &format!("-U{context_lines}"),
        from,
    ]);
    if let Some(to) = to {
        cmd = cmd.arg(to);
    }
    cmd.arg("--").args(paths).output()
}

/// The old path of `path` if it was renamed between the sides.
fn rename_source(repo: &Repo, from: &str, to: Option<&str>, path: &str) -> Result<Option<String>> {
    let mut cmd = repo
        .git_ro()
        .args(["diff", "--raw", "-z", "-M", "--no-color", from]);
    if let Some(to) = to {
        cmd = cmd.arg(to);
    }
    let out = cmd.arg("--").output()?;
    let mut tokens = split_nul(&out);
    while let Some(tok) = tokens.next() {
        let tok = crate::cmd::s(tok);
        let Some(raw) = tok.trim_start().strip_prefix(':') else {
            continue;
        };
        let status = raw.split_whitespace().nth(4).unwrap_or("");
        if status.starts_with(['R', 'C']) {
            let old = tokens.next().map(crate::cmd::s).unwrap_or_default();
            let new = tokens.next().map(crate::cmd::s).unwrap_or_default();
            if new == path && status.starts_with('R') {
                return Ok(Some(old));
            }
        } else {
            tokens.next();
        }
    }
    Ok(None)
}

pub(crate) fn file_diff(
    repo: &Repo,
    target: &DiffTarget,
    path: &str,
    context_lines: u32,
) -> Result<FileDiff> {
    let sides = sides(repo, target, None)?;
    let (from, to) = (sides.from.as_str(), sides.to.as_deref());
    let out = unified(repo, from, to, &[path], context_lines)?;
    let text_has = |needle: &[u8]| out.windows(needle.len()).any(|w| w == needle);

    if out.is_empty() {
        // Untracked work tree file.
        if sides.worktree && is_untracked(repo, path)? {
            let content = std::fs::read(repo.root.join(path))?;
            return Ok(parse::added_file_diff(path, &content));
        }
        // Untracked file stored in a stash.
        if let Some(u) = &sides.untracked_commit {
            let empty = repo.empty_tree()?;
            let out = unified(repo, &empty, Some(u), &[path], context_lines)?;
            return Ok(parse::parse_unified_diff(&out, path));
        }
        return Ok(parse::parse_unified_diff(&out, path));
    }

    let is_new = text_has(b"\nnew file mode ") || out.starts_with(b"new file mode ");
    if is_new && let Some(old) = rename_source(repo, from, to, path)? {
        let out = unified(repo, from, to, &[&old, path], context_lines)?;
        let mut d = parse::parse_unified_diff(&out, path);
        d.old_path.get_or_insert(old);
        return Ok(d);
    }
    Ok(parse::parse_unified_diff(&out, path))
}

fn is_untracked(repo: &Repo, path: &str) -> Result<bool> {
    if !repo.root.join(path).is_file() {
        return Ok(false);
    }
    let out = repo
        .git_ro()
        .args(["ls-files", "-z", "--", path])
        .output()?;
    Ok(out.is_empty())
}
