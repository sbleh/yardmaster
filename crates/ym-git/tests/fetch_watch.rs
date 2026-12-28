mod common;

use common::TestRepo;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ym_git::watcher::{ChangeKind, RepoWatcher};

#[test]
fn fetch_reports_progress_and_prunes() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    let origin = r.path.parent().unwrap().join("origin.git");
    r.git(&["init", "-q", "--bare", origin.to_str().unwrap()]);
    r.git(&["remote", "add", "origin", origin.to_str().unwrap()]);
    r.git(&["remote", "add", "second", origin.to_str().unwrap()]);
    r.git(&["push", "-q", "origin", "main"]);
    r.git(&["push", "-q", "origin", "main:doomed"]);

    // Enough content that git reports object counts.
    let clone = r.path.parent().unwrap().join("clone");
    r.git(&[
        "clone",
        "-q",
        origin.to_str().unwrap(),
        clone.to_str().unwrap(),
    ]);
    let c = TestRepo::at(&clone);
    for i in 0..20 {
        c.commit_file(&format!("f{i}"), &"x\n".repeat(i + 1), &format!("c{i}"));
    }
    c.git(&["push", "-q", "origin", "main"]);

    let repo = r.open();
    let mut events = Vec::new();
    repo.fetch(Some("origin"), false, false, &mut |p| events.push(p))
        .unwrap();
    assert!(events.iter().all(|e| e.remote == "origin"), "{events:?}");
    assert!(
        events
            .iter()
            .any(|e| e.phase.contains("objects") && e.fraction.is_some()),
        "{events:?}"
    );
    assert_eq!(r.rev("origin/main"), c.rev("HEAD"));

    c.git(&["push", "-q", "origin", "--delete", "doomed"]);
    let mut events = Vec::new();
    repo.fetch(None, true, false, &mut |p| events.push(p))
        .unwrap();
    assert!(events.iter().any(|e| e.remote == "second"), "{events:?}");
    assert!(!r.git_ok(&["rev-parse", "--verify", "-q", "refs/remotes/origin/doomed"]));

    // Errors carry git's output and never hang.
    let err = repo
        .fetch(Some("missing"), false, false, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("missing"), "{err}");
}

#[test]
fn fetch_never_prompts() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    // An unreachable https remote that would ask for credentials on a terminal.
    r.git(&["remote", "add", "web", "https://127.0.0.1:9/repo.git"]);
    let t = Instant::now();
    let res = r.open().fetch(Some("web"), false, false, &mut |_| {});
    assert!(res.is_err());
    assert!(t.elapsed() < Duration::from_secs(20));
}

type Log = Arc<Mutex<Vec<(Instant, ChangeKind)>>>;

fn watch(r: &TestRepo, debounce: Duration) -> (RepoWatcher, Log) {
    let log: Log = Arc::default();
    let l2 = log.clone();
    let w = RepoWatcher::new(
        &r.path,
        debounce,
        Box::new(move |k| l2.lock().unwrap().push((Instant::now(), k))),
    )
    .unwrap();
    // Let the backend register its watches. macOS can also still report writes
    // from just before the watch started; let those pass and forget them.
    std::thread::sleep(debounce + Duration::from_millis(400));
    log.lock().unwrap().clear();
    (w, log)
}

fn wait_for(log: &Log, n: usize, timeout: Duration) -> Vec<ChangeKind> {
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if log.lock().unwrap().len() >= n {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    log.lock().unwrap().iter().map(|(_, k)| *k).collect()
}

#[test]
fn watcher_debounces_and_classifies() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    r.write(".gitignore", "ignored/\n*.log\n");
    std::fs::create_dir_all(r.path.join("ignored")).unwrap();
    let (_w, log) = watch(&r, Duration::from_millis(300));

    // A burst of work tree writes -> one WorkTree event after the quiet period.
    let start = Instant::now();
    for i in 0..5 {
        r.write("f", &format!("{i}\n"));
        std::thread::sleep(Duration::from_millis(50));
    }
    let got = wait_for(&log, 1, Duration::from_secs(5));
    assert_eq!(got, vec![ChangeKind::WorkTree]);
    let at = log.lock().unwrap()[0].0;
    assert!(at - start >= Duration::from_millis(500), "fired too early");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(log.lock().unwrap().len(), 1, "debounced into one event");

    // Ignored files do not trigger.
    log.lock().unwrap().clear();
    r.write("ignored/x.txt", "x");
    r.write("debug.log", "x");
    std::thread::sleep(Duration::from_millis(700));
    assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());

    // A ref change -> Repository.
    r.git(&["branch", "newbranch"]);
    let got = wait_for(&log, 1, Duration::from_secs(5));
    assert_eq!(got, vec![ChangeKind::Repository]);
}

#[test]
fn watcher_mute_and_grace() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    let (w, log) = watch(&r, Duration::from_millis(100));
    {
        let _g = w.mute(Duration::from_millis(400));
        r.git(&["commit", "-q", "--allow-empty", "-m", "muted"]);
        r.write("f", "muted\n");
        std::thread::sleep(Duration::from_millis(300));
    }
    // Still within grace.
    r.write("f", "grace\n");
    std::thread::sleep(Duration::from_millis(600));
    assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());

    // After the grace period events flow again.
    r.write("f", "after\n");
    let got = wait_for(&log, 1, Duration::from_secs(5));
    assert_eq!(got, vec![ChangeKind::WorkTree]);
}

#[test]
fn watcher_linked_worktree() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    let wt = r.path.parent().unwrap().join("wt");
    r.git(&["worktree", "add", "-q", "-b", "wtb", wt.to_str().unwrap()]);
    let w = TestRepo::at(&wt);
    let (_w, log) = watch(&w, Duration::from_millis(100));
    // HEAD of the linked worktree lives outside its directory.
    w.git(&["commit", "-q", "--allow-empty", "-m", "in worktree"]);
    let got = wait_for(&log, 1, Duration::from_secs(5));
    assert_eq!(got, vec![ChangeKind::Repository]);
}

#[test]
fn watcher_follows_new_directories() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    let (_w, log) = watch(&r, Duration::from_millis(100));
    std::fs::create_dir_all(r.path.join("new/deeper")).unwrap();
    wait_for(&log, 1, Duration::from_secs(5));
    std::thread::sleep(Duration::from_millis(300));
    log.lock().unwrap().clear();
    // A file inside a directory created after the watcher started.
    r.write("new/deeper/file.txt", "x");
    let got = wait_for(&log, 1, Duration::from_secs(5));
    assert_eq!(got, vec![ChangeKind::WorkTree]);
}

#[test]
fn watcher_detects_index_and_stash() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "one");
    r.write("f", "2\n");
    let (_w, log) = watch(&r, Duration::from_millis(100));
    r.git(&["add", "f"]);
    let got = wait_for(&log, 1, Duration::from_secs(5));
    assert_eq!(got, vec![ChangeKind::Repository]);
    std::thread::sleep(Duration::from_millis(300));
    log.lock().unwrap().clear();
    r.git(&["stash", "push", "-q"]);
    let got = wait_for(&log, 1, Duration::from_secs(5));
    assert!(got.contains(&ChangeKind::Repository), "{got:?}");
}
