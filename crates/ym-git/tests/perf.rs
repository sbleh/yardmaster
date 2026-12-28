//! Performance check on a generated 20k-commit repository.
//!
//! Ignored by default (timing-sensitive). Run with:
//! `cargo test --release -p ym-git --test perf -- --ignored --nocapture`

mod common;

use common::TestRepo;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use ym_core::LogOptions;

/// 20k commits on main, a branch every 100 commits, a tag every 500.
fn fast_import_stream(n: usize) -> Vec<u8> {
    let mut s = Vec::new();
    let mut t = 1_600_000_000u64;
    for i in 1..=n {
        t += 60;
        let data = format!("line {i}\n");
        write!(s, "blob\nmark :{}\ndata {}\n{}\n", 2 * i, data.len(), data).unwrap();
        let msg = format!("commit {i}");
        write!(
            s,
            "commit refs/heads/main\nmark :{}\nauthor A <a@x> {t} +0000\ncommitter A <a@x> {t} +0000\ndata {}\n{}\n",
            2 * i + 1,
            msg.len(),
            msg
        )
        .unwrap();
        if i > 1 {
            writeln!(s, "from :{}", 2 * (i - 1) + 1).unwrap();
        }
        write!(s, "M 100644 :{} f{}.txt\n\n", 2 * i, i % 200).unwrap();
        if i % 100 == 0 {
            write!(s, "reset refs/heads/b{}\nfrom :{}\n\n", i / 100, 2 * i + 1).unwrap();
        }
        if i % 500 == 0 {
            write!(s, "reset refs/tags/v{}\nfrom :{}\n\n", i / 500, 2 * i + 1).unwrap();
        }
    }
    s
}

#[test]
#[ignore]
fn load_snapshot_20k_commits() {
    let r = TestRepo::new();
    let t = Instant::now();
    let mut child = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(&r.path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&fast_import_stream(20_000))
        .unwrap();
    assert!(child.wait().unwrap().success());
    r.git(&["checkout", "-q", "main"]);
    println!("generated 20k commits in {:?}", t.elapsed());

    let repo = r.open();
    let opts = LogOptions {
        max_count: 500,
        ..Default::default()
    };
    let measure = |label: &str| {
        repo.load_snapshot(&opts).unwrap(); // warm up
        let mut times: Vec<Duration> = (0..10)
            .map(|_| {
                let t = Instant::now();
                let s = repo.load_snapshot(&opts).unwrap();
                assert_eq!(s.commits.len(), 500);
                assert!(s.more_available);
                t.elapsed()
            })
            .collect();
        times.sort();
        println!(
            "{label}: min {:?}, median {:?}, max {:?}",
            times[0], times[5], times[9]
        );
        times[5]
    };
    let median = measure("load_snapshot(max_count=500), no commit-graph");
    r.git(&["commit-graph", "write", "--reachable"]);
    let median_cg = measure("load_snapshot(max_count=500), with commit-graph");
    assert!(median < Duration::from_millis(200), "too slow: {median:?}");
    assert!(
        median_cg < Duration::from_millis(200),
        "too slow: {median_cg:?}"
    );
}
