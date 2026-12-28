mod common;

use common::TestRepo;
use ym_core::*;
use ym_git::{GitAction, MergeOptions, PushOptions, ResetMode};

/// A repo with an `origin` bare remote, `main` pushed with upstream.
fn with_origin() -> (TestRepo, std::path::PathBuf) {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    let origin = r.path.parent().unwrap().join("origin.git");
    r.git(&["init", "-q", "--bare", origin.to_str().unwrap()]);
    r.git(&["remote", "add", "origin", origin.to_str().unwrap()]);
    r.git(&["push", "-q", "-u", "origin", "main"]);
    (r, origin)
}

fn run(r: &TestRepo, a: GitAction) -> ym_git::ActionOutput {
    r.open()
        .run(&a)
        .unwrap_or_else(|e| panic!("{} failed: {e}", a.title()))
}

fn head_branch(r: &TestRepo) -> Option<String> {
    r.open().head().unwrap().branch_name().map(str::to_string)
}

#[test]
fn titles() {
    let m = GitAction::Merge {
        target: "feature/login".into(),
        options: MergeOptions::default(),
    };
    assert_eq!(
        m.title_with_head(Some("dev")),
        "Merging feature/login into dev"
    );
    assert_eq!(m.title(), "Merging feature/login into the current branch");
    assert_eq!(
        GitAction::StashPop {
            index: 2,
            reinstate_index: false
        }
        .title(),
        "Popping stash@{2}"
    );
    assert_eq!(
        GitAction::CheckoutCommit {
            id: "0123456789abcdef0123456789abcdef01234567".into()
        }
        .title(),
        "Checking out commit 01234567"
    );
}

#[test]
fn args_are_exact() {
    let a = GitAction::Merge {
        target: "x".into(),
        options: MergeOptions {
            no_fast_forward: true,
            squash: true,
            no_commit: true,
        },
    };
    assert_eq!(
        a.args(),
        ["merge", "--no-edit", "--squash", "--no-commit", "x"]
    );
    let p = GitAction::Push {
        remote: "origin".into(),
        branch: "main".into(),
        options: PushOptions {
            set_upstream: true,
            force_with_lease: true,
            force: false,
        },
    };
    assert_eq!(
        p.args(),
        [
            "push",
            "origin",
            "main",
            "--set-upstream",
            "--force-with-lease"
        ]
    );
}

#[test]
fn branches_checkout_rename_delete() {
    let r = TestRepo::new();
    let c1 = r.commit_file("f", "1\n", "one");
    r.commit_file("f", "2\n", "two");
    run(
        &r,
        GitAction::CreateBranch {
            name: "b1".into(),
            at: c1.clone(),
            checkout: false,
            force: false,
        },
    );
    assert_eq!(r.rev("b1"), c1);
    run(
        &r,
        GitAction::CreateBranch {
            name: "b1".into(),
            at: "main".into(),
            checkout: true,
            force: true,
        },
    );
    assert_eq!(head_branch(&r).as_deref(), Some("b1"));
    run(
        &r,
        GitAction::CreateBranch {
            name: "b2".into(),
            at: c1.clone(),
            checkout: true,
            force: false,
        },
    );
    assert_eq!(r.rev("HEAD"), c1);
    run(
        &r,
        GitAction::CheckoutBranch {
            name: "main".into(),
        },
    );
    assert_eq!(head_branch(&r).as_deref(), Some("main"));
    run(
        &r,
        GitAction::RenameBranch {
            old: "b2".into(),
            new: "b3".into(),
        },
    );
    // b3 is not merged into main? It is (c1 is an ancestor) -> plain delete works.
    run(
        &r,
        GitAction::DeleteBranch {
            name: "b3".into(),
            force: false,
        },
    );
    run(&r, GitAction::CheckoutCommit { id: c1.clone() });
    assert_eq!(r.open().head().unwrap(), HeadState::Detached { target: c1 });
    run(
        &r,
        GitAction::CheckoutBranch {
            name: "main".into(),
        },
    );

    // Unmerged branch: -d fails with git's message, -D works.
    r.git(&["checkout", "-q", "-b", "unmerged"]);
    r.commit_file("u", "1\n", "u");
    r.git(&["checkout", "-q", "main"]);
    let err = r
        .open()
        .run(&GitAction::DeleteBranch {
            name: "unmerged".into(),
            force: false,
        })
        .unwrap_err();
    assert!(err.to_string().contains("not fully merged"), "{err}");
    run(
        &r,
        GitAction::DeleteBranch {
            name: "unmerged".into(),
            force: true,
        },
    );
}

