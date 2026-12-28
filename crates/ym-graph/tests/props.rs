//! Property tests over random DAGs (no external deps: a tiny PRNG).

mod common;

use common::Rng;
use ym_graph::{GraphLayout, GraphRow, LayoutOptions, RowKind, layout};

/// Random rows in display order: parents are mostly below, sometimes
/// missing, duplicated, above the child (bogus order) or octopus-sized.
fn random_rows(rng: &mut Rng, n: usize) -> Vec<GraphRow> {
    let uncommitted = n > 1 && rng.chance(30);
    (0..n)
        .map(|i| {
            let kind = if uncommitted && i == 0 {
                RowKind::Uncommitted
            } else if rng.chance(5) {
                RowKind::Stash
            } else {
                RowKind::Commit
            };
            let count = match rng.below(100) {
                0..=9 => 0,
                10..=74 => 1,
                75..=94 => 2,
                _ => 3 + rng.below(3) as usize,
            };
            let parents = (0..count)
                .map(|_| match rng.below(20) {
                    0 => format!("missing{}", rng.below(5)),
                    1 => format!("r{}", rng.below(n as u64)),
                    _ => {
                        let span = (n - i).max(1) as u64;
                        let reach = if rng.chance(80) { 4 } else { span };
                        let near = rng.below(span.min(reach));
                        format!("r{}", i as u64 + 1 + near)
                    }
                })
                .collect();
            GraphRow {
                id: format!("r{i}"),
                parents,
                kind,
            }
        })
        .collect()
}

fn check_invariants(rows: &[GraphRow], l: &GraphLayout, opts: &LayoutOptions) {
    let n = rows.len() as u32;
    assert_eq!(l.rows.len(), rows.len());
    let mut max = 0;
    for r in &l.rows {
        assert!(r.lane < r.width, "node lane inside width");
        max = max.max(r.width);
    }
    assert_eq!(l.max_width, max);

    // Occupancy per row: every lane is used by at most one node, and every
    // segment endpoint is inside the row's width.
    for e in &l.edges {
        assert!(!e.segments.is_empty());
        for (k, s) in e.segments.iter().enumerate() {
            assert_eq!(s.to.row, s.from.row + 1, "segment spans exactly one row");
            assert!(s.from.row < n);
            assert!(s.from.lane < l.rows[s.from.row as usize].width);
            if s.to.row < n {
                assert!(s.to.lane < l.rows[s.to.row as usize].width);
            } else {
                assert!(e.open_ended && k + 1 == e.segments.len());
                assert_eq!(s.from.lane, s.to.lane);
            }
            if k > 0 {
                assert_eq!(e.segments[k - 1].to, s.from, "edge is continuous");
            }
        }
        if e.open_ended {
            assert_eq!(e.segments.last().unwrap().to.row, n);
        } else {
            // Closed edges end at a node, or join another line of their colour.
            let end = e.segments.last().unwrap().to;
            let on_node = l.rows[end.row as usize].lane == end.lane;
            let joins = l.edges.iter().any(|o| {
                !std::ptr::eq(o, e)
                    && o.color == e.color
                    && o.segments.iter().any(|s| s.from == end || s.to == end)
            });
            assert!(on_node || joins, "edge ends nowhere: {end:?}");
        }
        // Edges start at a node.
        let start = e.segments[0].from;
        assert_eq!(
            l.rows[start.row as usize].lane, start.lane,
            "edge starts at a node"
        );
        // Uncommitted segments only come from the uncommitted row's line.
        for s in &e.segments {
            if s.uncommitted {
                assert_eq!(rows[0].kind, RowKind::Uncommitted);
            }
        }
    }
    // An edge may only pass through a node's lane when that node lies on the
    // edge's own path (first-parent chain): same colour, and the edge leaves
    // the node towards one of its parents.
    for e in &l.edges {
        for w in e.segments.windows(2) {
            let mid = w[0].to;
            let node = &l.rows[mid.row as usize];
            if node.lane == mid.lane {
                assert_eq!(
                    node.color, e.color,
                    "edge passes through a foreign node at row {}",
                    mid.row
                );
                assert!(!l.parent_rows(mid.row as usize).is_empty() || e.open_ended);
            }
        }
    }

    // Lane exclusivity: a (row, lane) cell touched by several edges is either
    // that row's node or a join point of lines with the same colour.
    let mut cells: std::collections::HashMap<(u32, u16), Vec<(usize, u16)>> = Default::default();
    for (ei, e) in l.edges.iter().enumerate() {
        for s in &e.segments {
            for p in [s.from, s.to] {
                let v = cells.entry((p.row, p.lane)).or_default();
                if !v.iter().any(|&(o, _)| o == ei) {
                    v.push((ei, e.color));
                }
            }
        }
    }
    for (&(row, lane), users) in &cells {
        if users.len() > 1 && row < n && l.rows[row as usize].lane != lane {
            assert!(
                users.iter().all(|&(_, c)| c == users[0].1),
                "lane {lane} at row {row} shared: {users:?}"
            );
        }
    }

    // Every loaded parent link is drawn: an edge (or chain of edges) leaves the
    // child. Weak check: each row with an unfiltered loaded parent has
    // at least one segment starting at it.
    for (i, _) in rows.iter().enumerate() {
        let has_parent = !l.parent_rows(i).is_empty();
        if has_parent {
            assert!(
                l.segments_in(i as u32..i as u32 + 1)
                    .any(|(_, s)| s.from.row == i as u32),
                "row {i} has a parent but no line leaves it"
            );
        }
        for &p in l.parent_rows(i) {
            assert!(p as usize > i);
            assert!(l.child_rows(p as usize).contains(&i));
        }
        if opts.first_parent_only {
            assert!(l.parent_rows(i).len() <= 1);
        }
    }
}

