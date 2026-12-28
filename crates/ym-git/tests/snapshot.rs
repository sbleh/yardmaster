mod common;

use common::TestRepo;
use ym_core::*;

fn ids(s: &RepoSnapshot) -> Vec<&str> {
    s.commits.iter().map(|c| c.id.as_str()).collect()
}

#[test]
fn open_errors() {
    common::isolate_env();
    let tmp = tempfile::tempdir().unwrap();
    assert!(matches!(
        ym_git::Repo::open(tmp.path()),
        Err(ym_git::Error::NotARepository(_))
    ));
    assert!(ym_git::Repo::open(tmp.path().join("missing")).is_err());
}

#[test]
fn open_from_subdirectory() {
    let r = TestRepo::new();
    r.commit_file("a/b/c.txt", "x\n", "init");
    let repo = ym_git::Repo::open(r.path.join("a/b")).unwrap();
    assert_eq!(
        std::fs::canonicalize(repo.root()).unwrap(),
        std::fs::canonicalize(&r.path).unwrap()
    );
}

#[test]
fn empty_repo_is_unborn() {
    let r = TestRepo::new();
    let s = r.snapshot();
    assert_eq!(
        s.head,
        HeadState::Unborn {
            name: "main".into()
        }
    );
    assert!(s.commits.is_empty());
    assert!(!s.more_available);
    assert!(s.refs.is_empty());
    assert!(s.status.is_none());
}