#[test]
fn merge_variants_and_conflicts() {
    let r = TestRepo::new();
    r.commit_file("f", "base\n", "base");
    r.git(&["checkout", "-q", "-b", "feat"]);
    r.commit_file("g", "1\n", "feat 1");
    r.git(&["checkout", "-q", "main"]);
    let repo = r.open();
    assert_eq!(repo.count_commits("HEAD", "feat").unwrap(), 1);
    assert!(repo.is_ancestor("HEAD", "feat").unwrap());
    assert!(!repo.is_ancestor("feat", "HEAD").unwrap());

    // no-ff merge creates a merge commit even though fast-forward is possible.
    run(
        &r,
        GitAction::Merge {
            target: "feat".into(),
            options: MergeOptions {
                no_fast_forward: true,
                ..Default::default()
            },
        },
    );
    let s = r.snapshot();
    assert_eq!(s.commits[0].parents.len(), 2);

    // Squash: a single new commit with one parent, message names the branch.
    r.git(&["checkout", "-q", "feat"]);
    r.commit_file("g", "2\n", "feat 2");
    r.git(&["checkout", "-q", "main"]);
    run(
        &r,
        GitAction::Merge {
            target: "feat".into(),
            options: MergeOptions {
                squash: true,
                ..Default::default()
            },
        },
    );
    let s = r.snapshot();
    assert_eq!(s.commits[0].parents.len(), 1);
    assert_eq!(s.commits[0].summary, "Merge branch 'feat'");
    assert!(s.status.unwrap().is_clean());

    // No-commit: changes staged, MERGE_HEAD present, continue commits.
    r.git(&["checkout", "-q", "feat"]);
    r.commit_file("h", "1\n", "feat 3");
    r.git(&["checkout", "-q", "main"]);
    run(
        &r,
        GitAction::Merge {
            target: "feat".into(),
            options: MergeOptions {
                no_fast_forward: true,
                no_commit: true,
                ..Default::default()
            },
        },
    );
    assert_eq!(r.snapshot().operation, Some(RepoOperation::Merge));
    run(&r, GitAction::MergeContinue);
    let s = r.snapshot();
    assert_eq!(s.operation, None);
    assert_eq!(s.commits[0].parents.len(), 2);

    // Conflict: error mentions the conflict, repo stays in merge state, abort works.
    r.git(&["checkout", "-q", "feat"]);
    r.commit_file("f", "feat\n", "conflicting");
    r.git(&["checkout", "-q", "main"]);
    r.commit_file("f", "main\n", "conflicting too");
    let err = r
        .open()
        .run(&GitAction::Merge {
            target: "feat".into(),
            options: MergeOptions::default(),
        })
        .unwrap_err();
    assert!(err.is_conflict());
    assert!(err.to_string().contains("CONFLICT"), "{err}");
    assert_eq!(r.open().conflicted_paths().unwrap(), vec!["f".to_string()]);
    let s = r.snapshot();
    assert_eq!(s.operation, Some(RepoOperation::Merge));
    assert_eq!(s.status.unwrap().conflicted, 1);
    run(&r, GitAction::MergeAbort);
    assert_eq!(r.snapshot().operation, None);

    // Squash conflict (no MERGE_HEAD) can be aborted too.
    let err = r
        .open()
        .run(&GitAction::Merge {
            target: "feat".into(),
            options: MergeOptions {
                squash: true,
                ..Default::default()
            },
        })
        .unwrap_err();
    assert!(err.is_conflict());
    run(&r, GitAction::MergeAbort);
    assert!(r.snapshot().status.unwrap().is_clean());
}

