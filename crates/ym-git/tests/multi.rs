//! Pull with submodules and checkout across submodules / repositories.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::TestRepo;
use ym_git::multi::*;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {} failed: {}{}",
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn head_branch(dir: &Path) -> String {
    git(dir, &["branch", "--show-current"])
}

fn rev(dir: &Path, r: &str) -> String {
    git(dir, &["rev-parse", r])
}

/// A bare repository `<name>.git` in `base` with one commit on `main`
/// (pushed from a scratch clone `seed-<name>`), optionally with submodules
/// (path, bare url).
fn seeded_bare(base: &Path, name: &str, subs: &[(&str, &Path)]) -> PathBuf {
    let bare = base.join(format!("{name}.git"));
    git(
        base,
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    let seed = base.join(format!("seed-{name}"));
    git(base, &["init", "-q", "-b", "main", seed.to_str().unwrap()]);
    std::fs::write(seed.join("f.txt"), format!("{name} 1\n")).unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-q", "-m", "init"]);
    for (path, url) in subs {
        git(
            &seed,
            &["submodule", "add", "-q", url.to_str().unwrap(), path],
        );
    }
    if !subs.is_empty() {
        git(&seed, &["commit", "-q", "-m", "add submodules"]);
    }
    git(&seed, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&seed, &["push", "-q", "origin", "main"]);
    bare
}

/// Push one more commit to `bare`'s main (from its seed clone).
fn push_update(base: &Path, name: &str) -> String {
    let seed = base.join(format!("seed-{name}"));
    std::fs::write(seed.join("g.txt"), "update\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-q", "-m", "update"]);
    git(&seed, &["push", "-q", "origin", "main"]);
    rev(&seed, "HEAD")
}

/// Check out `main` tracking `origin/main` in a (detached) submodule.
fn on_main(dir: &Path) {
    git(
        dir,
        &["checkout", "-q", "-B", "main", "--track", "origin/main"],
    );
}

struct World {
    _anchor: TestRepo,
    base: PathBuf,
    work: PathBuf,
}

/// main.git with submodules libs/a (containing nested `n`), libs/b, libs/c;
/// cloned recursively into `work`. a, n and b are on `main` with upstream,
/// c is detached.
fn world() -> World {
    let anchor = TestRepo::new();
    let base = anchor.path.parent().unwrap().to_path_buf();
    let n = seeded_bare(&base, "n", &[]);
    let a = seeded_bare(&base, "a", &[("n", &n)]);
    let b = seeded_bare(&base, "b", &[]);
    let c = seeded_bare(&base, "c", &[]);
    seeded_bare(
        &base,
        "main",
        &[("libs/a", &a), ("libs/b", &b), ("libs/c", &c)],
    );
    let work = base.join("work");
    git(
        &base,
        &[
            "clone",
            "-q",
            "--recurse-submodules",
            base.join("main.git").to_str().unwrap(),
            work.to_str().unwrap(),
        ],
    );
    on_main(&work.join("libs/a"));
    on_main(&work.join("libs/a/n"));
    on_main(&work.join("libs/b"));
    World {
        _anchor: anchor,
        base,
        work,
    }
}

fn find<'a>(results: &'a [StepResult], label: &str) -> &'a StepResult {
    results
        .iter()
        .find(|r| r.label == label)
        .unwrap_or_else(|| panic!("no result for {label}: {results:#?}"))
}

#[test]
fn discover_lists_nested_submodules() {
    let w = world();
    let t = discover(&w.work, "work", true, true);
    let labels: Vec<_> = t.iter().map(|t| (t.label.as_str(), t.depth)).collect();
    assert_eq!(
        labels,
        vec![
            ("work", 0),
            ("libs/a", 1),
            ("libs/a/n", 2),
            ("libs/b", 1),
            ("libs/c", 1)
        ]
    );
    let t = discover(&w.work, "work", true, false);
    assert_eq!(t[2].label, "work/libs/a/n");
}

