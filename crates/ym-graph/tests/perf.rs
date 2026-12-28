//! Performance check on a large synthetic history.
//!
//! Run with `cargo test -p ym-graph --release --test perf -- --nocapture`;
//! the time budget is only asserted in optimised builds.

mod common;

use std::time::Instant;

use common::Rng;
use ym_graph::{EdgeStyle, GraphRow, LayoutOptions, Metrics, RowKind, edge_paths, layout};

/// A history resembling a busy repository: a main line, a few dozen
/// concurrently active topic branches that are created from main, receive
/// commits, sometimes merge main back in and are eventually merged into main
/// (or abandoned), plus a handful of long-lived release lines.
/// `new_topic_pct` controls how many topic branches are alive at once
/// (30: ~15 lanes wide, 60: ~40 lanes wide nearly everywhere).
pub fn synthetic_history(n: usize, seed: u64, new_topic_pct: u64) -> Vec<GraphRow> {
    let mut rng = Rng(seed);
    // Generated oldest first; parents[i] are indices < i.
    let mut parents: Vec<Vec<usize>> = Vec::with_capacity(n);
    parents.push(Vec::new());
    let mut main = 0usize;
    let mut topics: Vec<usize> = Vec::new();
    while parents.len() < n {
        let id = parents.len();
        let roll = rng.below(100);
        if roll < 25 || topics.is_empty() {
            if topics.len() < 40 && rng.chance(new_topic_pct) {
                // New topic branch off main.
                parents.push(vec![main]);
                topics.push(id);
            } else {
                parents.push(vec![main]);
                main = id;
            }
        } else if roll < 85 {
            let t = rng.below(topics.len() as u64) as usize;
            parents.push(vec![topics[t]]);
            topics[t] = id;
        } else if roll < 95 {
            // Merge a topic into main.
            let t = rng.below(topics.len() as u64) as usize;
            parents.push(vec![main, topics.swap_remove(t)]);
            main = id;
        } else if roll < 98 {
            // Merge main back into a topic.
            let t = rng.below(topics.len() as u64) as usize;
            parents.push(vec![topics[t], main]);
            topics[t] = id;
        } else {
            // Abandon a topic.
            let t = rng.below(topics.len() as u64) as usize;
            topics.swap_remove(t);
            parents.push(vec![main]);
            main = id;
        }
    }
    (0..n)
        .rev()
        .map(|i| GraphRow {
            id: format!("{i:040x}"),
            parents: parents[i].iter().map(|p| format!("{p:040x}")).collect(),
            kind: RowKind::Commit,
        })
        .collect()
}

fn run(name: &str, new_topic_pct: u64, budget_ms: f64) {
    run_with(name, new_topic_pct, budget_ms, false)
}

fn run_with(name: &str, new_topic_pct: u64, budget_ms: f64, pinned: bool) {
    let n = if cfg!(debug_assertions) {
        10_000
    } else {
        100_000
    };
    let rows = synthetic_history(n, 42, new_topic_pct);
    let opts = LayoutOptions {
        first_parent_only: false,
        head: Some(rows[0].id.clone()),
        // A few long-lived lanes: the newest commit's line plus tips further down.
        pinned: if pinned {
            [0, 7, 31, n / 3, n / 2]
                .iter()
                .map(|&i| rows[i].id.clone())
                .collect()
        } else {
            Vec::new()
        },
    };
    let _ = layout(&rows, &opts); // warm-up
    let mut best = f64::MAX;
    let mut l = None;
    for _ in 0..5 {
        let t = Instant::now();
        let out = layout(&rows, &opts);
        best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        l = Some(out);
    }
    let l = l.unwrap();
    let segs: usize = l.edges.iter().map(|e| e.segments.len()).sum();
    println!(
        "[{name}] layout {n} rows: {best:.1} ms, max width {}, {} edges, {} segments",
        l.max_width,
        l.edges.len(),
        segs
    );

    // Painting a visible window must be cheap regardless of history size.
    let m = Metrics {
        lane_width: 16.0,
        row_height: 24.0,
        offset_x: 12.0,
    };
    let t = Instant::now();
    let mut items = 0;
    let mut frames = 0;
    for start in (0..n as u32 - 50).step_by(997) {
        let range = start..start + 50;
        items += l.segments_in(range.clone()).count();
        for e in l.edges_in(range.clone()) {
            items += edge_paths(&l.edges[e], range.clone(), EdgeStyle::Rounded, &m).len();
        }
        frames += 1;
    }
    let per_frame = t.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    println!(
        "[{name}] visible window (50 rows): {per_frame:.3} ms per frame ({items} items total)"
    );

    if !cfg!(debug_assertions) {
        assert!(best < budget_ms, "layout took {best:.1} ms");
        assert!(per_frame < 1.0, "window query took {per_frame:.3} ms");
    }
}

#[test]
fn layout_100k_rows_typical() {
    run("typical", 30, 100.0);
}

#[test]
fn layout_100k_rows_wide() {
    run("wide", 60, 200.0);
}

#[test]
fn layout_100k_rows_with_pinned_lanes() {
    run_with("pinned", 30, 100.0, true);
}
