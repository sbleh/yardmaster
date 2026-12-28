//! Load a snapshot and print a summary plus timings.
//!
//! `cargo run --release -p ym-git --example snapshot -- <repo> [max_count] [iterations]`

use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| ".".into());
    let max_count: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(500);
    let iterations: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(5);
    let repo = ym_git::Repo::open(&path)?;
    let opts = ym_core::LogOptions {
        max_count,
        ..Default::default()
    };
    let mut snap = None;
    for i in 0..iterations {
        let t = Instant::now();
        snap = Some(repo.load_snapshot(&opts)?);
        println!("load_snapshot #{i}: {:?}", t.elapsed());
    }
    let Some(snap) = snap else { return Ok(()) };
    println!("head: {:?}", snap.head);
    println!("operation: {:?}", snap.operation);
    println!(
        "commits: {} (more: {}), refs: {}, stashes: {}, remotes: {}",
        snap.commits.len(),
        snap.more_available,
        snap.refs.len(),
        snap.stashes.len(),
        snap.remotes.len()
    );
    for r in &snap.refs {
        println!(
            "  {:?} {} -> {} {:?}",
            r.kind,
            r.name,
            &r.target[..8],
            r.upstream
        );
    }
    for s in &snap.stashes {
        println!(
            "  stash@{{{}}} {} base {}",
            s.index,
            s.message,
            &s.base[..8]
        );
    }
    if let Some(st) = &snap.status {
        println!(
            "status: staged {} unstaged {} untracked {} conflicted {}",
            st.staged, st.unstaged, st.untracked, st.conflicted
        );
    }
    for s in &snap.submodules {
        println!("  submodule {s:?}");
    }
    println!("submodule updates: {:?}", snap.submodule_updates);
    for c in snap.commits.iter().take(5) {
        println!("  {} {}", &c.id[..8], c.summary);
    }
    Ok(())
}
