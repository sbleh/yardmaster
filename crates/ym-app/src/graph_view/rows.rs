//! Display rows: turns a `RepoSnapshot` into the rows the table shows
//! (uncommitted row + commits + stash pseudo-rows) and lays out the graph.
//!
//! Pure and `Send`: [`build`] runs on the background executor whenever the
//! snapshot changes, never on the UI thread for large histories.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::SharedString;
use ym_core::*;
use ym_graph::{GraphLayout, GraphRow, LayoutOptions, RowKind as GraphRowKind};

/// Stable identity of a row across refreshes (used to keep the selection).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowKey {
    Uncommitted,
    Commit(Oid),
    Stash(Oid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Uncommitted,
    Commit,
    Stash,
}

/// A reference badge shown before the subject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefBadge {
    /// Local branch, optionally combined with remote branches of the same
    /// name on the same commit (`remotes` holds the remote names).
    Local {
        name: SharedString,
        is_head: bool,
        remotes: Vec<SharedString>,
    },
    Remote {
        /// Short name incl. remote, e.g. `origin/dev`.
        name: SharedString,
        remote: SharedString,
    },
    Tag {
        name: SharedString,
        annotated: bool,
    },
    Stash {
        /// `stash@{n}`.
        selector: SharedString,
        index: usize,
    },
}

