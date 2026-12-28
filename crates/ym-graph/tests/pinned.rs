//! Pinned branch lanes: golden tests (ascii renderer).
//! Invariants over random DAGs with random pins live in `props.rs`.

mod common;

use common::*;
use ym_graph::{LayoutOptions, PinnedLane};

fn pins(ids: &[&str]) -> LayoutOptions {
    LayoutOptions {
        pinned: ids.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    }
}

#[track_caller]
fn check_with(spec: &[&str], options: &LayoutOptions, expected: &str) -> ym_graph::GraphLayout {
    let (l, got) = render_with(spec, options);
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
    l
}

#[test]
fn no_pins_is_the_plain_layout() {
    let spec = ["m: c f", "f: e", "c: b", "e: b", "b: a", "a"];
    let plain = render_with(&spec, &LayoutOptions::default());
    // Unknown tips are ignored entirely.
    let unknown = render_with(&spec, &pins(&["nope", "missing"]));
    assert_eq!(plain, unknown);
    assert!(plain.0.pinned.is_empty());
}

#[test]
fn second_pin_forks_from_first() {
    // main = m3, dev = d2 forked from m1: dev's line runs down its own lane
    // and curves into main's lane right above the fork point.
    let l = check_with(
        &["d2: d1", "m3: m2", "d1: m1", "m2: m1", "m1: r", "r"],
        &pins(&["m3", "d2"]),
        r"
      *  d2 c1
      |
    * |  m3 c0
    | |
    | *  d1 c1
    | |
    * |  m2 c0
    |/
    *    m1 c0
    |
    *    r c0
    ",
    );
    assert_eq!(
        l.pinned,
        vec![
            PinnedLane {
                pin: 0,
                tip: 1,
                end: 5,
                edge: Some(0)
            },
            PinnedLane {
                pin: 1,
                tip: 0,
                end: 2,
                edge: Some(1)
            },
        ]
    );
    // Every row reserves both lanes.
    assert!(l.rows.iter().all(|r| r.width >= 2));
    assert!(l.pinned_line_at(1, 3));
    assert!(!l.pinned_line_at(1, 4), "dev's line ended in main's lane");
    assert!(!l.pinned_line_at(0, 0), "lane is empty above the tip");
}

#[test]
fn pin_chain_runs_off_the_loaded_rows() {
    let l = check_with(
        &["s2: s1", "f: s1", "s1: zz"],
        &pins(&["s2"]),
        r"
    *  s2 c0
    |
    | *  f c1
    |/
    *  s1 c0
    |
    ~
    ",
    );
    let e = &l.edges[l.pinned[0].edge.unwrap() as usize];
    assert!(e.open_ended);
    assert!(
        e.segments
            .iter()
            .all(|s| s.from.lane == 0 && s.to.lane == 0)
    );
}

#[test]
fn pin_tip_below_other_branches() {
    // Lane 0 stays empty above `t`; nothing else ever uses it.
    let l = check_with(
        &["f2: f1", "f1: t", "g: b", "t: b", "b"],
        &pins(&["t"]),
        r"
      *  f2 c1
      |
      *  f1 c1
      |
      | *  g c2
     / /
    * |  t c0
    |/
    *  b c0
    ",
    );
    assert_eq!(l.rows[0].lane, 1);
    assert!(!l.pinned_line_at(0, 2));
    assert!(l.pinned_line_at(0, 3));
}

#[test]
fn merges_into_and_out_of_a_pinned_lane() {
    // staging (s3) merges feature f2; the feature merges staging (s1) back
    // in: that connector joins staging's line on its way to s1.
    check_with(
        &[
            "s3: s2 f2",
            "f3: f2 s1",
            "f2: f1",
            "s2: s1",
            "f1: s1",
            "s1: b",
            "b",
        ],
        &pins(&["s3"]),
        r"
    M  s3 c0
    |\
    | | M  f3 c2
    | |/|
    | * |  f2 c1
    | | |
    * | |  s2 c0
    |-|/
    | *  f1 c1
    |/
    *  s1 c0
    |
    *  b c0
    ",
    );
}

#[test]
fn criss_cross_between_pins() {
    check_with(
        &["m1: a b", "m2: b a", "a: r", "b: r", "r"],
        &pins(&["m1", "m2"]),
        r"
    M    m1 c0
    |\--
    | M |  m2 c1
    |/|/
    * |  a c0
    | |
    | *  b c1
    |/
    *    r c0
    ",
    );
}

#[test]
fn absent_duplicate_and_swallowed_pins_get_no_lane() {
    // "nope" is not loaded, "a" is listed twice, "r" lies on a's chain:
    // only a and b get lanes, without gaps.
    let l = check_with(
        &["x: a", "a: r", "b: r", "r"],
        &pins(&["nope", "a", "a", "r", "b"]),
        r"
        *  x c2
     --/
    *    a c0
    |
    | *  b c1
    |/
    *    r c0
    ",
    );
    let order: Vec<usize> = l.pinned.iter().map(|p| p.pin).collect();
    assert_eq!(order, vec![1, 4]);
}

#[test]
fn first_parent_only_with_pins() {
    let mut o = pins(&["s3"]);
    o.first_parent_only = true;
    check_with(
        &[
            "s3: s2 f2",
            "f3: f2 s1",
            "f2: f1",
            "s2: s1",
            "f1: s1",
            "s1: b",
            "b",
        ],
        &o,
        r"
    M  s3 c0
    |
    | M  f3 c1
    | |
    | *  f2 c1
    | |
    * |  s2 c0
    | |
    | *  f1 c1
    |/
    *  s1 c0
    |
    *  b c0
    ",
    );
}

#[test]
fn uncommitted_and_stash_rows_with_head_on_a_pinned_lane() {
    let mut o = pins(&["m", "d"]);
    o.head = Some("d".into());
    check_with(
        &["U *: d", "S st: m", "m: b", "d: b", "b"],
        &o,
        r"
        U  * c2
        :
        | S  st c3
     ---:/
    *   |  m c0
    |  /
    | o  d c1
    |/
    *    b c0
    ",
    );
}

#[test]
fn merges_into_a_pinned_tip_run_down_its_lane() {
    // master (m2) merges nightly far below, nightly (n2) merges staging's tip
    // two rows down, feature lines run in between. Both connectors step into
    // the target's own lane (empty above its tip) instead of detouring to the
    // right of the feature lines.
    check_with(
        &[
            "m2: m1 n2",
            "f2: f1",
            "g2: g1",
            "n2: n1 s2",
            "g1: s2",
            "s2: s1",
            "f1: s1",
            "n1: s1",
            "m1: s1",
            "s1",
        ],
        &pins(&["m2", "n2", "s2"]),
        r"
    M      m2 c0
    |\
    | |   *  f2 c3
    | |   |
    | |   | *  g2 c4
    | |   | |
    | M   | |  n2 c1
    | |\  | |
    | | | | *  g1 c4
    | | |-|/
    | | * |  s2 c2
    | | | |
    | | | *  f1 c3
    | | | |
    | * | |  n1 c1
    | | | |
    * | | |  m1 c0
    |/-/-/
    *      s1 c0
    ",
    );
}
