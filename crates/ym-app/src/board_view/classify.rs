//! Which column a branch card goes to, and the filters of the board. Pure
//! functions over the loaded data (no GPUI), so the rules are unit-tested.

use ym_core::RefPatterns;
use ym_git::board::{BoardData, BranchCard};
use ym_git::github::{PrState, PullRequest};

/// The board's columns, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Column {
    /// Recent commits, no open PR yet (drafts count as active).
    Active,
    /// An open, non-draft pull request.
    Review,
    /// Nothing new for longer than the stale limit, or the PR was closed.
    Stale,
    /// Everything is in the base already (or the PR was merged).
    Merged,
}

impl Column {
    pub const ALL: [Column; 4] = [
        Column::Active,
        Column::Review,
        Column::Stale,
        Column::Merged,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Column::Active => "Active",
            Column::Review => "In review",
            Column::Stale => "Stale",
            Column::Merged => "Merged",
        }
    }

    pub fn hint(self, base: &str, stale_days: u32) -> String {
        match self {
            Column::Active => {
                format!("Commits in the last {stale_days} days, no pull request open for review")
            }
            Column::Review => "An open pull request (drafts stay in Active)".into(),
            Column::Stale => {
                format!("No new commits for {stale_days}+ days, or the pull request was closed")
            }
            Column::Merged => {
                format!("Nothing beyond {base}, or the pull request was merged: safe to delete")
            }
        }
    }
}

/// The PR of `branch`: an open one if any, else the most recently updated.
/// PRs from forks are ignored (their branch is someone else's).
pub fn pr_for<'a>(branch: &str, prs: &'a [PullRequest]) -> Option<&'a PullRequest> {
    prs.iter()
        .filter(|p| !p.from_fork && p.branch == branch)
        .min_by_key(|p| {
            let open = matches!(p.state, PrState::Open | PrState::Draft);
            (!open, -p.updated)
        })
}

pub fn column(card: &BranchCard, pr: Option<&PullRequest>, now: i64, stale_days: u32) -> Column {
    let stale = now - card.time > i64::from(stale_days) * 86_400;
    match pr.map(|p| p.state) {
        Some(PrState::Open) => return Column::Review,
        Some(PrState::Merged) => return Column::Merged,
        Some(PrState::Closed) => {
            return if card.ahead == Some(0) {
                Column::Merged
            } else {
                Column::Stale
            };
        }
        Some(PrState::Draft) | None => {}
    }
    if card.ahead == Some(0) {
        Column::Merged
    } else if stale {
        Column::Stale
    } else {
        Column::Active
    }
}

/// Prefixes that name the kind of work or the agent that made the branch,
/// not a person.
const NOT_OWNERS: &[&str] = &[
    "feature",
    "features",
    "feat",
    "fix",
    "fixes",
    "bugfix",
    "hotfix",
    "release",
    "releases",
    "chore",
    "topic",
    "docs",
    "doc",
    "refactor",
    "test",
    "tests",
    "ci",
    "build",
    "perf",
    "style",
    "revert",
    "wip",
    "experiment",
    "exp",
    "spike",
    "deps",
    "dependabot",
    "renovate",
    "bot",
    "claude",
    "cursor",
    "codex",
    "copilot",
    "devin",
    "agent",
    "agents",
    "ai",
    "jules",
    "gh-readonly-queue",
    "users",
    "user",
];

/// `bob` of `bob/fix-x` (branch names prefixed with their owner); not
/// for `feature/…`, `claude/…` and the like.
pub fn name_prefix(branch: &str) -> Option<&str> {
    let (p, rest) = branch.split_once('/')?;
    (!p.is_empty() && !rest.is_empty() && !NOT_OWNERS.iter().any(|n| n.eq_ignore_ascii_case(p)))
        .then_some(p)
}

/// Who the branch belongs to. With agents writing the commits, the tip's
/// author is often "Claude" or a bot, so a human signal wins: the PR's
/// author, else the owner prefix of the branch name, else the tip author.
pub fn owner(card: &BranchCard, pr: Option<&PullRequest>) -> String {
    match pr {
        Some(p) if !p.author.is_empty() => p.author.clone(),
        _ => name_prefix(&card.name)
            .map(str::to_string)
            .unwrap_or_else(|| card.author.clone()),
    }
}

/// The current user, for "only mine".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Me {
    pub name: Option<String>,
    pub email: Option<String>,
    pub login: Option<String>,
}

impl Me {
    pub fn is_known(&self) -> bool {
        self.name.is_some() || self.email.is_some() || self.login.is_some()
    }

