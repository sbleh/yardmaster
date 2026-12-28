//! Branch board: one card per branch with where it stands against the
//! repository's base branch (usually the default branch, e.g. `origin/dev`).
//!
//! A branch that exists locally and on the default remote is one card; its
//! tip is the remote's (what the team sees), the local copy's sync state is
//! reported separately.

use crate::{Repo, Result};
use std::collections::BTreeMap;
use ym_core::Oid;

/// One side (local branch or remote-tracking branch) of a card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchSide {
    pub full_ref: String,
    pub tip: Oid,
}

/// Local branch versus its upstream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sync {
    /// Local commits not pushed.
    pub ahead: u32,
    /// Upstream commits not pulled.
    pub behind: u32,
    /// The upstream is configured but gone (deleted on the remote).
    pub gone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchCard {
    /// Branch name without the remote (`alice/help-scroll`).
    pub name: String,
    pub local: Option<BranchSide>,
    /// `<default remote>/<name>`.
    pub remote: Option<BranchSide>,
    /// Upstream state of the local branch, if it has an upstream.
    pub sync: Option<Sync>,
    /// The card's tip: the remote's if it exists, else the local one.
    pub tip: Oid,
    /// Committer time of the tip (unix seconds).
    pub time: i64,
    pub author: String,
    pub author_email: String,
    pub subject: String,
    /// Commits on the branch that the base doesn't have (`None`: unknown).
    pub ahead: Option<u32>,
    /// Base commits the branch doesn't have.
    pub behind: Option<u32>,
    /// Checked out in this working tree.
    pub is_head: bool,
}

impl BranchCard {
    /// The ref to check out or show: local if present, else the remote one.
    pub fn primary_ref(&self) -> &str {
        self.local
            .as_ref()
            .or(self.remote.as_ref())
            .map(|s| s.full_ref.as_str())
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoardData {
    /// Short name of the ref compared against (`origin/dev`), if it exists.
    pub base_ref: Option<String>,
    /// The base branch's name (`dev`).
    pub base: String,
    /// The default remote (`origin`), if any.
    pub remote: Option<String>,
    /// Every branch, the base included, newest tip first.
    pub cards: Vec<BranchCard>,
}

struct RawBranch {
    full_ref: String,
    tip: Oid,
    time: i64,
    author: String,
    email: String,
    subject: String,
    upstream: String,
    track: String,
    symref: bool,
}

const FORMAT: &str = "--format=%(refname)%00%(objectname)%00%(committerdate:unix)%00%(authorname)%00%(authoremail)%00%(subject)%00%(upstream)%00%(upstream:track,nobracket)%00%(symref)";

/// Load the board of `repo`, comparing every branch against `base`
/// (a branch name: `<remote>/<base>` is used if it exists, else the local
/// branch).
pub fn load(repo: &Repo, base: &str) -> Result<BoardData> {
    let out = repo
        .git_ro()
        .args(["for-each-ref", FORMAT, "refs/heads", "refs/remotes"])
        .output()?;
    let text = String::from_utf8_lossy(&out);
    let raw: Vec<RawBranch> = crate::cmd::lines(&text)
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\0').collect();
            if f.len() < 9 {
                return None;
            }
            Some(RawBranch {
                full_ref: f[0].to_string(),
                tip: f[1].to_string(),
                time: f[2].parse().unwrap_or(0),
                author: f[3].to_string(),
                email: f[4].trim_matches(['<', '>']).to_string(),
                subject: f[5].to_string(),
                upstream: f[6].to_string(),
                track: f[7].to_string(),
                symref: !f[8].is_empty(),
            })
        })
        .collect();

    let remotes = crate::snapshot::load_remotes(repo)?;
    let remote = remotes
        .iter()
        .find(|r| r.name == "origin")
        .or(remotes.first())
        .map(|r| r.name.clone());
    let head = crate::snapshot::read_head(repo)?;
    let head_branch = head.branch_name().map(str::to_string);

    // Group local + default-remote branches by name.
    let mut by_name: BTreeMap<String, (Option<&RawBranch>, Option<&RawBranch>)> = BTreeMap::new();
    let remote_prefix = remote.as_ref().map(|r| format!("refs/remotes/{r}/"));
    for r in raw.iter().filter(|r| !r.symref) {
        if let Some(n) = r.full_ref.strip_prefix("refs/heads/") {
            by_name.entry(n.to_string()).or_default().0 = Some(r);
        } else if let Some(n) = remote_prefix
            .as_deref()
            .and_then(|p| r.full_ref.strip_prefix(p))
            && n != "HEAD"
        {
            by_name.entry(n.to_string()).or_default().1 = Some(r);
        }
    }

    let base_ref = match (&remote, by_name.get(base)) {
        (Some(rm), Some((_, Some(_)))) => Some(format!("{rm}/{base}")),
        (_, Some((Some(_), _))) => Some(base.to_string()),
        _ => None,
    };