#[test]
fn linear_history_and_more_available() {
    let r = TestRepo::new();
    let mut made = Vec::new();
    for i in 0..5 {
        made.push(r.commit_file("f.txt", &format!("{i}\n"), &format!("c{i}")));
    }
    let repo = r.open();
    let s = repo
        .load_snapshot(&LogOptions {
            max_count: 3,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(s.commits.len(), 3);
    assert!(s.more_available);
    assert_eq!(s.commits[0].id, made[4]);
    assert_eq!(s.commits[0].summary, "c4");
    assert_eq!(s.commits[0].parents, vec![made[3].clone()]);
    assert_eq!(s.commits[0].author_name, "Test User");
    assert!(s.commits[0].author_time > 1_700_000_000);

    let s = repo
        .load_snapshot(&LogOptions {
            max_count: 5,
            ..Default::default()
        })
        .unwrap();
    assert!(!s.more_available);
    assert!(s.commits[4].parents.is_empty());
    assert_eq!(
        s.head,
        HeadState::Branch {
            name: "main".into(),
            target: made[4].clone()
        }
    );
    assert!(s.status.as_ref().unwrap().is_clean());
}

#[test]
fn merges_octopus_and_first_parent() {
    let r = TestRepo::new();
    let base = r.commit_file("base", "b\n", "base");
    for b in ["a", "b", "c"] {
        r.git(&["checkout", "-q", "-b", b, &base]);
        r.commit_file(b, "x\n", &format!("on {b}"));
    }
    r.git(&["checkout", "-q", "main"]);
    r.commit_file("m", "m\n", "main work");
    r.git(&["merge", "-q", "--no-ff", "a", "-m", "merge a"]);
    let merge = r.rev("HEAD");
    r.git(&["merge", "-q", "b", "c", "-m", "octopus"]);
    let octo = r.rev("HEAD");

    let s = r.snapshot();
    let c = |id: &str| s.commits.iter().find(|c| c.id == id).unwrap();
    assert_eq!(c(&merge).parents.len(), 2);
    assert_eq!(c(&octo).parents.len(), 3);
    assert_eq!(s.commits.len(), 7);

    let fp = r
        .open()
        .load_snapshot(&LogOptions {
            first_parent_only: true,
            branches: BranchFilter::Selected(vec!["main".into()]),
            ..Default::default()
        })
        .unwrap();
    // octopus, merge a, main work, base
    assert_eq!(fp.commits.len(), 4);
    assert!(!ids(&fp).iter().any(|i| *i == r.rev("a")));
}

#[test]
fn ordering_options() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    for order in [
        CommitOrder::Date,
        CommitOrder::AuthorDate,
        CommitOrder::Topo,
    ] {
        let s = r
            .open()
            .load_snapshot(&LogOptions {
                order,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(s.commits.len(), 1);
    }
}

#[test]
fn tags_light_and_annotated() {
    let r = TestRepo::new();
    let c1 = r.commit_file("f", "1\n", "one");
    r.git(&["tag", "light"]);
    r.git(&["tag", "-a", "annot", "-m", "Release"]);
    r.commit_file("f", "2\n", "two");
    // A commit only reachable from a tag.
    r.git(&["checkout", "-q", "--detach", &c1]);
    let tagged_only = r.commit_file("g", "x\n", "tag only");
    r.git(&["tag", "orphan-tag"]);
    r.git(&["checkout", "-q", "main"]);

    let s = r.snapshot();
    let tag = |n: &str| s.refs.iter().find(|x| x.name == n).unwrap();
    assert_eq!(tag("light").kind, RefKind::Tag { annotated: false });
    assert_eq!(tag("annot").kind, RefKind::Tag { annotated: true });
    // Annotated tags are peeled to the commit.
    assert_eq!(tag("annot").target, c1);
    assert_eq!(tag("annot").full_name, "refs/tags/annot");
    assert!(ids(&s).contains(&tagged_only.as_str()));

    let s = r
        .open()
        .load_snapshot(&LogOptions {
            include_tags: false,
            ..Default::default()
        })
        .unwrap();
    assert!(!ids(&s).contains(&tagged_only.as_str()));
    // Tags are still listed as refs.
    assert!(s.refs.iter().any(|x| x.name == "orphan-tag"));
}

#[test]
fn branch_filter_selected_and_globs() {
    let r = TestRepo::new();
    let base = r.commit_file("f", "1\n", "base");
    r.git(&["checkout", "-q", "-b", "feature/x"]);
    let fx = r.commit_file("x", "1\n", "x");
    r.git(&["checkout", "-q", "-b", "other", &base]);
    let o = r.commit_file("o", "1\n", "o");
    r.git(&["checkout", "-q", "main"]);

    let load = |names: &[&str]| {
        r.open()
            .load_snapshot(&LogOptions {
                branches: BranchFilter::Selected(names.iter().map(|s| s.to_string()).collect()),
                ..Default::default()
            })
            .unwrap()
    };
    let s = load(&["feature/*"]);
    assert_eq!(ids(&s), vec![fx.as_str(), base.as_str()]);
    let s = load(&["other", "does-not-exist"]);
    assert_eq!(ids(&s), vec![o.as_str(), base.as_str()]);
    let s = load(&[]);
    assert!(s.commits.is_empty());
}

#[test]
fn detached_head() {
    let r = TestRepo::new();
    let c1 = r.commit_file("f", "1\n", "one");
    r.commit_file("f", "2\n", "two");
    r.git(&["checkout", "-q", "--detach", &c1]);
    let s = r.snapshot();
    assert_eq!(s.head, HeadState::Detached { target: c1 });
    assert_eq!(s.commits.len(), 2);
}

#[test]
fn unborn_orphan_branch_with_other_history() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    r.git(&["checkout", "-q", "--orphan", "fresh"]);
    let s = r.snapshot();
    assert_eq!(
        s.head,
        HeadState::Unborn {
            name: "fresh".into()
        }
    );
    assert_eq!(s.commits.len(), 1);
}

#[test]
fn packed_refs_head() {
    let r = TestRepo::new();
    let c = r.commit_file("f", "1\n", "one");
    r.git(&["pack-refs", "--all"]);
    assert_eq!(
        r.open().head().unwrap(),
        HeadState::Branch {
            name: "main".into(),
            target: c
        }
    );
}

#[test]
fn status_counts() {
    let r = TestRepo::new();
    r.commit_file("a", "1\n", "one");
    r.commit_file("b", "1\n", "two");
    r.write("a", "changed\n"); // unstaged
    r.write("b", "staged\n");
    r.git(&["add", "b"]);
    r.write("new.txt", "u\n"); // untracked
    r.write("dir/nested.txt", "u\n");
    let s = r.snapshot();
    let st = s.status.unwrap();
    assert_eq!(
        (st.staged, st.unstaged, st.untracked, st.conflicted),
        (1, 1, 2, 0)
    );
    assert_eq!(st.changed_paths(), 4);

    let st = r.open().status(false).unwrap();
    assert_eq!(st.untracked, 0);
    let s = r
        .open()
        .load_snapshot(&LogOptions {
            include_uncommitted: false,
            ..Default::default()
        })
        .unwrap();
    assert!(s.status.is_none());
}

#[test]
fn conflict_status_and_operation() {
    let r = TestRepo::new();
    r.commit_file("f", "base\n", "base");
    r.git(&["checkout", "-q", "-b", "other"]);
    r.commit_file("f", "other\n", "other");
    r.git(&["checkout", "-q", "main"]);
    r.commit_file("f", "main\n", "main");
    assert!(!r.git_ok(&["merge", "other"]));
    let s = r.snapshot();
    assert_eq!(s.operation, Some(RepoOperation::Merge));
    let st = s.status.unwrap();
    assert_eq!(st.conflicted, 1);
    r.git(&["merge", "--abort"]);
    assert_eq!(r.snapshot().operation, None);

    assert!(!r.git_ok(&["cherry-pick", "other"]));
    assert_eq!(r.snapshot().operation, Some(RepoOperation::CherryPick));
    r.git(&["cherry-pick", "--abort"]);

    assert!(!r.git_ok(&["rebase", "other"]));
    assert_eq!(r.snapshot().operation, Some(RepoOperation::Rebase));
    r.git(&["rebase", "--abort"]);

    r.git(&["bisect", "start"]);
    assert_eq!(r.snapshot().operation, Some(RepoOperation::Bisect));
    r.git(&["bisect", "reset"]);
}

#[test]
fn revert_operation() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    let two = r.commit_file("f", "2\n", "two");
    r.commit_file("f", "3\n", "three");
    assert!(!r.git_ok(&["revert", "--no-edit", &two]));
    assert_eq!(r.snapshot().operation, Some(RepoOperation::Revert));
}

#[test]
fn stashes_including_untracked() {
    let r = TestRepo::new();
    let base = r.commit_file("f", "1\n", "one");
    r.write("f", "changed\n");
    r.git(&["stash", "push", "-q", "-m", "first"]);
    let top = r.commit_file("g", "1\n", "two");
    r.write("f", "again\n");
    r.write("untracked.txt", "u\n");
    r.git(&["stash", "push", "-q", "--include-untracked", "-m", "second"]);

    let s = r.snapshot();
    assert_eq!(s.stashes.len(), 2);
    assert_eq!(s.stashes[0].index, 0);
    assert_eq!(s.stashes[0].base, top);
    assert!(s.stashes[0].message.contains("second"));
    assert!(s.stashes[0].untracked.is_some());
    assert_eq!(s.stashes[1].base, base);
    assert!(s.stashes[1].untracked.is_none());
    // The stash commit itself is not part of the log, its base is.
    assert!(!ids(&s).contains(&s.stashes[0].id.as_str()));

    // A stash whose base is only reachable through the stash.
    r.git(&["checkout", "-q", "-b", "temp"]);
    let lost = r.commit_file("h", "1\n", "lost");
    r.write("h", "2\n");
    r.git(&["stash", "push", "-q"]);
    r.git(&["checkout", "-q", "main"]);
    r.git(&["branch", "-q", "-D", "temp"]);
    let s = r.snapshot();
    assert!(ids(&s).contains(&lost.as_str()));
    let s = r
        .open()
        .load_snapshot(&LogOptions {
            include_stashes: false,
            ..Default::default()
        })
        .unwrap();
    assert!(s.stashes.is_empty());
    assert!(!ids(&s).contains(&lost.as_str()));
}

#[test]
fn remotes_upstream_ahead_behind() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    let origin = r.path.parent().unwrap().join("origin.git");
    r.git(&["init", "-q", "--bare", origin.to_str().unwrap()]);
    r.git(&["remote", "add", "origin", origin.to_str().unwrap()]);
    r.git(&["remote", "add", "hidden", origin.to_str().unwrap()]);
    r.git(&["push", "-q", "-u", "origin", "main"]);
    r.git(&["fetch", "-q", "hidden"]);
    r.git(&["remote", "set-head", "origin", "main"]);
    // Ahead 2.
    r.commit_file("f", "2\n", "two");
    r.commit_file("f", "3\n", "three");
    // Behind 1: a commit on the remote only.
    let clone = r.path.parent().unwrap().join("clone");
    r.git(&[
        "clone",
        "-q",
        origin.to_str().unwrap(),
        clone.to_str().unwrap(),
    ]);
    let c = TestRepo::at(&clone);
    let remote_only = c.commit_file("r", "1\n", "remote work");
    c.git(&["push", "-q", "origin", "main"]);
    r.git(&["fetch", "-q", "origin"]);
    // Gone upstream.
    r.git(&["checkout", "-q", "-b", "gone"]);
    r.git(&["push", "-q", "-u", "origin", "gone"]);
    r.git(&["push", "-q", "origin", "--delete", "gone"]);
    r.git(&["fetch", "-q", "--prune", "origin"]);
    r.git(&["checkout", "-q", "main"]);
    r.git(&["config", "remote.origin.pushurl", "push-url"]);

    let s = r.snapshot();
    let main = s.refs.iter().find(|x| x.name == "main").unwrap();
    let up = main.upstream.as_ref().unwrap();
    assert_eq!(
        (up.name.as_str(), up.ahead, up.behind, up.gone),
        ("origin/main", 2, 1, false)
    );
    let gone = s.refs.iter().find(|x| x.name == "gone").unwrap();
    assert!(gone.upstream.as_ref().unwrap().gone);
    let om = s.refs.iter().find(|x| x.name == "origin/main").unwrap();
    assert_eq!(
        om.kind,
        RefKind::RemoteBranch {
            remote: "origin".into()
        }
    );
    assert_eq!(om.target, remote_only);
    assert!(ids(&s).contains(&remote_only.as_str()));
    // origin/HEAD hidden by default.
    assert!(!s.refs.iter().any(|x| x.name == "origin/HEAD"));
    assert_eq!(s.remotes.len(), 2);
    assert_eq!(s.remotes[0].name, "origin");
    assert_eq!(s.remotes[0].push_url.as_deref(), Some("push-url"));
    assert!(s.remotes[0].fetch_url.is_some());

    let s = r
        .open()
        .load_snapshot(&LogOptions {
            hidden_remotes: vec!["hidden".into()],
            show_remote_heads: true,
            ..Default::default()
        })
        .unwrap();
    assert!(s.refs.iter().any(|x| x.name == "origin/HEAD"));
    assert!(!s.refs.iter().any(|x| x.name.starts_with("hidden/")));

    let s = r
        .open()
        .load_snapshot(&LogOptions {
            include_remotes: false,
            ..Default::default()
        })
        .unwrap();
    assert!(
        !s.refs
            .iter()
            .any(|x| matches!(x.kind, RefKind::RemoteBranch { .. }))
    );
    assert!(!ids(&s).contains(&remote_only.as_str()));
}