    pub fn owns(&self, card: &BranchCard, pr: Option<&PullRequest>) -> bool {
        let eq =
            |a: &Option<String>, b: &str| a.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(b));
        let first_name = self
            .name
            .as_deref()
            .and_then(|n| n.split_whitespace().next())
            .map(str::to_string);
        let prefix_mine =
            name_prefix(&card.name).is_some_and(|p| eq(&self.login, p) || eq(&first_name, p));
        match pr {
            Some(p) => eq(&self.login, &p.author),
            None => {
                prefix_mine || eq(&self.email, &card.author_email) || eq(&self.name, &card.author)
            }
        }
    }
}

/// A card placed on the board.
#[derive(Clone, Debug)]
pub struct Placed<'a> {
    pub card: &'a BranchCard,
    pub pr: Option<&'a PullRequest>,
    pub column: Column,
}

/// The board laid out: long-lived branches (base + pinned, in pin order)
/// and the columns, each newest first.
#[derive(Clone, Debug, Default)]
pub struct Layout<'a> {
    pub long_lived: Vec<Placed<'a>>,
    pub columns: Vec<(Column, Vec<Placed<'a>>)>,
    /// Cards hidden by "only mine" / patterns.
    pub hidden: usize,
}

pub struct Filters<'a> {
    pub long_lived: &'a [String],
    pub patterns: Option<&'a RefPatterns>,
    pub only_mine: Option<&'a Me>,
    pub show_merged: bool,
    pub stale_days: u32,
    pub now: i64,
}

pub fn layout<'a>(data: &'a BoardData, prs: &'a [PullRequest], f: &Filters) -> Layout<'a> {
    let mut out = Layout::default();
    let mut cols: Vec<(Column, Vec<Placed>)> = Column::ALL
        .iter()
        .filter(|c| f.show_merged || **c != Column::Merged)
        .map(|c| (*c, Vec::new()))
        .collect();
    let mut long: Vec<(usize, Placed)> = Vec::new();
    for card in &data.cards {
        let pr = pr_for(&card.name, prs);
        let column = column(card, pr, f.now, f.stale_days);
        let placed = Placed { card, pr, column };
        let rank = if card.name == data.base {
            Some(0)
        } else {
            f.long_lived
                .iter()
                .position(|n| *n == card.name)
                .map(|i| i + 1)
        };
        if let Some(rank) = rank {
            long.push((rank, placed));
            continue;
        }
        let shown = f
            .patterns
            .is_none_or(|p| card.is_head || p.matches(&card.name, data.remote.as_deref()))
            && f.only_mine
                .is_none_or(|me| card.is_head || me.owns(card, pr));
        if !shown {
            out.hidden += 1;
            continue;
        }
        if let Some((_, list)) = cols.iter_mut().find(|(c, _)| *c == column) {
            list.push(placed);
        }
    }
    long.sort_by_key(|(r, _)| *r);
    out.long_lived = long.into_iter().map(|(_, p)| p).collect();
    for (c, list) in &mut cols {
        if *c == Column::Review {
            // Most recent PR activity first.
            list.sort_by_key(|p| -p.pr.map_or(p.card.time, |pr| pr.updated.max(p.card.time)));
        }
    }
    out.columns = cols;
    out
}