/// Pinned lanes. With `k = l.pinned.len()`:
///
/// * every row reserves the pinned lanes (`width >= k`);
/// * a node sits in lane `j < k` iff it lies on pin `j`'s claimed chain
///   (rows `tip..=end` linked by first parents), and then has colour `j`;
///   every other node has a colour `>= k`;
/// * pin `j`'s line has colour `j` and stays in lane `j`, except that its
///   very last point may be a node of an earlier pinned lane (the chain
///   joins the pin that claimed its parent);
/// * any other line touches a lane `< k` only (a) at its first point, which
///   is its start node, or (b) at its last point, which is either the node
///   it ends at or a point on that pinned lane's line where it joins in the
///   lane's colour. All its other points are in lanes `>= k`.
fn check_pinned(rows: &[GraphRow], l: &GraphLayout, opts: &LayoutOptions) {
    let n = rows.len() as u32;
    let k = l.pinned.len() as u16;
    for r in &l.rows {
        assert!(r.width >= k, "row width {} < {k}", r.width);
    }
    // Chains.
    let mut on_chain = vec![None; rows.len()];
    for (j, p) in l.pinned.iter().enumerate() {
        assert!(opts.pinned.get(p.pin).is_some());
        assert_eq!(rows[p.tip as usize].id, opts.pinned[p.pin]);
        let mut r = p.tip as usize;
        loop {
            assert!(on_chain[r].is_none());
            on_chain[r] = Some(j as u16);
            if r == p.end as usize {
                break;
            }
            r = l
                .first_parent_row(r)
                .expect("chain continues by first parent");
        }
        // The chain stops where the parent is gone or owned by an earlier pin.
        if let Some(fp) = l.first_parent_row(p.end as usize) {
            let owner = on_chain[fp].expect("parent of a chain end is pinned");
            assert!(owner < j as u16);
        }
    }
    for (i, r) in l.rows.iter().enumerate() {
        match on_chain[i] {
            Some(j) => assert!(r.lane == j && r.color == j, "chain row {i}"),
            None => assert!(r.lane >= k && r.color >= k, "row {i} uses a pinned lane"),
        }
    }
    let pinned_edges: Vec<Option<u32>> = l.pinned.iter().map(|p| p.edge).collect();
    for (ei, e) in l.edges.iter().enumerate() {
        let last_ix = e.segments.len() - 1;
        if let Some(j) = pinned_edges.iter().position(|&x| x == Some(ei as u32)) {
            let j = j as u16;
            assert_eq!(e.color, j);
            assert_eq!(e.segments[0].from.row, l.pinned[j as usize].tip);
            for (si, s) in e.segments.iter().enumerate() {
                assert_eq!(s.from.lane, j);
                if si < last_ix || s.to.lane == j {
                    assert_eq!(s.to.lane, j);
                } else {
                    assert!(s.to.lane < j);
                    assert_eq!(l.rows[s.to.row as usize].lane, s.to.lane);
                }
            }
            continue;
        }
        let first = e.segments[0].from;
        let last = e.segments[last_ix].to;
        let mut points = vec![first];
        points.extend(e.segments.iter().map(|s| s.to));
        for (pi, p) in points.iter().enumerate() {
            if p.lane >= k || p.row >= n {
                continue;
            }
            let node_here = l.rows[p.row as usize].lane == p.lane;
            if pi == 0 {
                assert!(node_here, "edge {ei} starts in a pinned lane off its node");
            } else if pi == points.len() - 1 {
                assert_eq!(*p, last);
                assert!(
                    node_here
                        || (e.color == p.lane
                            && (l.pinned_line_at(p.lane, p.row)
                                // joins another connector above the tip
                                || p.row < l.pinned[p.lane as usize].tip)),
                    "edge {ei} ends in pinned lane {} at row {} off its line",
                    p.lane,
                    p.row
                );
            } else {
                // A merge connector into a pinned branch may run down that
                // pin's lane, in its colour, only above the tip (no nodes there).
                assert!(
                    e.color == p.lane && p.row < l.pinned[p.lane as usize].tip,
                    "edge {ei} passes through pinned lane {} at row {}",
                    p.lane,
                    p.row
                );
            }
        }
    }
}

#[test]
fn random_dags_with_pins_hold_invariants() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    for case in 0..3000 {
        let n = rng.below(40) as usize + (case % 3) * 20;
        let rows = random_rows(&mut rng, n);
        let count = rng.below(5) as usize;
        let pinned: Vec<String> = (0..count)
            .map(|_| match rng.below(10) {
                0 => "missing-pin".to_string(),
                _ => format!("r{}", rng.below(n.max(1) as u64)),
            })
            .collect();
        for fpo in [false, true] {
            let opts = LayoutOptions {
                first_parent_only: fpo,
                head: rows.get(1).map(|r| r.id.clone()),
                pinned: pinned.clone(),
            };
            let l = layout(&rows, &opts);
            check_invariants(&rows, &l, &opts);
            check_pinned(&rows, &l, &opts);
        }
    }
}

#[test]
fn random_dags_hold_invariants() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for case in 0..3000 {
        let n = rng.below(40) as usize + (case % 3) * 20;
        let rows = random_rows(&mut rng, n);
        for fpo in [false, true] {
            let opts = LayoutOptions {
                first_parent_only: fpo,
                head: rows.get(1).map(|r| r.id.clone()),
                ..Default::default()
            };
            let l = layout(&rows, &opts);
            check_invariants(&rows, &l, &opts);
        }
    }
}