#[test]
fn submodules_and_updates() {
    let r = TestRepo::new();
    let parent_dir = r.path.parent().unwrap();
    let lib = TestRepo::at(&parent_dir.join("lib"));
    std::fs::create_dir_all(&lib.path).unwrap();
    lib.git(&["init", "-q", "-b", "main"]);
    let l1 = lib.commit_file("l", "1\n", "lib 1");
    r.commit_file("f", "1\n", "one");
    r.git(&["submodule", "add", "-q", "../lib", "libs/lib"]);
    let add = r.commit("add submodule");
    let l2 = lib.commit_file("l", "2\n", "lib 2");
    let sub = TestRepo::at(&r.path.join("libs/lib"));
    sub.git(&["pull", "-q", "origin", "main"]);
    r.git(&["add", "libs/lib"]);
    let bump = r.commit("bump lib");
    let plain = r.commit_file("f", "2\n", "unrelated");

    let s = r.snapshot();
    assert_eq!(s.submodules.len(), 1);
    let m = &s.submodules[0];
    assert_eq!(m.path, "libs/lib");
    assert_eq!(m.url.as_deref(), Some("../lib"));
    assert!(m.initialized);
    assert_eq!(m.recorded.as_deref(), Some(l2.as_str()));
    assert_eq!(m.checked_out.as_deref(), Some(l2.as_str()));
    assert_eq!(m.branch.as_deref(), Some("main"));
    assert!(!m.dirty && !m.out_of_sync);
    assert_eq!(
        s.submodule_updates.get(&add),
        Some(&vec!["libs/lib".to_string()])
    );
    assert_eq!(
        s.submodule_updates.get(&bump),
        Some(&vec!["libs/lib".to_string()])
    );
    assert!(!s.submodule_updates.contains_key(&plain));

    // Out of sync + dirty.
    sub.git(&["checkout", "-q", &l1]);
    sub.write("l", "dirty\n");
    let m = r.open().submodules().unwrap().remove(0);
    assert!(m.out_of_sync && m.dirty);
    assert_eq!(m.checked_out.as_deref(), Some(l1.as_str()));
    assert_eq!(m.branch, None);

    // Not initialised.
    let clone = parent_dir.join("clone");
    r.git(&[
        "clone",
        "-q",
        r.path.to_str().unwrap(),
        clone.to_str().unwrap(),
    ]);
    let m = TestRepo::at(&clone).open().submodules().unwrap().remove(0);
    assert!(!m.initialized);
    assert_eq!(m.recorded.as_deref(), Some(l2.as_str()));
    assert_eq!(m.checked_out, None);
}

