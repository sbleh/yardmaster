//! Pull requests of a GitHub repository through the GitHub CLI (`gh api`,
//! REST): the PR list, plus checks and reviews of the open ones. Uses the
//! user's own `gh auth` session; nothing is stored here.

use crate::Repo;
use serde_json::Value;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GithubRepo {
    pub owner: String,
    pub name: String,
}

/// `owner/name` of a GitHub remote URL (https, ssh or scp-like), if it is one.
pub fn github_repo(url: &str) -> Option<GithubRepo> {
    let url = url.trim();
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("http://github.com/"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .or_else(|| url.strip_prefix("git@github.com:"))
        .or_else(|| {
            // https://user@github.com/…
            let (_, after) = url.split_once("@github.com/")?;
            url.starts_with("https://").then_some(after)
        })?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    if owner.is_empty() || name.is_empty() || name.contains('/') {
        return None;
    }
    Some(GithubRepo {
        owner: owner.to_string(),
        name: name.to_string(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Checks {
    /// No checks (or not loaded: closed and merged PRs).
    #[default]
    None,
    Pending,
    Passing,
    Failing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Review {
    #[default]
    None,
    /// Reviewers requested, nobody reviewed yet.
    Requested,
    Approved,
    ChangesRequested,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: PrState,
    /// Head branch name.
    pub branch: String,
    pub head_sha: String,
    /// The PR comes from a fork (its branch is not this repository's).
    pub from_fork: bool,
    pub author: String,
    pub base: String,
    /// Unix seconds.
    pub updated: i64,
    pub checks: Checks,
    pub review: Review,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrError {
    /// The default remote is not on github.com.
    NotGithub,
    /// `gh` is not installed / not on PATH.
    GhMissing,
    /// `gh` ran but failed (not logged in, no access, offline…).
    Failed(String),
}

impl std::fmt::Display for PrError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PrError::NotGithub => write!(f, "the remote is not on GitHub"),
            PrError::GhMissing => write!(f, "the GitHub CLI (gh) is not installed"),
            PrError::Failed(m) => write!(f, "{m}"),
        }
    }
}

/// How many open PRs get their checks and reviews loaded.
const DETAIL_LIMIT: usize = 40;

/// The repository's pull requests (most recently updated first, up to 100),
/// with checks and reviews for the open ones.
pub fn load_pull_requests(repo: &Repo) -> Result<(GithubRepo, Vec<PullRequest>), PrError> {
    let remotes =
        crate::snapshot::load_remotes(repo).map_err(|e| PrError::Failed(e.to_string()))?;
    let remote = remotes
        .iter()
        .find(|r| r.name == "origin")
        .or(remotes.first())
        .ok_or(PrError::NotGithub)?;
    let gh_repo = remote
        .fetch_url
        .as_deref()
        .and_then(github_repo)
        .ok_or(PrError::NotGithub)?;
    let slug = format!("{}/{}", gh_repo.owner, gh_repo.name);
    let list = gh_api(
        repo,
        &format!("repos/{slug}/pulls?state=all&per_page=100&sort=updated&direction=desc"),
    )?;
    let mut prs = parse_pulls(&list, &slug);

    // Checks and reviews of open PRs, a few at a time.
    let open: Vec<usize> = prs
        .iter()
        .enumerate()
        .filter(|(_, p)| matches!(p.state, PrState::Open | PrState::Draft))
        .map(|(i, _)| i)
        .take(DETAIL_LIMIT)
        .collect();
    let requested: Vec<bool> = requested_reviewers(&list, &prs);
    let details: Vec<(usize, Checks, Review)> = std::thread::scope(|s| {
        let handles: Vec<_> = open
            .chunks(open.len().div_ceil(8).max(1))
            .map(|part| {
                let prs = &prs;
                let slug = &slug;
                let requested = &requested;
                s.spawn(move || {
                    part.iter()
                        .map(|&i| {
                            let p = &prs[i];
                            let runs = gh_api(
                                repo,
                                &format!(
                                    "repos/{slug}/commits/{}/check-runs?per_page=100",
                                    p.head_sha
                                ),
                            )
                            .ok();
                            let status = gh_api(
                                repo,
                                &format!("repos/{slug}/commits/{}/status", p.head_sha),
                            )
                            .ok();
                            let reviews = gh_api(
                                repo,
                                &format!("repos/{slug}/pulls/{}/reviews?per_page=100", p.number),
                            )
                            .ok();
                            (
                                i,
                                checks_of(runs.as_ref(), status.as_ref()),
                                review_of(reviews.as_ref(), requested[i]),
                            )
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    for (i, checks, review) in details {
        prs[i].checks = checks;
        prs[i].review = review;
    }
    Ok((gh_repo, prs))
}

/// `gh api <path>` → JSON.
fn gh_api(repo: &Repo, path: &str) -> Result<Value, PrError> {
    let mut cmd = Command::new("gh");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd
        .args(["api", "-H", "Accept: application/vnd.github+json", path])
        .current_dir(repo.root())
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                PrError::GhMissing
            } else {
                PrError::Failed(e.to_string())
            }
        })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let err = if err.is_empty() {
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        } else {
            err
        };
        return Err(PrError::Failed(first_line(&err)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| PrError::Failed(e.to_string()))
}

fn first_line(s: &str) -> String {
    s.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}

/// Parse `GET /repos/{slug}/pulls`.
pub fn parse_pulls(v: &Value, slug: &str) -> Vec<PullRequest> {
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|p| {
            let number = p["number"].as_u64()?;
            let merged = !p["merged_at"].is_null();
            let state = match (
                p["state"].as_str()?,
                merged,
                p["draft"].as_bool() == Some(true),
            ) {
                (_, true, _) => PrState::Merged,
                ("open", _, true) => PrState::Draft,
                ("open", _, false) => PrState::Open,
                _ => PrState::Closed,
            };
            let head_repo = p["head"]["repo"]["full_name"].as_str().unwrap_or_default();
            Some(PullRequest {
                number,
                title: p["title"].as_str().unwrap_or_default().to_string(),
                url: p["html_url"].as_str().unwrap_or_default().to_string(),
                state,
                branch: p["head"]["ref"].as_str().unwrap_or_default().to_string(),
                head_sha: p["head"]["sha"].as_str().unwrap_or_default().to_string(),
                from_fork: !head_repo.is_empty() && !head_repo.eq_ignore_ascii_case(slug),
                author: p["user"]["login"].as_str().unwrap_or_default().to_string(),
                base: p["base"]["ref"].as_str().unwrap_or_default().to_string(),
                updated: p["updated_at"].as_str().and_then(parse_time).unwrap_or(0),
                checks: Checks::None,
                review: Review::None,
            })
        })
        .collect()
}

fn requested_reviewers(list: &Value, prs: &[PullRequest]) -> Vec<bool> {
    prs.iter()
        .map(|p| {
            list.as_array()
                .and_then(|a| a.iter().find(|x| x["number"].as_u64() == Some(p.number)))
                .is_some_and(|x| {
                    x["requested_reviewers"]
                        .as_array()
                        .is_some_and(|r| !r.is_empty())
                        || x["requested_teams"]
                            .as_array()
                            .is_some_and(|r| !r.is_empty())
                })
        })
        .collect()
}

/// Combine check runs (`GET …/check-runs`) and commit statuses
/// (`GET …/status`): any failure fails, anything running is pending.
pub fn checks_of(runs: Option<&Value>, status: Option<&Value>) -> Checks {
    let mut any = false;
    let mut pending = false;
    if let Some(list) = runs.and_then(|r| r["check_runs"].as_array()) {
        for r in list {
            any = true;
            if r["status"].as_str() != Some("completed") {
                pending = true;
                continue;
            }
            if let Some(
                "failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure",
            ) = r["conclusion"].as_str()
            {
                return Checks::Failing;
            }
        }
    }
    if let Some(s) = status
        && s["total_count"].as_u64().unwrap_or(0) > 0
    {
        any = true;
        match s["state"].as_str() {
            Some("failure" | "error") => return Checks::Failing,
            Some("pending") => pending = true,
            _ => {}
        }
    }
    match (any, pending) {
        (false, _) => Checks::None,
        (true, true) => Checks::Pending,
        (true, false) => Checks::Passing,
    }
}

/// Latest review per reviewer (`GET …/reviews`, oldest first).
pub fn review_of(reviews: Option<&Value>, requested: bool) -> Review {
    let mut latest: Vec<(&str, &str)> = Vec::new();
    if let Some(list) = reviews.and_then(Value::as_array) {
        for r in list {
            let (Some(user), Some(state)) = (r["user"]["login"].as_str(), r["state"].as_str())
            else {
                continue;
            };
            if !matches!(state, "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED") {
                continue; // comments don't change the decision
            }
            match latest.iter_mut().find(|(u, _)| *u == user) {
                Some(e) => e.1 = state,
                None => latest.push((user, state)),
            }
        }
    }
    if latest.iter().any(|(_, s)| *s == "CHANGES_REQUESTED") {
        Review::ChangesRequested
    } else if latest.iter().any(|(_, s)| *s == "APPROVED") {
        Review::Approved
    } else if requested {
        Review::Requested
    } else {
        Review::None
    }
}

/// `2026-12-17T14:09:44Z` → unix seconds.
pub fn parse_time(s: &str) -> Option<i64> {
    let s = s.trim_end_matches('Z');
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>());
    let (y, m, day) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let mut t = time
        .split(':')
        .map(|x| x.split('.').next().unwrap_or("0").parse::<i64>());
    let (hh, mm, ss) = (
        t.next()?.ok()?,
        t.next()?.ok()?,
        t.next().unwrap_or(Ok(0)).ok()?,
    );
    // Days from civil (Howard Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// The `gh` user's login (for "my branches"), if gh is set up.
pub fn current_login(repo: &Repo) -> Option<String> {
    gh_api(repo, "user")
        .ok()?
        .get("login")?
        .as_str()
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn remote_urls() {
        let want = Some(GithubRepo {
            owner: "acme".into(),
            name: "acme-web".into(),
        });
        for u in [
            "https://github.com/acme/acme-web.git",
            "https://github.com/acme/acme-web",
            "git@github.com:acme/acme-web.git",
            "ssh://git@github.com/acme/acme-web.git",
            "https://token@github.com/acme/acme-web.git",
        ] {
            assert_eq!(github_repo(u), want, "{u}");
        }
        assert_eq!(github_repo("https://gitlab.com/a/b.git"), None);
        assert_eq!(github_repo("../remote-app"), None);
    }

    #[test]
    fn time() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2026-12-17T14:09:44Z"), Some(1_797_516_584));
    }

    #[test]
    fn pulls_checks_reviews() {
        let list = json!([
            {"number": 466, "title": "Help scroll", "html_url": "u466", "state": "open", "draft": false,
             "merged_at": null, "head": {"ref": "alice/help", "sha": "aaa", "repo": {"full_name": "o/r"}},
             "base": {"ref": "dev"}, "user": {"login": "alice"}, "updated_at": "2026-12-17T14:09:44Z",
             "requested_reviewers": [{"login": "bob"}]},
            {"number": 465, "title": "WIP", "html_url": "u465", "state": "open", "draft": true,
             "merged_at": null, "head": {"ref": "bob/wip", "sha": "bbb", "repo": {"full_name": "fork/r"}},
             "base": {"ref": "dev"}, "user": {"login": "bob"}, "updated_at": "2026-12-16T10:00:00Z"},
            {"number": 400, "state": "closed", "merged_at": "2026-12-01T00:00:00Z",
             "head": {"ref": "old", "sha": "ccc", "repo": null}, "user": {"login": "x"}},
            {"number": 399, "state": "closed", "merged_at": null,
             "head": {"ref": "dropped", "sha": "ddd"}, "user": {"login": "x"}}
        ]);
        let prs = parse_pulls(&list, "o/r");
        let states: Vec<PrState> = prs.iter().map(|p| p.state).collect();
        assert_eq!(
            states,
            [
                PrState::Open,
                PrState::Draft,
                PrState::Merged,
                PrState::Closed
            ]
        );
        assert!(!prs[0].from_fork && prs[1].from_fork);
        assert_eq!(prs[0].branch, "alice/help");
        assert_eq!(
            requested_reviewers(&list, &prs),
            [true, false, false, false]
        );

        let runs = |v: Value| checks_of(Some(&json!({ "check_runs": v })), None);
        assert_eq!(runs(json!([])), Checks::None);
        assert_eq!(
            runs(json!([{"status": "completed", "conclusion": "success"},
                        {"status": "completed", "conclusion": "skipped"}])),
            Checks::Passing
        );
        assert_eq!(
            runs(
                json!([{"status": "in_progress"}, {"status": "completed", "conclusion": "success"}])
            ),
            Checks::Pending
        );
        assert_eq!(
            runs(
                json!([{"status": "in_progress"}, {"status": "completed", "conclusion": "failure"}])
            ),
            Checks::Failing
        );
        assert_eq!(
            checks_of(None, Some(&json!({"state": "failure", "total_count": 1}))),
            Checks::Failing
        );

        let rv = |v: Value, req| review_of(Some(&v), req);
        assert_eq!(rv(json!([]), true), Review::Requested);
        assert_eq!(rv(json!([]), false), Review::None);
        assert_eq!(
            rv(
                json!([{"user": {"login": "a"}, "state": "CHANGES_REQUESTED"},
                      {"user": {"login": "a"}, "state": "APPROVED"}]),
                false
            ),
            Review::Approved
        );
        assert_eq!(
            rv(
                json!([{"user": {"login": "a"}, "state": "APPROVED"},
                      {"user": {"login": "b"}, "state": "CHANGES_REQUESTED"},
                      {"user": {"login": "c"}, "state": "COMMENTED"}]),
                false
            ),
            Review::ChangesRequested
        );
    }
}
