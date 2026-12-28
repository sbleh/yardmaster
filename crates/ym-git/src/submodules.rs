//! Submodule state and the commits that move submodule pointers.

use crate::cmd::{GitCommand, s, split_nul};
use crate::{Repo, Result, parse};
use std::collections::BTreeMap;
use ym_core::*;

/// All submodules declared in `.gitmodules`, with their current state.
pub(crate) fn load(repo: &Repo) -> Result<Vec<SubmoduleInfo>> {
    if !repo.root.join(".gitmodules").is_file() {
        return Ok(Vec::new());
    }
    let out = repo
        .git_ro()
        .args(["config", "-z", "--file", ".gitmodules", "--list"])
        .output()?;
    let declared = parse::parse_gitmodules_config(&out);
    if declared.is_empty() {
        return Ok(Vec::new());
    }
    let recorded = recorded_commits(repo, declared.iter().map(|(_, p, _)| p.as_str()))?;

    let infos = std::thread::scope(|scope| {
        let handles: Vec<_> = declared
            .into_iter()
            .map(|(name, path, url)| {
                let recorded = recorded.get(&path).cloned();
                scope.spawn(move || inspect(repo, name, path, url, recorded))
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .collect::<Vec<_>>()
    });
    Ok(infos)
}

/// Gitlink commits recorded in HEAD for `paths`.
fn recorded_commits<'a>(
    repo: &Repo,
    paths: impl Iterator<Item = &'a str>,
) -> Result<BTreeMap<String, Oid>> {
    let out = repo
        .git_ro()
        .args(["ls-tree", "-z", "HEAD", "--"])
        .args(paths)
        .output_raw()?;
    let mut map = BTreeMap::new();
    if !out.success {
        // Unborn HEAD: nothing recorded yet.
        return Ok(map);
    }
    for tok in split_nul(&out.stdout) {
        // "160000 commit <oid>\t<path>"
        let tok = s(tok);
        let Some((meta, path)) = tok.split_once('\t') else {
            continue;
        };
        let f: Vec<&str> = meta.split_whitespace().collect();
        if f.len() == 3 && f[0] == "160000" {
            map.insert(path.to_string(), f[2].to_string());
        }
    }
    Ok(map)
}

fn inspect(
    repo: &Repo,
    name: String,
    path: String,
    url: Option<String>,
    recorded: Option<Oid>,
) -> SubmoduleInfo {
    let abs_path = repo.root.join(&path);
    let initialized = abs_path.join(".git").exists();
    let mut info = SubmoduleInfo {
        name,
        path,
        abs_path,
        url,
        recorded,
        checked_out: None,
        branch: None,
        initialized,
        dirty: false,
        out_of_sync: false,
    };
    if !initialized {
        return info;
    }
    // One call yields the checked-out commit, the branch and dirtiness.
    let out = GitCommand::new(&info.abs_path)
        .read_only()
        .args([
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=normal",
        ])
        .output();
    match out {
        Ok(out) => {
            for tok in split_nul(&out) {
                let tok = s(tok);
                if let Some(oid) = tok.strip_prefix("# branch.oid ") {
                    if oid != "(initial)" {
                        info.checked_out = Some(oid.trim().to_string());
                    }
                } else if let Some(head) = tok.strip_prefix("# branch.head ") {
                    if head != "(detached)" {
                        info.branch = Some(head.trim().to_string());
                    }
                } else if !tok.starts_with('#') && !tok.is_empty() {
                    // Rename records ("2 ...") are followed by their original
                    // path as a separate token; either way the tree is dirty.
                    info.dirty = true;
                }
            }
        }
        Err(e) => log::warn!("status of submodule {} failed: {e}", info.path),
    }
    info.out_of_sync = match (&info.recorded, &info.checked_out) {
        (Some(r), Some(c)) => r != c,
        _ => false,
    };
    info
}

/// Which of `commits` change one of the submodule `paths` (compared with
/// their first parent).
pub(crate) fn updates(
    repo: &Repo,
    commits: &[Commit],
    paths: &[&str],
) -> Result<BTreeMap<Oid, Vec<String>>> {
    let mut stdin = Vec::with_capacity(commits.len() * 41);
    for c in commits {
        stdin.extend_from_slice(c.id.as_bytes());
        stdin.push(b'\n');
    }
    let out = repo
        .git_ro()
        .args([
            "diff-tree",
            "--stdin",
            "-r",
            "-z",
            "--root",
            "--raw",
            "--no-renames",
            "--diff-merges=first-parent",
            "--",
        ])
        .args(paths)
        .stdin(stdin)
        .output()?;
    Ok(parse_updates(&out))
}

fn parse_updates(out: &[u8]) -> BTreeMap<Oid, Vec<String>> {
    let mut map: BTreeMap<Oid, Vec<String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut tokens = split_nul(out);
    while let Some(tok) = tokens.next() {
        let tok = s(tok);
        let tok = tok.trim();
        if let Some(raw) = tok.strip_prefix(':') {
            let path = tokens.next().map(s).unwrap_or_default();
            let modes: Vec<&str> = raw.split_whitespace().take(2).collect();
            if !modes.contains(&"160000") {
                continue;
            }
            if let Some(c) = &current {
                let v = map.entry(c.clone()).or_default();
                if !v.contains(&path) {
                    v.push(path);
                }
            }
        } else if !tok.is_empty() && tok.bytes().all(|b| b.is_ascii_hexdigit()) {
            current = Some(tok.to_string());
        }
    }
    map
}

#[cfg(test)]
mod tests {
    #[test]
    fn parse_updates() {
        let out = b"aaaa\0:160000 160000 1 2 M\0libs/ui\0bbbb\0:000000 160000 0 3 A\0libs/x\0:100644 100644 1 2 M\0libs/x2\0";
        let m = super::parse_updates(out);
        assert_eq!(m["aaaa"], vec!["libs/ui"]);
        assert_eq!(m["bbbb"], vec!["libs/x"]);
    }
}