#[test]
fn linked_worktree() {
    let r = TestRepo::new();
    let c = r.commit_file("f", "1\n", "one");
    let wt = r.path.parent().unwrap().join("wt");
    r.git(&["worktree", "add", "-q", "-b", "wtb", wt.to_str().unwrap()]);
    let s = TestRepo::at(&wt).snapshot();
    assert_eq!(
        s.head,
        HeadState::Branch {
            name: "wtb".into(),
            target: c
        }
    );
    assert!(s.refs.iter().any(|x| x.name == "main"));
}

#[test]
fn pattern_filter_keeps_pinned_matching_and_head() {
    let r = TestRepo::new();
    let base = r.commit_file("f", "0\n", "base");
    let tip = |branch: &str, msg: &str| {
        r.git(&["checkout", "-q", "-b", branch, &base]);
        r.commit_file("f", &format!("{msg}\n"), msg)
    };
    let dev = tip("dev", "dev work");
    let mine = tip("alice/feature", "mine");
    let old = tip("alice/old-x", "old");
    let bob = tip("bob/feature", "bob");
    let current = tip("scratch", "current");
    let s = r
        .open()
        .load_snapshot(&LogOptions {
            patterns: Some(RefPatterns {
                rules: RefPatterns::parse_rules("alice/*, !alice/old-*"),
                always: vec!["dev".into(), "master".into()],
                exclude: false,
            }),
            ..Default::default()
        })
        .unwrap();
    let got = ids(&s);
    assert!(got.contains(&dev.as_str()), "pinned");
    assert!(got.contains(&mine.as_str()), "matching rule");
    assert!(got.contains(&current.as_str()), "HEAD");
    assert!(!got.contains(&old.as_str()), "excluded");
    assert!(!got.contains(&bob.as_str()), "not matching");
    assert!(got.contains(&base.as_str()));
    // Refs are still all listed (branch lists, dialogs rely on them).
    assert!(s.refs.iter().any(|g| g.name == "bob/feature"));
}