#[test]
fn pull_updates_main_and_branch_submodules_and_skips_detached() {
    let w = world();
    let main_new = push_update(&w.base, "main");
    let a_new = push_update(&w.base, "a");
    let n_new = push_update(&w.base, "n");
    let b_new = push_update(&w.base, "b");
    push_update(&w.base, "c");
    let c_before = rev(&w.work.join("libs/c"), "HEAD");

    let mut progress = Vec::new();
    let results = pull_with_submodules(&w.work, "work", &mut |p| progress.push(p));

    assert_eq!(results.len(), 5, "{results:#?}");
    assert!(matches!(find(&results, "work").status, StepStatus::Done(_)));
    assert_eq!(rev(&w.work, "HEAD"), main_new);
    assert_eq!(rev(&w.work.join("libs/a"), "HEAD"), a_new);
    assert_eq!(rev(&w.work.join("libs/a/n"), "HEAD"), n_new);
    assert_eq!(rev(&w.work.join("libs/b"), "HEAD"), b_new);
    assert_eq!(
        find(&results, "libs/c").status,
        StepStatus::Skipped("detached".into())
    );
    assert_eq!(rev(&w.work.join("libs/c"), "HEAD"), c_before);
    // Progress: only the four pulls, in order.
    let labels: Vec<_> = progress
        .iter()
        .map(|p| (p.index, p.total, p.label.as_str()))
        .collect();
    assert_eq!(
        labels,
        vec![
            (1, 4, "work"),
            (2, 4, "libs/a"),
            (3, 4, "libs/a/n"),
            (4, 4, "libs/b")
        ]
    );

    // Second run: everything up to date.
    let again = pull_with_submodules(&w.work, "work", &mut |_| {});
    assert_eq!(
        find(&again, "libs/b").status,
        StepStatus::Done("already up to date".into())
    );
}

#[test]
fn one_failing_submodule_does_not_stop_the_others() {
    let w = world();
    let a_new = push_update(&w.base, "a");
    push_update(&w.base, "b");
    let n_new = push_update(&w.base, "n");
    // b's remote is gone; and a submodule without upstream.
    git(
        &w.work.join("libs/b"),
        &["remote", "set-url", "origin", "/nonexistent/b.git"],
    );
    git(
        &w.work.join("libs/c"),
        &["checkout", "-q", "-b", "local-only"],
    );

    let results = pull_with_submodules(&w.work, "work", &mut |_| {});
    assert!(find(&results, "libs/b").is_failure(), "{results:#?}");
    match &find(&results, "libs/b").status {
        StepStatus::Failed(msg) => assert!(!msg.is_empty()),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        find(&results, "libs/c").status,
        StepStatus::Skipped("local-only has no upstream".into())
    );
    assert_eq!(rev(&w.work.join("libs/a"), "HEAD"), a_new);
    assert_eq!(rev(&w.work.join("libs/a/n"), "HEAD"), n_new);
    assert!(matches!(find(&results, "work").status, StepStatus::Done(_)));
}

#[test]
fn uninitialised_submodules_are_skipped() {
    let w = world();
    let fresh = w.base.join("fresh");
    git(
        &w.base,
        &[
            "clone",
            "-q",
            w.base.join("main.git").to_str().unwrap(),
            fresh.to_str().unwrap(),
        ],
    );
    let results = pull_with_submodules(&fresh, "fresh", &mut |_| {});
    assert_eq!(results.len(), 4, "{results:#?}");
    for l in ["libs/a", "libs/b", "libs/c"] {
        assert_eq!(
            find(&results, l).status,
            StepStatus::Skipped("not initialised".into())
        );
    }
}