#[test]
fn tags() {
    let (r, origin) = with_origin();
    run(
        &r,
        GitAction::CreateTag {
            name: "light".into(),
            at: "HEAD".into(),
            message: None,
            force: false,
        },
    );
    run(
        &r,
        GitAction::CreateTag {
            name: "annot".into(),
            at: "main".into(),
            message: Some("Release notes".into()),
            force: false,
        },
    );
    run(
        &r,
        GitAction::CreateTag {
            name: "light".into(),
            at: "HEAD".into(),
            message: None,
            force: true,
        },
    );
    let s = r.snapshot();
    assert!(
        s.refs
            .iter()
            .any(|x| x.name == "annot" && x.kind == RefKind::Tag { annotated: true })
    );
    run(
        &r,
        GitAction::PushTag {
            remote: "origin".into(),
            name: "annot".into(),
        },
    );
    let remote = TestRepo::at(&origin);
    assert!(remote.git_ok(&["rev-parse", "--verify", "refs/tags/annot"]));
    run(
        &r,
        GitAction::DeleteRemoteTag {
            remote: "origin".into(),
            name: "annot".into(),
        },
    );
    assert!(!remote.git_ok(&["rev-parse", "--verify", "refs/tags/annot"]));
    run(
        &r,
        GitAction::DeleteTag {
            name: "annot".into(),
        },
    );
    assert!(!r.snapshot().refs.iter().any(|x| x.name == "annot"));
}

#[test]
fn push_pull_fetch_into_local_and_remote_branches() {
    let (r, origin) = with_origin();
    // Push a new branch with upstream.
    r.git(&["checkout", "-q", "-b", "topic"]);
    r.commit_file("t", "1\n", "topic");
    run(
        &r,
        GitAction::Push {
            remote: "origin".into(),
            branch: "topic".into(),
            options: PushOptions {
                set_upstream: true,
                ..Default::default()
            },
        },
    );
    let s = r.snapshot();
    let topic = s.refs.iter().find(|x| x.name == "topic").unwrap();
    assert_eq!(topic.upstream.as_ref().unwrap().name, "origin/topic");

    // Someone else pushes to main.
    let clone = r.path.parent().unwrap().join("clone");
    r.git(&[
        "clone",
        "-q",
        origin.to_str().unwrap(),
        clone.to_str().unwrap(),
    ]);
    let c = TestRepo::at(&clone);
    let remote_main = c.commit_file("r", "1\n", "remote main");
    c.git(&["push", "-q", "origin", "main"]);

    // Fast-forward the non-checked-out main.
    run(
        &r,
        GitAction::FetchIntoLocal {
            remote: "origin".into(),
            remote_branch: "main".into(),
            local_branch: "main".into(),
            force: false,
        },
    );
    assert_eq!(r.rev("main"), remote_main);

    // Pull into the current branch (topic) with --no-ff.
    run(
        &r,
        GitAction::Pull {
            remote: "origin".into(),
            branch: "main".into(),
            no_fast_forward: true,
            squash: false,
        },
    );
    assert_eq!(r.snapshot().commits[0].parents.len(), 2);

    // Pull with squash commits the result.
    let more = c.commit_file("r", "2\n", "remote main 2");
    c.git(&["push", "-q", "origin", "main"]);
    run(
        &r,
        GitAction::Pull {
            remote: "origin".into(),
            branch: "main".into(),
            no_fast_forward: false,
            squash: true,
        },
    );
    let s = r.snapshot();
    assert_eq!(s.commits[0].summary, "Merge branch 'origin/main'");
    assert_ne!(s.commits[0].id, more);

    // Force-with-lease push after amending.
    r.git(&["commit", "-q", "--amend", "-m", "amended"]);
    run(
        &r,
        GitAction::Push {
            remote: "origin".into(),
            branch: "topic".into(),
            options: PushOptions {
                force_with_lease: true,
                ..Default::default()
            },
        },
    );

    // Check out a remote branch as a new tracking branch.
    c.git(&["checkout", "-q", "-b", "remote-only"]);
    c.commit_file("x", "1\n", "x");
    c.git(&["push", "-q", "origin", "remote-only"]);
    r.git(&["fetch", "-q", "origin"]);
    run(
        &r,
        GitAction::CheckoutRemoteBranch {
            remote_branch: "origin/remote-only".into(),
            local: "ro".into(),
        },
    );
    let s = r.snapshot();
    assert_eq!(s.head.branch_name(), Some("ro"));
    let ro = s.refs.iter().find(|x| x.name == "ro").unwrap();
    assert_eq!(ro.upstream.as_ref().unwrap().name, "origin/remote-only");

    // Delete remote branch; deleting again falls back to removing the stale ref.
    run(
        &r,
        GitAction::DeleteRemoteBranch {
            remote: "origin".into(),
            name: "remote-only".into(),
        },
    );
    assert!(
        !r.snapshot()
            .refs
            .iter()
            .any(|x| x.name == "origin/remote-only")
    );
    r.git(&["update-ref", "refs/remotes/origin/stale", "HEAD"]);
    run(
        &r,
        GitAction::DeleteRemoteBranch {
            remote: "origin".into(),
            name: "stale".into(),
        },
    );
    assert!(!r.snapshot().refs.iter().any(|x| x.name == "origin/stale"));
}