#[test]
fn pattern_filter_exclude_mode_hides_matches() {
    let r = TestRepo::new();
    let base = r.commit_file("f", "0\n", "base");
    let tip = |branch: &str, msg: &str| {
        r.git(&["checkout", "-q", "-b", branch, &base]);
        r.commit_file("f", &format!("{msg}\n"), msg)
    };
    let dev = tip("dev", "dev work");
    let mine = tip("alice/feature", "mine");
    let bob = tip("bob/feature", "bob");
    let keep = tip("bob/keep", "keep");
    let bot = tip("renovate/deps", "bot");
    let s = r
        .open()
        .load_snapshot(&LogOptions {
            patterns: Some(RefPatterns {
                rules: RefPatterns::parse_rules("bob/*, renovate/*, dev, !bob/keep"),
                always: vec!["dev".into()],
                exclude: true,
            }),
            ..Default::default()
        })
        .unwrap();
    let got = ids(&s);
    assert!(got.contains(&mine.as_str()), "not matching: shown");
    assert!(got.contains(&keep.as_str()), "exception");
    assert!(
        got.contains(&bot.as_str()),
        "HEAD (renovate/deps) always shows"
    );
    assert!(got.contains(&dev.as_str()), "pinned beats a hiding rule");
    assert!(!got.contains(&bob.as_str()), "hidden");
}