    let mut cards: Vec<BranchCard> = by_name
        .into_iter()
        .map(|(name, (local, remote_b))| {
            let main = remote_b.or(local).expect("one side exists");
            let sync = local
                .filter(|l| !l.upstream.is_empty())
                .map(|l| parse_track(&l.track));
            BranchCard {
                is_head: head_branch.as_deref() == Some(name.as_str()),
                local: local.map(|l| BranchSide {
                    full_ref: l.full_ref.clone(),
                    tip: l.tip.clone(),
                }),
                remote: remote_b.map(|r| BranchSide {
                    full_ref: r.full_ref.clone(),
                    tip: r.tip.clone(),
                }),
                sync,
                tip: main.tip.clone(),
                time: main.time,
                author: main.author.clone(),
                author_email: main.email.clone(),
                subject: main.subject.clone(),
                ahead: None,
                behind: None,
                name,
            }
        })
        .collect();

    if let Some(base_ref) = &base_ref {
        let tips: Vec<String> = cards
            .iter()
            .map(|c| {
                c.remote
                    .as_ref()
                    .or(c.local.as_ref())
                    .map(|s| s.full_ref.clone())
                    .unwrap_or_default()
            })
            .collect();
        let counts = ahead_behind(repo, base_ref, &tips);
        for (card, ab) in cards.iter_mut().zip(counts) {
            if let Some((a, b)) = ab {
                card.ahead = Some(a);
                card.behind = Some(b);
            }
        }
    }
    cards.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.name.cmp(&b.name)));
    Ok(BoardData {
        base_ref,
        base: base.to_string(),
        remote,
        cards,
    })
}

/// `git config user.name` and `user.email` (either may be unset).
pub fn user_identity(repo: &Repo) -> (Option<String>, Option<String>) {
    let get = |key: &str| {
        repo.git_ro()
            .args(["config", "--get", key])
            .output_string()
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    (get("user.name"), get("user.email"))
}

/// `"ahead 2, behind 1"`, `"behind 3"`, `"gone"`, `""`.
fn parse_track(track: &str) -> Sync {
    let mut s = Sync::default();
    for part in track.split(',').map(str::trim) {
        if part == "gone" {
            s.gone = true;
        } else if let Some(n) = part.strip_prefix("ahead ") {
            s.ahead = n.parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            s.behind = n.parse().unwrap_or(0);
        }
    }
    s
}

/// (ahead, behind) of each full ref against `base`: one `for-each-ref`
/// with `%(ahead-behind:…)` (git 2.41+), else `rev-list --count` per ref
/// on a few threads.
fn ahead_behind(repo: &Repo, base: &str, refs: &[String]) -> Vec<Option<(u32, u32)>> {
    if let Some(v) = ahead_behind_batch(repo, base, refs) {
        return v;
    }
    ahead_behind_per_ref(repo, base, refs)
}

/// The fallback of [`ahead_behind`] for git before 2.41 (public for tests).
#[doc(hidden)]
pub fn ahead_behind_per_ref(repo: &Repo, base: &str, refs: &[String]) -> Vec<Option<(u32, u32)>> {
    let threads = 8.min(refs.len().max(1));
    let chunk = refs.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let handles: Vec<_> = refs
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    part.iter()
                        .map(|r| {
                            let out = repo
                                .git_ro()
                                .args(["rev-list", "--left-right", "--count"])
                                .arg(format!("{base}...{r}"))
                                .arg("--")
                                .output_string()
                                .ok()?;
                            let mut it = out.split_whitespace();
                            let behind = it.next()?.parse().ok()?;
                            let ahead = it.next()?.parse().ok()?;
                            Some((ahead, behind))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    })
}

fn ahead_behind_batch(repo: &Repo, base: &str, refs: &[String]) -> Option<Vec<Option<(u32, u32)>>> {
    let out = repo
        .git_ro()
        .arg("for-each-ref")
        .arg(format!("--format=%(refname)%00%(ahead-behind:{base})"))
        .args(["refs/heads", "refs/remotes"])
        .output_raw()
        .ok()?;
    if !out.success {
        return None; // git < 2.41
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let map: BTreeMap<&str, (u32, u32)> = crate::cmd::lines(&text)
        .filter_map(|l| {
            let (name, ab) = l.split_once('\0')?;
            let mut it = ab.split_whitespace();
            Some((name, (it.next()?.parse().ok()?, it.next()?.parse().ok()?)))
        })
        .collect();
    Some(refs.iter().map(|r| map.get(r.as_str()).copied()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track() {
        assert_eq!(parse_track(""), Sync::default());
        assert_eq!(
            parse_track("ahead 2, behind 1"),
            Sync {
                ahead: 2,
                behind: 1,
                gone: false
            }
        );
        assert!(parse_track("gone").gone);
    }
}
