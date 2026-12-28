mod common;

use common::TestRepo;

#[test]
fn board_cards_against_the_remote_base() {
    let remote = TestRepo::new();
    remote.git(&["checkout", "-q", "-b", "dev"]);
    let base = remote.commit_file("f", "0\n", "base");
    remote.git(&["checkout", "-q", "-b", "alice/feature"]);
    remote.commit_file("a", "1\n", "feature 1");
    remote.commit_file("a", "2\n", "feature 2");
    remote.git(&["checkout", "-q", "dev"]);
    remote.commit_file("f", "1\n", "dev moves on");
    remote.git(&["branch", "merged-one", &base]);

    let tmp = tempfile::tempdir().unwrap();
    let clone_path = tmp.path().join("clone");
    remote.git(&[
        "clone",
        "-q",
        remote.path.to_str().unwrap(),
        clone_path.to_str().unwrap(),
    ]);
    let clone = TestRepo::at(&clone_path);
    clone.git(&["config", "user.name", "Me"]);
    clone.git(&["config", "user.email", "me@x"]);
    // Local branch tracking the remote one, one commit ahead of it.
    clone.git(&[
        "checkout",
        "-q",
        "-b",
        "alice/feature",
        "origin/alice/feature",
    ]);
    clone.commit_file("a", "3\n", "unpushed");
    // Local-only branch.
    clone.git(&["checkout", "-q", "-b", "local-only", "origin/dev"]);
    clone.commit_file("b", "1\n", "mine");

    let b = clone.open().load_board("dev").unwrap();
    assert_eq!(b.base_ref.as_deref(), Some("origin/dev"));
    assert_eq!(b.remote.as_deref(), Some("origin"));
    let card = |n: &str| {
        b.cards
            .iter()
            .find(|c| c.name == n)
            .unwrap_or_else(|| panic!("{n}"))
    };

    let f = card("alice/feature");
    assert!(f.local.is_some() && f.remote.is_some());
    // Counted from the remote tip: 2 own commits, 1 dev commit missing.
    assert_eq!((f.ahead, f.behind), (Some(2), Some(1)));
    let sync = f.sync.unwrap();
    assert_eq!((sync.ahead, sync.behind), (1, 0));
    assert_eq!(f.subject, "feature 2");

    let l = card("local-only");
    assert!(l.remote.is_none() && l.is_head);
    assert_eq!((l.ahead, l.behind), (Some(1), Some(0)));

    let m = card("merged-one");
    assert!(m.local.is_none());
    assert_eq!((m.ahead, m.behind), (Some(0), Some(1)));

    assert_eq!((card("dev").ahead, card("dev").behind), (Some(0), Some(0)));
    assert!(!b.cards.iter().any(|c| c.name == "HEAD"));

    // The per-ref fallback (git < 2.41) counts the same.
    let refs: Vec<String> = b
        .cards
        .iter()
        .map(|c| {
            c.remote
                .as_ref()
                .or(c.local.as_ref())
                .unwrap()
                .full_ref
                .clone()
        })
        .collect();
    let slow = ym_git::board::ahead_behind_per_ref(&clone.open(), "origin/dev", &refs);
    let fast: Vec<Option<(u32, u32)>> = b.cards.iter().map(|c| c.ahead.zip(c.behind)).collect();
    assert_eq!(slow, fast);
}