impl RefBadge {
    pub fn label(&self) -> SharedString {
        match self {
            RefBadge::Local { name, .. }
            | RefBadge::Remote { name, .. }
            | RefBadge::Tag { name, .. } => name.clone(),
            RefBadge::Stash { selector, .. } => selector.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DisplayRow {
    pub kind: RowKind,
    /// Commit id; stash commit id for stash rows; empty for the uncommitted row.
    pub id: Oid,
    pub short_id: SharedString,
    pub parents: Vec<Oid>,
    pub subject: SharedString,
    pub author: SharedString,
    pub author_email: SharedString,
    /// Unix seconds (author or committer time per settings; now for uncommitted).
    pub time: i64,
    pub refs: Vec<RefBadge>,
    pub is_merge: bool,
    /// Submodule paths whose pointer this commit moves.
    pub submodules: Vec<SharedString>,
    /// For stash rows.
    pub stash: Option<Stash>,
    /// Number of changed paths (uncommitted row).
    pub changed_paths: usize,
}

impl DisplayRow {
    pub fn key(&self) -> RowKey {
        match self.kind {
            RowKind::Uncommitted => RowKey::Uncommitted,
            RowKind::Commit => RowKey::Commit(self.id.clone()),
            RowKind::Stash => RowKey::Stash(self.id.clone()),
        }
    }

    pub fn diff_target(&self) -> DiffTarget {
        match self.kind {
            RowKind::Uncommitted => DiffTarget::Uncommitted,
            RowKind::Commit => DiffTarget::Commit(self.id.clone()),
            RowKind::Stash => {
                let s = self.stash.as_ref().expect("stash row has stash");
                DiffTarget::Stash {
                    id: s.id.clone(),
                    base: s.base.clone(),
                    untracked: s.untracked.clone(),
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildOptions {
    pub use_author_date: bool,
    /// Badge commits that move a submodule pointer.
    pub show_submodule_updates: bool,
    pub combine_refs: bool,
    pub first_parent_only: bool,
    /// Pinned branch names in lane order (see [`resolve_pins`]).
    pub pinned_branches: Vec<String>,
    /// Branch pattern filter in effect: badges of other branches are hidden.
    pub branch_patterns: Option<ym_core::RefPatterns>,
}

/// A pinned lane of the built graph (`GraphModel::pinned[lane]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedLaneInfo {
    /// Configured name, e.g. `staging`.
    pub name: SharedString,
    /// The ref it resolved to, e.g. `origin/staging`.
    pub ref_name: SharedString,
}

/// A pinned name resolved to a ref.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPin {
    pub name: String,
    pub ref_name: String,
    pub target: Oid,
}

/// Resolve pinned branch names to the local branch `<name>` or
/// `<default remote>/<name>` (the default remote is `origin` if the
/// repository has it, else its first remote), whichever tip is newer in the
/// loaded history: a stale local `master` must not hide an up-to-date
/// `origin/master`. Local wins ties and when neither tip is loaded. A name
/// with neither is dropped. Blank and repeated names are skipped. Order is
/// kept.
pub fn resolve_pins(snapshot: &RepoSnapshot, names: &[String]) -> Vec<ResolvedPin> {
    if names.is_empty() {
        return Vec::new();
    }
    let remote = snapshot
        .remotes
        .iter()
        .find(|r| r.name == "origin")
        .or(snapshot.remotes.first())
        .map(|r| r.name.as_str());
    let mut out: Vec<ResolvedPin> = Vec::new();
    for name in names {
        let name = name.trim();
        if name.is_empty() || out.iter().any(|p| p.name == name) {
            continue;
        }
        let local = snapshot
            .refs
            .iter()
            .find(|r| r.kind == RefKind::LocalBranch && r.name == name);
        let remote_ref = remote.and_then(|remote| {
            let full = format!("{remote}/{name}");
            snapshot.refs.iter().find(|r| {
                matches!(&r.kind, RefKind::RemoteBranch { remote: rm } if rm == remote)
                    && r.name == full
            })
        });
        // Row of a tip in the loaded history (date order: lower = newer).
        let row = |r: &GitRef| snapshot.commits.iter().position(|c| c.id == r.target);
        let found = match (local, remote_ref) {
            (Some(l), Some(rm)) => match (row(l), row(rm)) {
                (Some(a), Some(b)) if b < a => Some(rm),
                (None, Some(_)) => Some(rm),
                _ => Some(l),
            },
            (l, rm) => l.or(rm),
        };
        if let Some(r) = found {
            out.push(ResolvedPin {
                name: name.to_string(),
                ref_name: r.name.clone(),
                target: r.target.clone(),
            });
        }
    }
    out
}

/// Everything the table needs, built off the UI thread.
#[derive(Debug, Default)]
pub struct GraphModel {
    pub rows: Vec<DisplayRow>,
    pub layout: GraphLayout,
    /// Lanes the automatic graph column shows: the 95th percentile of the
    /// per-row widths, so a few very wide rows don't widen every row.
    pub auto_lanes: u16,
    pub head_row: Option<usize>,
    /// `head_ancestors[r]`: row `r` is HEAD or an ancestor of HEAD.
    pub head_ancestors: Vec<bool>,
    pub index: HashMap<Oid, usize>,
    pub more_available: bool,
    pub head_branch: Option<SharedString>,
    /// Pinned lanes, lane `i` = `pinned[i]` (absent pins have no entry).
    pub pinned: Vec<PinnedLaneInfo>,
    /// Absolute paths of submodules by relative path.
    pub submodule_paths: HashMap<String, std::path::PathBuf>,
}

impl GraphModel {
    pub fn row_by_key(&self, key: &RowKey) -> Option<usize> {
        match key {
            RowKey::Uncommitted => self
                .rows
                .first()
                .filter(|r| r.kind == RowKind::Uncommitted)
                .map(|_| 0),
            RowKey::Commit(id) => self.index.get(id).copied(),
            RowKey::Stash(id) => self
                .rows
                .iter()
                .position(|r| r.kind == RowKind::Stash && &r.id == id),
        }
    }

    /// Row of a commit by (possibly abbreviated) id.
    pub fn row_by_prefix(&self, prefix: &str) -> Option<usize> {
        if let Some(&r) = self.index.get(prefix) {
            return Some(r);
        }
        if prefix.len() < 4 {
            return None;
        }
        self.rows
            .iter()
            .position(|r| r.kind == RowKind::Commit && r.id.starts_with(prefix))
    }
}

/// 95th percentile of the lanes used per row (at least 1).
pub fn auto_lanes(layout: &GraphLayout) -> u16 {
    let mut w: Vec<u16> = layout
        .rows
        .iter()
        .map(|r| r.width.max(r.lane + 1))
        .collect();
    if w.is_empty() {
        return 1;
    }
    w.sort_unstable();
    let ix = ((w.len() - 1) as f32 * 0.95).round() as usize;
    w[ix].max(1)
}

pub fn build(snapshot: &RepoSnapshot, opts: &BuildOptions) -> Arc<GraphModel> {
    let head_target = snapshot.head.target().map(str::to_owned);
    let head_branch = snapshot.head.branch_name().map(str::to_owned);

    // --- refs grouped by commit -------------------------------------------
    let mut refs_by_commit: HashMap<&str, Vec<&GitRef>> = HashMap::new();
    for r in &snapshot.refs {
        if let Some(p) = &opts.branch_patterns {
            let shown = match &r.kind {
                RefKind::LocalBranch => {
                    head_branch.as_deref() == Some(r.name.as_str()) || p.matches(&r.name, None)
                }
                RefKind::RemoteBranch { remote } => r
                    .name
                    .strip_prefix(remote.as_str())
                    .and_then(|s| s.strip_prefix('/'))
                    .is_some_and(|b| p.matches(b, Some(remote))),
                RefKind::Tag { .. } => true,
            };
            if !shown {
                continue;
            }
        }
        refs_by_commit.entry(r.target.as_str()).or_default().push(r);
    }

    // --- stashes grouped by base (newest first = lowest index) --------------
    let loaded: HashMap<&str, usize> = snapshot
        .commits
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.as_str(), i))
        .collect();
    let mut stashes_by_base: HashMap<&str, Vec<&Stash>> = HashMap::new();
    for s in &snapshot.stashes {
        if loaded.contains_key(s.base.as_str()) && !loaded.contains_key(s.id.as_str()) {
            stashes_by_base.entry(s.base.as_str()).or_default().push(s);
        }
    }
    for v in stashes_by_base.values_mut() {
        v.sort_by_key(|s| s.index);
    }

    let mut rows: Vec<DisplayRow> = Vec::with_capacity(snapshot.commits.len() + 1);

    // --- uncommitted row ----------------------------------------------------
    if let (Some(status), Some(head)) = (&snapshot.status, &head_target)
        && !status.is_clean()
        && loaded.contains_key(head.as_str())
    {
        let n = status.changed_paths();
        rows.push(DisplayRow {
            kind: RowKind::Uncommitted,
            id: String::new(),
            short_id: "*".into(),
            parents: vec![head.clone()],
            subject: format!("Uncommitted Changes ({n})").into(),
            author: "*".into(),
            author_email: SharedString::default(),
            time: chrono::Utc::now().timestamp(),
            refs: Vec::new(),
            is_merge: false,
            submodules: Vec::new(),
            stash: None,
            changed_paths: n,
        });
    }

    for c in &snapshot.commits {
        if let Some(stashes) = stashes_by_base.get(c.id.as_str()) {
            for s in stashes {
                let selector: SharedString = format!("stash@{{{}}}", s.index).into();
                rows.push(DisplayRow {
                    kind: RowKind::Stash,
                    id: s.id.clone(),
                    short_id: short_oid(&s.id, 8).to_string().into(),
                    parents: vec![s.base.clone()],
                    subject: s.message.clone().into(),
                    author: s.author_name.clone().into(),
                    author_email: s.author_email.clone().into(),
                    time: s.time,
                    refs: vec![RefBadge::Stash {
                        selector,
                        index: s.index,
                    }],
                    is_merge: false,
                    submodules: Vec::new(),
                    stash: Some((*s).clone()),
                    changed_paths: 0,
                });
            }
        }
        let refs = refs_by_commit
            .get(c.id.as_str())
            .map(|r| badges_for(r, head_branch.as_deref(), opts.combine_refs))
            .unwrap_or_default();
        rows.push(DisplayRow {
            kind: RowKind::Commit,
            id: c.id.clone(),
            short_id: short_oid(&c.id, 8).to_string().into(),
            parents: c.parents.clone(),
            subject: c.summary.clone().into(),
            author: c.author_name.clone().into(),
            author_email: c.author_email.clone().into(),
            time: if opts.use_author_date {
                c.author_time
            } else {
                c.committer_time
            },
            refs,
            is_merge: c.parents.len() > 1,
            submodules: if opts.show_submodule_updates {
                snapshot
                    .submodule_updates
                    .get(&c.id)
                    .map(|v| v.iter().map(|p| p.clone().into()).collect())
                    .unwrap_or_default()
            } else {
                Vec::new()
            },
            stash: None,
            changed_paths: 0,
        });
    }

    // --- layout --------------------------------------------------------------
    let graph_rows: Vec<GraphRow> = rows
        .iter()
        .map(|r| GraphRow {
            id: match r.kind {
                RowKind::Uncommitted => "*uncommitted*".to_string(),
                _ => r.id.clone(),
            },
            parents: r.parents.clone(),
            kind: match r.kind {
                RowKind::Uncommitted => GraphRowKind::Uncommitted,
                RowKind::Commit => GraphRowKind::Commit,
                RowKind::Stash => GraphRowKind::Stash,
            },
        })
        .collect();
    let pins = resolve_pins(snapshot, &opts.pinned_branches);
    let layout = ym_graph::layout(
        &graph_rows,
        &LayoutOptions {
            first_parent_only: opts.first_parent_only,
            head: head_target.clone(),
            pinned: pins.iter().map(|p| p.target.clone()).collect(),
        },
    );
    let pinned = layout
        .pinned
        .iter()
        .map(|p| PinnedLaneInfo {
            name: pins[p.pin].name.clone().into(),
            ref_name: pins[p.pin].ref_name.clone().into(),
        })
        .collect();

    let mut index = HashMap::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        if r.kind == RowKind::Commit {
            index.insert(r.id.clone(), i);
        }
    }
    let head_row = head_target.as_ref().and_then(|h| index.get(h).copied());
    let head_ancestors = match head_row {
        Some(h) => layout.ancestors_of(h),
        None => vec![false; rows.len()],
    };

    let auto_lanes = auto_lanes(&layout);
    Arc::new(GraphModel {
        rows,
        auto_lanes,
        layout,
        head_row,
        head_ancestors,
        index,
        more_available: snapshot.more_available,
        head_branch: head_branch.map(Into::into),
        pinned,
        submodule_paths: snapshot
            .submodules
            .iter()
            .map(|s| (s.path.clone(), s.abs_path.clone()))
            .collect(),
    })
}

/// Group a commit's refs into badges: HEAD branch first, then other local
/// branches (with combined remotes), remote branches, tags.
fn badges_for(refs: &[&GitRef], head_branch: Option<&str>, combine: bool) -> Vec<RefBadge> {
    let mut locals: Vec<(String, Vec<SharedString>)> = Vec::new();
    let mut remotes: Vec<RefBadge> = Vec::new();
    let mut tags: Vec<RefBadge> = Vec::new();
    for r in refs {
        if let RefKind::LocalBranch = r.kind {
            locals.push((r.name.clone(), Vec::new()));
        }
    }
    for r in refs {
        match &r.kind {
            RefKind::LocalBranch => {}
            RefKind::RemoteBranch { remote } => {
                let short = r
                    .name
                    .strip_prefix(remote.as_str())
                    .and_then(|s| s.strip_prefix('/'));
                if combine
                    && let Some(short) = short
                    && let Some(l) = locals.iter_mut().find(|(n, _)| n == short)
                {
                    l.1.push(remote.clone().into());
                    continue;
                }
                remotes.push(RefBadge::Remote {
                    name: r.name.clone().into(),
                    remote: remote.clone().into(),
                });
            }
            RefKind::Tag { annotated } => tags.push(RefBadge::Tag {
                name: r.name.clone().into(),
                annotated: *annotated,
            }),
        }
    }
    locals.sort_by(|a, b| {
        let ah = Some(a.0.as_str()) == head_branch;
        let bh = Some(b.0.as_str()) == head_branch;
        bh.cmp(&ah).then_with(|| a.0.cmp(&b.0))
    });
    let mut out: Vec<RefBadge> = locals
        .into_iter()
        .map(|(name, remotes)| RefBadge::Local {
            is_head: Some(name.as_str()) == head_branch,
            name: name.into(),
            remotes,
        })
        .collect();
    out.extend(remotes);
    out.extend(tags);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(id: &str, parents: &[&str]) -> Commit {
        Commit {
            id: id.into(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            author_name: "a".into(),
            author_email: "a@x".into(),
            author_time: 0,
            committer_name: "a".into(),
            committer_email: "a@x".into(),
            committer_time: 0,
            summary: format!("commit {id}"),
        }
    }

    fn git_ref(name: &str, kind: RefKind, target: &str) -> GitRef {
        GitRef {
            name: name.into(),
            full_name: name.into(),
            kind,
            target: target.into(),
            upstream: None,
        }
    }

    #[test]
    fn rows_include_uncommitted_and_stash() {
        let snapshot = RepoSnapshot {
            root: "/x".into(),
            head: HeadState::Branch {
                name: "main".into(),
                target: "c2".into(),
            },
            refs: vec![
                git_ref("main", RefKind::LocalBranch, "c2"),
                git_ref(
                    "origin/main",
                    RefKind::RemoteBranch {
                        remote: "origin".into(),
                    },
                    "c2",
                ),
                git_ref(
                    "origin/dev",
                    RefKind::RemoteBranch {
                        remote: "origin".into(),
                    },
                    "c1",
                ),
                git_ref("v1", RefKind::Tag { annotated: true }, "c1"),
            ],
            stashes: vec![Stash {
                index: 0,
                id: "s0".into(),
                base: "c1".into(),
                untracked: None,
                message: "WIP".into(),
                author_name: "a".into(),
                author_email: "a@x".into(),
                time: 0,
            }],
            remotes: vec![],
            commits: vec![commit("c2", &["c1"]), commit("c1", &[])],
            more_available: false,
            status: Some(WorkingTreeStatus {
                files: vec![StatusEntry {
                    path: "a".into(),
                    old_path: None,
                    index: ' ',
                    worktree: 'M',
                }],
                ..Default::default()
            }),
            submodules: vec![],
            submodule_updates: Default::default(),
            operation: None,
        };
        let m = build(
            &snapshot,
            &BuildOptions {
                use_author_date: true,
                show_submodule_updates: true,
                branch_patterns: None,
                combine_refs: true,
                first_parent_only: false,
                pinned_branches: Vec::new(),
            },
        );
        let kinds: Vec<_> = m.rows.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            vec![
                RowKind::Uncommitted,
                RowKind::Commit,
                RowKind::Stash,
                RowKind::Commit
            ]
        );
        assert_eq!(m.head_row, Some(1));
        assert_eq!(
            m.rows[1].refs,
            vec![RefBadge::Local {
                name: "main".into(),
                is_head: true,
                remotes: vec!["origin".into()]
            }]
        );
        assert_eq!(m.rows[3].refs.len(), 2);
        assert!(m.head_ancestors[3]);
    }

    #[test]
    fn pins_resolve_local_then_default_remote() {
        let remote = |name: &str, remote: &str, target: &str| {
            git_ref(
                name,
                RefKind::RemoteBranch {
                    remote: remote.into(),
                },
                target,
            )
        };
        let snapshot = RepoSnapshot {
            root: "/x".into(),
            head: HeadState::Branch {
                name: "dev".into(),
                target: "c1".into(),
            },
            refs: vec![
                git_ref("main", RefKind::LocalBranch, "c3"),
                git_ref("dev", RefKind::LocalBranch, "c1"),
                remote("origin/dev", "origin", "c2"),
                remote("origin/staging", "origin", "c2"),
                remote("upstream/nightly", "upstream", "c3"),
                // Stale local master (tip not loaded) vs current origin/master.
                git_ref("master", RefKind::LocalBranch, "old"),
                remote("origin/master", "origin", "c2"),
                // Local ahead of its remote: local.
                git_ref("staging", RefKind::LocalBranch, "c1"),
            ],
            stashes: vec![],
            remotes: ["upstream", "origin"]
                .iter()
                .map(|n| Remote {
                    name: n.to_string(),
                    fetch_url: None,
                    push_url: None,
                })
                .collect(),
            commits: vec![
                commit("c1", &["c2"]),
                commit("c2", &["c3"]),
                commit("c3", &[]),
            ],
            more_available: false,
            status: None,
            submodules: vec![],
            submodule_updates: Default::default(),
            operation: None,
        };
        let names: Vec<String> = ["master", "main", "nightly", "staging", " ", "dev", "main"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let pins = resolve_pins(&snapshot, &names);
        let got: Vec<(&str, &str, &str)> = pins
            .iter()
            .map(|p| (p.name.as_str(), p.ref_name.as_str(), p.target.as_str()))
            .collect();
        // nightly only exists on a non-default remote: absent.
        assert_eq!(
            got,
            vec![
                ("master", "origin/master", "c2"),
                ("main", "main", "c3"),
                ("staging", "staging", "c1"),
                ("dev", "dev", "c1"),
            ]
        );
        let names: Vec<String> = ["main", "nightly", "staging", " ", "dev", "main"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let mut snapshot = snapshot;
        snapshot
            .refs
            .retain(|r| !(r.name == "staging" && r.kind == RefKind::LocalBranch));
        let m = build(
            &snapshot,
            &BuildOptions {
                use_author_date: true,
                show_submodule_updates: true,
                branch_patterns: None,
                combine_refs: true,
                first_parent_only: false,
                pinned_branches: names,
            },
        );
        // main claims c3; staging claims c2 (curving into main); dev claims c1.
        let lanes: Vec<u16> = m.layout.rows.iter().map(|r| r.lane).collect();
        assert_eq!(lanes, vec![2, 1, 0]);
        let names: Vec<&str> = m.pinned.iter().map(|p| p.name.as_ref()).collect();
        assert_eq!(names, vec!["main", "staging", "dev"]);
    }
}
