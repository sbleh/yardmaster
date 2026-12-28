//! Golden tests: layouts rendered with `ym_graph::ascii`.

mod common;

use common::*;
use ym_graph::{LayoutOptions, NodeStyle};

#[track_caller]
fn check(spec: &[&str], expected: &str) {
    check_with(spec, &LayoutOptions::default(), expected);
}

#[track_caller]
fn check_with(spec: &[&str], options: &LayoutOptions, expected: &str) {
    let (_, got) = render_with(spec, options);
    let expected: String = expected
        .trim_matches('\n')
        .lines()
        .map(|l| l.strip_prefix("    ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        got.trim_end(),
        expected.trim_end(),
        "\n--- got ---\n{got}\n--- expected ---\n{expected}\n"
    );
}

#[test]
fn linear() {
    check(
        &["c: b", "b: a", "a"],
        r"
    *  c c0
    |
    *  b c0
    |
    *  a c0
    ",
    );
}

#[test]
fn branch_and_merge() {
    check(
        &["m: c f", "f: e", "c: b", "e: b", "b: a", "a"],
        r"
    M  m c0
    |\
    | *  f c1
    | |
    * |  c c0
    | |
    | *  e c1
    |/
    *  b c0
    |
    *  a c0
    ",
    );
}

#[test]
fn no_ff_merge() {
    check(
        &["m: a f2", "f2: f1", "f1: a", "a: r", "r"],
        r"
    M  m c0
    |\
    | *  f2 c1
    | |
    | *  f1 c1
    |/
    *  a c0
    |
    *  r c0
    ",
    );
}

#[test]
fn merge_into_already_drawn_path_joins_it() {
    // `m2` merges `a`, whose path (from `t`) already passes by: the merge
    // line joins it in `a`'s colour instead of starting a new path.
    check(
        &["t: a", "m2: x a", "x: r", "a: r", "r"],
        r"
    *  t c0
    |
    | M  m2 c1
    |/|
    | *  x c1
    | |
    * |  a c0
    |/
    *  r c0
    ",
    );
    let (l, _) = render_with(
        &["t: a", "m2: x a", "x: r", "a: r", "r"],
        &LayoutOptions::default(),
    );
    let join = l
        .edges
        .iter()
        .find(|e| e.segments[0].from.row == 1 && e.segments[0].to.lane == 0)
        .unwrap();
    assert_eq!(join.color, 0);
    assert_eq!(join.segments.len(), 1);
    assert!(join.segments[0].change_at_start);
}

#[test]
fn octopus() {
    check(
        &["o: a b c", "c: r", "b: r", "a: r", "r"],
        r"
    M  o c0
    |\--
    | | *  c c2
    | | |
    | * |  b c1
    | | |
    * | |  a c0
    |/-/
    *  r c0
    ",
    );
}

#[test]
fn criss_cross() {
    check(
        &["m1: a b", "m2: b a", "a: r", "b: r", "r"],
        r"
    M  m1 c0
    |\
    | | M  m2 c2
    |-|/|
    * | |  a c0
    | |/
    | *  b c1
    |/
    *  r c0
    ",
    );
}

#[test]
fn off_screen_parents() {
    let (l, _) = render_with(&["m: a x", "a: y", "b: z"], &LayoutOptions::default());
    check(
        &["m: a x", "a: y", "b: z"],
        r"
    M  m c0
    |\
    * |  a c0
    | |
    | | *  b c2
    | | |
    ~
    ",
    );
    assert_eq!(l.edges.len(), 3);
    assert!(l.edges.iter().all(|e| e.open_ended));
    assert!(
        l.edges
            .iter()
            .all(|e| e.segments.last().unwrap().to.row == 3)
    );
}

#[test]
fn multiple_roots() {
    check(
        &["c: a", "d: b", "a", "b"],
        r"
    *  c c0
    |
    | *  d c1
    | |
    * |  a c0
     /
    *  b c1
    ",
    );
}

#[test]
fn uncommitted_row() {
    let opts = LayoutOptions {
        head: Some("h".into()),
        ..Default::default()
    };
    check_with(
        &["U *: h", "f: a", "h: a", "a"],
        &opts,
        r"
    U  * c0
    :
    | *  f c1
    : |
    o |  h c0
    |/
    *  a c0
    ",
    );
    let (l, _) = render_with(&["U *: h", "f: a", "h: a", "a"], &opts);
    let unc: Vec<bool> = l
        .segments_in(0..4)
        .filter(|(c, _)| *c == 0)
        .map(|(_, s)| s.uncommitted)
        .collect();
    assert_eq!(unc, vec![true, true, false]);
}

#[test]
fn stash_rows() {
    check(
        &["x: b", "S s1: b", "S s0: b", "b: a", "a"],
        r"
    *  x c0
    |
    | S  s1 c1
    | |
    | | S  s0 c2
    |/-/
    *  b c0
    |
    *  a c0
    ",
    );
}

#[test]
fn first_parent_only() {
    let opts = LayoutOptions {
        first_parent_only: true,
        head: Some("m".into()),
        ..Default::default()
    };
    check_with(
        &["m: a f", "f: a", "a"],
        &opts,
        r"
    o  m c0
    |
    | *  f c1
    |/
    *  a c0
    ",
    );
    let (l, _) = render_with(&["m: a f", "f: a", "a"], &opts);
    assert_eq!(l.child_rows(2), vec![0, 1]);
    assert_eq!(l.parent_rows(0), &[2]);
}

#[test]
fn colour_reuse() {
    // `b1`'s path ends at `base` (row 3), so `b2` starting at row 4 reuses c1.
    check(
        &["t: a", "b1: base", "a: base", "base: r", "b2: r", "r"],
        r"
    *  t c0
    |
    | *  b1 c1
    | |
    * |  a c0
    |/
    *  base c0
    |
    | *  b2 c1
    |/
    *  r c0
    ",
    );
}

#[test]
fn lane_compaction() {
    // The line to `q` moves from lane 2 to lane 1 once `b`'s lane is free.
    check(
        &["m: a b", "x: q", "b: a2", "a: a2", "a2: r", "q: r", "r"],
        r"
    M  m c0
    |\
    | | *  x c2
    | | |
    | * |  b c1
    | | |
    * | |  a c0
    |/ /
    * |  a2 c0
    | |
    | *  q c2
    |/
    *  r c0
    ",
    );
}

#[test]
fn duplicate_and_bogus_parents() {
    // Duplicate parent, self parent, parent listed above the child, duplicate id.
    let (l, s) = render_with(
        &["a: b b", "b: b a", "c: c", "c: a", "d"],
        &LayoutOptions::default(),
    );
    assert_eq!(l.rows.len(), 5);
    assert_eq!(l.rows[0].node, NodeStyle::Normal, "{s}");
    assert_eq!(l.parent_rows(0), &[1]);
    assert_eq!(l.parent_rows(1), &[] as &[u32]);
    assert!(l.edges.iter().filter(|e| e.open_ended).count() >= 2);
}

#[test]
fn empty_and_single() {
    let (l, s) = render_with(&[], &LayoutOptions::default());
    assert!(l.rows.is_empty() && l.edges.is_empty() && s.is_empty());
    assert_eq!(l.segments_in(0..10).count(), 0);
    assert!(l.edges_in(0..10).is_empty());
    let (l, _) = render_with(&["a"], &LayoutOptions::default());
    assert_eq!(l.max_width, 1);
    assert_eq!(l.first_parent_row(0), None);
    assert_eq!(l.first_parent_row(7), None);
    assert!(l.child_rows(9).is_empty());
}

#[test]
fn widths() {
    let (l, _) = render_with(
        &["o: a b c", "c: r", "b: r", "a: r", "r"],
        &LayoutOptions::default(),
    );
    let w: Vec<u16> = l.rows.iter().map(|r| r.width).collect();
    assert_eq!(w, vec![1, 3, 3, 3, 1]);
    assert_eq!(l.max_width, 3);
}

#[test]
fn adjacency_and_ancestry() {
    let (l, _) = render_with(
        &["m: c f", "f: e", "c: b", "e: b", "b: a", "a", "z"],
        &LayoutOptions::default(),
    );
    assert_eq!(l.first_parent_row(0), Some(2));
    assert_eq!(l.parent_rows(0), &[2, 1]);
    assert_eq!(l.child_rows(4), vec![2, 3]);
    assert_eq!(l.child_rows(0), Vec::<usize>::new());
    let anc = l.ancestors_of(2);
    assert_eq!(anc, vec![false, false, true, false, true, true, false]);
    let desc = l.descendants_of(3);
    assert_eq!(desc, vec![true, true, false, true, false, false, false]);
}

#[test]
fn segments_in_uses_visible_slice() {
    let (l, _) = render_with(
        &["m: c f", "f: e", "c: b", "e: b", "b: a", "a"],
        &LayoutOptions::default(),
    );
    let all: Vec<_> = l
        .edges
        .iter()
        .flat_map(|e| e.segments.iter().map(move |s| (e.color, *s)))
        .collect();
    for start in 0..7u32 {
        for end in start..8u32 {
            let mut want: Vec<_> = all
                .iter()
                .filter(|(_, s)| s.to.row >= start && s.from.row < end)
                .copied()
                .collect();
            let mut got: Vec<_> = l.segments_in(start..end).map(|(c, s)| (c, *s)).collect();
            let key =
                |x: &(u16, ym_graph::Segment)| (x.1.from.row, x.1.from.lane, x.1.to.lane, x.0);
            want.sort_by_key(key);
            got.sort_by_key(key);
            assert_eq!(got, want, "{start}..{end}");
            let edges = l.edges_in(start..end);
            for (i, e) in l.edges.iter().enumerate() {
                let touches = e
                    .segments
                    .iter()
                    .any(|s| s.to.row >= start && s.from.row < end);
                assert_eq!(edges.contains(&i), touches);
            }
        }
    }
}