/// Two-letter initials of a name / login for the avatar.
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == '.')
        .filter(|w| !w.is_empty())
        .collect();
    let mut s: String = match words.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(2).collect(),
        [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
    };
    s = s.to_uppercase();
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use ym_git::board::BranchSide;
    use ym_git::github::{Checks, Review};

    const DAY: i64 = 86_400;
    const NOW: i64 = 1_800_000_000;

    fn card(name: &str, age_days: i64, ahead: u32) -> BranchCard {
        BranchCard {
            name: name.into(),
            local: None,
            remote: Some(BranchSide {
                full_ref: format!("refs/remotes/origin/{name}"),
                tip: format!("{name}-tip"),
            }),
            sync: None,
            tip: format!("{name}-tip"),
            time: NOW - age_days * DAY,
            author: "Ada Lovelace".into(),
            author_email: "ada@x".into(),
            subject: "s".into(),
            ahead: Some(ahead),
            behind: Some(0),
            is_head: false,
        }
    }

    fn pr(branch: &str, state: PrState, updated: i64) -> PullRequest {
        PullRequest {
            number: 1,
            title: String::new(),
            url: String::new(),
            state,
            branch: branch.into(),
            head_sha: String::new(),
            from_fork: false,
            author: "ada".into(),
            base: "dev".into(),
            updated,
            checks: Checks::None,
            review: Review::None,
        }
    }

    #[test]
    fn columns() {
        let col = |c: &BranchCard, p: Option<PullRequest>| column(c, p.as_ref(), NOW, 14);
        assert_eq!(col(&card("a", 1, 3), None), Column::Active);
        assert_eq!(col(&card("a", 30, 3), None), Column::Stale);
        assert_eq!(col(&card("a", 1, 0), None), Column::Merged);
        assert_eq!(
            col(&card("a", 30, 3), Some(pr("a", PrState::Open, NOW))),
            Column::Review
        );
        // Drafts follow age.
        assert_eq!(
            col(&card("a", 1, 3), Some(pr("a", PrState::Draft, NOW))),
            Column::Active
        );
        assert_eq!(
            col(&card("a", 30, 3), Some(pr("a", PrState::Draft, NOW))),
            Column::Stale
        );
        // Squash-merged: commits remain "ahead", the PR says merged.
        assert_eq!(
            col(&card("a", 1, 3), Some(pr("a", PrState::Merged, NOW))),
            Column::Merged
        );
        assert_eq!(
            col(&card("a", 1, 3), Some(pr("a", PrState::Closed, NOW))),
            Column::Stale
        );
    }

    #[test]
    fn pr_choice_prefers_open_then_recent() {
        let mut fork = pr("a", PrState::Open, NOW);
        fork.from_fork = true;
        let prs = vec![
            pr("a", PrState::Closed, NOW),
            fork,
            pr("a", PrState::Merged, NOW - 10),
            pr("b", PrState::Open, NOW),
        ];
        assert_eq!(pr_for("a", &prs).unwrap().state, PrState::Closed);
        let mut prs = prs;
        prs.push(pr("a", PrState::Draft, NOW - 100));
        assert_eq!(pr_for("a", &prs).unwrap().state, PrState::Draft);
        assert!(pr_for("c", &prs).is_none());
    }

    #[test]
    fn layout_long_lived_filters_and_mine() {
        let mut head = card("scratch", 100, 2);
        head.is_head = true;
        let mut other = card("bob/x", 1, 2);
        other.author = "Bob".into();
        other.author_email = "bob@x".into();
        let data = BoardData {
            base_ref: Some("origin/dev".into()),
            base: "dev".into(),
            remote: Some("origin".into()),
            cards: vec![
                card("alice/a", 1, 2),
                other,
                card("dev", 0, 0),
                card("master", 2, 5),
                card("old", 40, 1),
                card("done", 3, 0),
                head,
            ],
        };
        let long = vec!["master".to_string(), "dev".to_string()];
        let me = Me {
            email: Some("ADA@x".into()),
            ..Default::default()
        };
        let f = Filters {
            long_lived: &long,
            patterns: None,
            only_mine: None,
            show_merged: true,
            stale_days: 14,
            now: NOW,
        };
        let l = layout(&data, &[], &f);
        fn names(v: &[Placed]) -> Vec<String> {
            v.iter().map(|p| p.card.name.clone()).collect()
        }
        assert_eq!(names(&l.long_lived), ["dev", "master"], "base first");
        fn col(l: &Layout, c: Column) -> Vec<String> {
            names(&l.columns.iter().find(|(x, _)| *x == c).unwrap().1)
        }
        assert_eq!(col(&l, Column::Active), ["alice/a", "bob/x"]);
        assert_eq!(col(&l, Column::Stale), ["old", "scratch"]);
        assert_eq!(col(&l, Column::Merged), ["done"]);

        let mine = layout(
            &data,
            &[],
            &Filters {
                only_mine: Some(&me),
                ..f
            },
        );
        assert_eq!(col(&mine, Column::Active), ["alice/a"]);
        // By the branch prefix: a first name or the GitHub login.
        let bob = Me {
            name: Some("Bob Jones".into()),
            ..Default::default()
        };
        let by_prefix = layout(
            &data,
            &[],
            &Filters {
                only_mine: Some(&bob),
                ..f
            },
        );
        assert_eq!(col(&by_prefix, Column::Active), ["bob/x"]);
        assert_eq!(owner(&card("bob/x", 1, 1), None), "bob");
        assert_eq!(owner(&card("tablet-rework", 1, 1), None), "Ada Lovelace");
        assert_eq!(owner(&card("feature/login", 1, 1), None), "Ada Lovelace");
        assert_eq!(owner(&card("claude/fix-x", 1, 1), None), "Ada Lovelace");
        assert_eq!(mine.hidden, 1);
        // The checked-out branch always shows.
        assert!(col(&mine, Column::Stale).contains(&"scratch".to_string()));

        let pats = RefPatterns {
            rules: vec!["bob/*".into()],
            always: vec![],
            exclude: true,
        };
        let hide = layout(
            &data,
            &[],
            &Filters {
                patterns: Some(&pats),
                show_merged: false,
                ..f
            },
        );
        assert_eq!(col(&hide, Column::Active), ["alice/a"]);
        assert!(hide.columns.iter().all(|(c, _)| *c != Column::Merged));
    }

    #[test]
    fn avatar_initials() {
        assert_eq!(initials("Alice Smith"), "AS");
        assert_eq!(initials("carolina"), "CA");
        assert_eq!(initials("github-actions[bot]"), "GA");
        assert_eq!(initials(""), "?");
    }
}