#[test]
fn push_failure_carries_output() {
    let (r, _origin) = with_origin();
    let err = r
        .open()
        .run(&GitAction::Push {
            remote: "nope".into(),
            branch: "main".into(),
            options: PushOptions::default(),
        })
        .unwrap_err();
    match err {
        ym_git::Error::Command {
            stderr, command, ..
        } => {
            assert!(stderr.contains("nope"), "{stderr}");
            assert!(command.starts_with("push nope main"));
        }
        e => panic!("unexpected {e:?}"),
    }
}

#[test]
fn stash_actions() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    r.write("f", "2\n");
    r.write("u", "u\n");
    run(
        &r,
        GitAction::StashPush {
            message: Some("my stash".into()),
            include_untracked: true,
        },
    );
    let s = r.snapshot();
    assert_eq!(s.stashes.len(), 1);
    assert!(s.stashes[0].message.contains("my stash"));
    assert!(s.status.unwrap().is_clean());

    run(
        &r,
        GitAction::StashApply {
            index: 0,
            reinstate_index: false,
        },
    );
    assert!(!r.snapshot().status.unwrap().is_clean());
    r.git(&["reset", "-q", "--hard"]);
    r.git(&["clean", "-qfd"]);
    run(
        &r,
        GitAction::StashPop {
            index: 0,
            reinstate_index: true,
        },
    );
    let s = r.snapshot();
    assert!(s.stashes.is_empty());

    run(
        &r,
        GitAction::StashPush {
            message: None,
            include_untracked: false,
        },
    );
    run(
        &r,
        GitAction::StashBranch {
            index: 0,
            branch: "from-stash".into(),
        },
    );
    let s = r.snapshot();
    assert_eq!(s.head.branch_name(), Some("from-stash"));
    assert!(s.stashes.is_empty());

    r.write("f", "3\n");
    run(
        &r,
        GitAction::StashPush {
            message: None,
            include_untracked: false,
        },
    );
    run(&r, GitAction::StashDrop { index: 0 });
    assert!(r.snapshot().stashes.is_empty());
}

#[test]
fn cherry_pick_revert_reset() {
    let r = TestRepo::new();
    let base = r.commit_file("f", "1\n", "one");
    r.git(&["checkout", "-q", "-b", "side"]);
    let pick = r.commit_file("g", "1\n", "to pick");
    r.git(&["checkout", "-q", "main"]);
    run(
        &r,
        GitAction::CherryPick {
            id: pick.clone(),
            record_origin: true,
            no_commit: false,
        },
    );
    let d = r
        .open()
        .details(&DiffTarget::Commit(r.rev("HEAD")))
        .unwrap();
    assert!(d.message.contains("cherry picked from commit"));

    run(&r, GitAction::Revert { id: r.rev("HEAD") });
    assert_eq!(r.snapshot().commits[0].summary, "Revert \"to pick\"");

    // Cherry-pick / revert of a merge commit uses the first parent.
    r.git(&["merge", "-q", "--no-ff", "side", "-m", "merge side"]);
    let merge = r.rev("HEAD");
    run(&r, GitAction::Revert { id: merge.clone() });
    r.git(&["checkout", "-q", "-b", "picker", &base]);
    run(
        &r,
        GitAction::CherryPick {
            id: merge,
            record_origin: false,
            no_commit: true,
        },
    );
    assert!(!r.snapshot().status.unwrap().is_clean());

    for mode in [ResetMode::Hard, ResetMode::Mixed, ResetMode::Soft] {
        run(
            &r,
            GitAction::Reset {
                target: base.clone(),
                mode,
            },
        );
    }
    assert_eq!(r.rev("HEAD"), base);
}