#[test]
fn checkout_across_submodules_and_repositories() {
    let w = world();
    let name = "feature/x";
    // main: has feature/x locally (the caller checks it out itself).
    git(&w.work, &["checkout", "-q", "-b", name]);
    // libs/a: local branch.
    git(&w.work.join("libs/a"), &["branch", name]);
    // libs/a/n: only on the remote.
    let seed_n = w.base.join("seed-n");
    git(&seed_n, &["push", "-q", "origin", &format!("main:{name}")]);
    git(&w.work.join("libs/a/n"), &["fetch", "-q", "origin"]);
    // libs/b: no such branch; libs/c: detached, has the branch locally.
    git(&w.work.join("libs/c"), &["branch", name]);

    // Second repository: already on it.
    let other = w.base.join("other");
    git(
        &w.base,
        &[
            "clone",
            "-q",
            w.base.join("b.git").to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    git(&other, &["checkout", "-q", "-b", name]);
    // Third repository: has the branch, but a dirty file blocks the checkout.
    let dirty = w.base.join("dirty");
    git(
        &w.base,
        &[
            "clone",
            "-q",
            w.base.join("c.git").to_str().unwrap(),
            dirty.to_str().unwrap(),
        ],
    );
    git(&dirty, &["checkout", "-q", "-b", name]);
    std::fs::write(dirty.join("f.txt"), "changed on branch\n").unwrap();
    git(&dirty, &["commit", "-q", "-am", "branch change"]);
    git(&dirty, &["checkout", "-q", "main"]);
    std::fs::write(dirty.join("f.txt"), "local edit\n").unwrap();

    let roots = vec![
        CheckoutRoot {
            path: w.work.clone(),
            label: "work".into(),
            include_self: false,
        },
        CheckoutRoot {
            path: other.clone(),
            label: "other".into(),
            include_self: true,
        },
        CheckoutRoot {
            path: dirty.clone(),
            label: "dirty".into(),
            include_self: true,
        },
    ];
    let opts = CheckoutOptions {
        submodules: true,
        create_tracking: true,
        ..Default::default()
    };
    let goal = CheckoutGoal::Branch(name.into());
    let steps = plan_checkout(&roots, &goal, &opts);
    let plan: Vec<_> = steps
        .iter()
        .map(|s| (s.label.as_str(), &s.action))
        .collect();
    assert_eq!(
        plan,
        vec![
            (
                "libs/a",
                &PlannedAction::Checkout {
                    name: name.to_string()
                }
            ),
            (
                "libs/a/n",
                &PlannedAction::CreateTracking {
                    remote_branch: format!("origin/{name}"),
                    local: name.to_string()
                }
            ),
            (
                "libs/b",
                &PlannedAction::Skip {
                    reason: format!("no branch {name}")
                }
            ),
            (
                "libs/c",
                &PlannedAction::Checkout {
                    name: name.to_string()
                }
            ),
            (
                "other",
                &PlannedAction::Nothing {
                    reason: format!("already on {name}")
                }
            ),
            (
                "dirty",
                &PlannedAction::Checkout {
                    name: name.to_string()
                }
            ),
        ]
    );
    // Without tracking branches the remote-only one is skipped.
    let no_track = plan_checkout(
        &roots[..1],
        &goal,
        &CheckoutOptions {
            submodules: true,
            ..Default::default()
        },
    );
    assert_eq!(
        no_track[1].action,
        PlannedAction::Skip {
            reason: format!("only origin/{name} exists")
        }
    );

    let mut progress = Vec::new();
    let results = run_steps(&steps, &mut |p| progress.push(p.label));
    assert_eq!(progress, vec!["libs/a", "libs/a/n", "libs/c", "dirty"]);
    assert_eq!(head_branch(&w.work.join("libs/a")), name);
    assert_eq!(head_branch(&w.work.join("libs/a/n")), name);
    assert_eq!(
        git(
            &w.work.join("libs/a/n"),
            &["rev-parse", "--abbrev-ref", &format!("{name}@{{u}}")]
        ),
        format!("origin/{name}")
    );
    assert_eq!(head_branch(&w.work.join("libs/b")), "main");
    assert_eq!(head_branch(&w.work.join("libs/c")), name);
    assert_eq!(head_branch(&other), name);
    assert!(find(&results, "dirty").is_failure(), "{results:#?}");
    assert_eq!(head_branch(&dirty), "main");
    assert!(find(&results, "libs/b").is_skip());
    assert_eq!(
        find(&results, "other").status,
        StepStatus::Unchanged(format!("already on {name}"))
    );

    // Without submodules: only the other repositories.
    let flat = plan_checkout(
        &roots,
        &goal,
        &CheckoutOptions {
            create_tracking: true,
            ..Default::default()
        },
    );
    let labels: Vec<_> = flat.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels, vec!["other", "dirty"]);
}

#[test]
fn other_repositories_submodules_are_labelled_with_the_repo() {
    let w = world();
    let roots = vec![
        CheckoutRoot {
            path: w.work.join("libs/b"),
            label: "b".into(),
            include_self: false,
        },
        CheckoutRoot {
            path: w.work.clone(),
            label: "work".into(),
            include_self: true,
        },
        // Same repository again (e.g. a submodule also opened on its own).
        CheckoutRoot {
            path: w.work.join("libs/a"),
            label: "a".into(),
            include_self: true,
        },
    ];
    let steps = plan_checkout(
        &roots,
        &CheckoutGoal::Branch("feature/none".into()),
        &CheckoutOptions {
            submodules: true,
            create_tracking: true,
            ..Default::default()
        },
    );
    let labels: Vec<_> = steps.iter().map(|s| s.label.as_str()).collect();
    // libs/b is the first root (excluded), so it is not planned again.
    assert_eq!(
        labels,
        vec!["work", "work/libs/a", "work/libs/a/n", "work/libs/c"]
    );
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap()
}

#[test]
fn default_branch_resolution() {
    let w = world();
    let work = ym_git::Repo::open(&w.work).unwrap();
    // origin/HEAD from the clone.
    let d = work.default_branch(None).unwrap();
    assert_eq!(
        (d.name.as_str(), d.source),
        ("main", DefaultSource::RemoteHead)
    );
    let d = work.default_branch(Some("dev")).unwrap();
    assert_eq!(
        (d.name.as_str(), d.source),
        ("dev", DefaultSource::Override)
    );
    // Submodule: `.gitmodules` branch wins over its origin/HEAD.
    git(
        &w.work,
        &[
            "config",
            "-f",
            ".gitmodules",
            "submodule.libs/b.branch",
            "release",
        ],
    );
    let b = ym_git::Repo::open(w.work.join("libs/b")).unwrap();
    let d = b.default_branch(None).unwrap();
    assert_eq!(
        (d.name.as_str(), d.source),
        ("release", DefaultSource::Gitmodules)
    );
    // `.` means "same as the parent": ignored.
    git(
        &w.work,
        &[
            "config",
            "-f",
            ".gitmodules",
            "submodule.libs/b.branch",
            ".",
        ],
    );
    let d = b.default_branch(None).unwrap();
    assert_eq!(d.source, DefaultSource::RemoteHead);
    // No remote HEAD: guessed from existing branches.
    let seed = ym_git::Repo::open(w.base.join("seed-n")).unwrap();
    let d = seed.default_branch(None).unwrap();
    assert_eq!((d.name.as_str(), d.source), ("main", DefaultSource::Guess));
}

/// work's default is `dev` (override); the submodules' default is `main`.
fn world_with_dev_default() -> (World, CheckoutOptions) {
    let w = world();
    git(&w.work, &["checkout", "-q", "-b", "dev"]);
    git(
        &w.work.join("libs/b"),
        &["checkout", "-q", "-b", "feature/y"],
    );
    git(&w.work.join("libs/a"), &["branch", "feature/y"]);
    let mut overrides = DefaultOverrides::new();
    overrides.insert(canon(&w.work), "dev".into());
    let opts = CheckoutOptions {
        submodules: true,
        create_tracking: true,
        fallback_to_default: false,
        overrides,
    };
    (w, opts)
}

fn summary(steps: &[PlannedStep]) -> Vec<(String, String, bool)> {
    steps
        .iter()
        .map(|s| {
            let a = match &s.action {
                PlannedAction::Checkout { name } => format!("checkout {name}"),
                PlannedAction::CreateTracking { remote_branch, .. } => {
                    format!("track {remote_branch}")
                }
                PlannedAction::Nothing { reason } | PlannedAction::Skip { reason } => {
                    reason.clone()
                }
                PlannedAction::Pull { .. } => "pull".into(),
                PlannedAction::DeleteLocal { .. } | PlannedAction::DeleteRemote { .. } => {
                    "delete".into()
                }
            };
            (s.label.clone(), a, s.via_default)
        })
        .collect()
}

fn t(l: &str, a: &str, d: bool) -> (String, String, bool) {
    (l.into(), a.into(), d)
}

#[test]
fn checking_out_the_default_branch_moves_others_to_their_default() {
    let (w, opts) = world_with_dev_default();
    let roots = vec![CheckoutRoot {
        path: w.work.clone(),
        label: "work".into(),
        include_self: false,
    }];
    let steps = plan_checkout(&roots, &CheckoutGoal::Branch("dev".into()), &opts);
    assert_eq!(
        summary(&steps),
        vec![
            t("libs/a", "already on main", true),
            t("libs/a/n", "already on main", true),
            t("libs/b", "checkout main", true),
            t("libs/c", "checkout main", true),
        ]
    );
    let results = run_steps(&steps, &mut |_| {});
    assert_eq!(head_branch(&w.work.join("libs/b")), "main");
    assert_eq!(head_branch(&w.work.join("libs/c")), "main");
    assert_eq!(
        find(&results, "libs/b").status,
        StepStatus::Done("checked out main (default)".into())
    );
}

#[test]
fn missing_branch_falls_back_to_the_default_when_asked() {
    let (w, mut opts) = world_with_dev_default();
    let roots = vec![CheckoutRoot {
        path: w.work.clone(),
        label: "work".into(),
        include_self: false,
    }];
    let goal = CheckoutGoal::Branch("feature/y".into());
    let skip = plan_checkout(&roots, &goal, &opts);
    assert_eq!(
        summary(&skip),
        vec![
            t("libs/a", "checkout feature/y", false),
            t("libs/a/n", "no branch feature/y", false),
            t("libs/b", "already on feature/y", false),
            t("libs/c", "no branch feature/y", false),
        ]
    );
    opts.fallback_to_default = true;
    let fallback = plan_checkout(&roots, &goal, &opts);
    assert_eq!(
        summary(&fallback),
        vec![
            t("libs/a", "checkout feature/y", false),
            t("libs/a/n", "already on main", true),
            t("libs/b", "already on feature/y", false),
            t("libs/c", "checkout main", true),
        ]
    );
}

#[test]
fn check_out_default_branches_everywhere() {
    let (w, opts) = world_with_dev_default();
    git(&w.work, &["checkout", "-q", "main"]);
    // libs/c's default per `.gitmodules` is `release`, only on its remote.
    git(
        &w.work,
        &[
            "config",
            "-f",
            ".gitmodules",
            "submodule.libs/c.branch",
            "release",
        ],
    );
    git(
        &w.base.join("seed-c"),
        &["push", "-q", "origin", "main:release"],
    );
    git(&w.work.join("libs/c"), &["fetch", "-q", "origin"]);
    let roots = vec![CheckoutRoot {
        path: w.work.clone(),
        label: "work".into(),
        include_self: true,
    }];
    let steps = plan_checkout(&roots, &CheckoutGoal::Defaults, &opts);
    assert_eq!(
        summary(&steps),
        vec![
            t("work", "checkout dev", true),
            t("libs/a", "already on main", true),
            t("libs/a/n", "already on main", true),
            t("libs/b", "checkout main", true),
            t("libs/c", "track origin/release", true),
        ]
    );
    let results = run_steps(&steps, &mut |_| {});
    assert!(results.iter().all(|r| !r.is_failure()), "{results:#?}");
    assert_eq!(head_branch(&w.work), "dev");
    assert_eq!(head_branch(&w.work.join("libs/c")), "release");
}

#[test]
fn delete_branch_locally_remotely_and_in_submodules() {
    let w = world();
    let a = w.work.join("libs/a");
    let b = w.work.join("libs/b");
    for dir in [&w.work, &a] {
        git(dir, &["branch", "feat/x"]);
        git(dir, &["push", "-q", "origin", "feat/x"]);
    }
    // b has it locally and checked out: git refuses, so it is skipped.
    git(&b, &["checkout", "-q", "-b", "feat/x"]);

    let presence = branch_presence(&w.work, "work", "feat/x");
    assert_eq!(
        presence,
        vec![
            ("work".to_string(), true, true),
            ("work/libs/a".to_string(), true, true),
            ("work/libs/b".to_string(), true, false),
        ]
    );

    // Local only, no submodules: the remote branch stays.
    let only_local = DeleteOptions {
        local: true,
        remote: false,
        force: false,
        submodules: false,
    };
    let steps = plan_delete(&w.work, "work", "feat/x", &only_local);
    assert_eq!(steps.len(), 1);
    let r = run_steps(&steps, &mut |_| {});
    assert!(matches!(r[0].status, StepStatus::Done(_)), "{r:#?}");
    assert!(git(&w.work, &["branch", "--list", "feat/x"]).is_empty());
    assert!(!git(&w.work, &["ls-remote", "--heads", "origin", "feat/x"]).is_empty());

    // Everything else, everywhere.
    let all = DeleteOptions {
        local: true,
        remote: true,
        force: true,
        submodules: true,
    };
    let steps = plan_delete(&w.work, "work", "feat/x", &all);
    let r = run_steps(&steps, &mut |_| {});
    let statuses: Vec<(&str, &StepStatus)> =
        r.iter().map(|s| (s.label.as_str(), &s.status)).collect();
    assert_eq!(
        statuses,
        vec![
            ("work", &StepStatus::Done("deleted origin/feat/x".into())),
            (
                "work/libs/a",
                &StepStatus::Done("deleted local feat/x".into())
            ),
            (
                "work/libs/a",
                &StepStatus::Done("deleted origin/feat/x".into())
            ),
            (
                "work/libs/b",
                &StepStatus::Skipped("feat/x is checked out".into())
            ),
        ]
    );
    for dir in [&w.work, &a] {
        assert!(git(dir, &["ls-remote", "--heads", "origin", "feat/x"]).is_empty());
    }
    assert!(git(&a, &["branch", "--list", "feat/x"]).is_empty());
    assert_eq!(head_branch(&b), "feat/x");
}
