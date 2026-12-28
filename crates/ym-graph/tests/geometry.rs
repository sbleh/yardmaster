mod common;

use ym_graph::{
    Edge, EdgeStyle, LayoutOptions, Metrics, PathCmd, Point, Segment, edge_paths, point_xy,
    segment_path,
};

const M: Metrics = Metrics {
    lane_width: 16.0,
    row_height: 24.0,
    offset_x: 10.0,
};

fn seg(a: (u16, u32), b: u16, change_at_start: bool, uncommitted: bool) -> Segment {
    Segment {
        from: Point {
            lane: a.0,
            row: a.1,
        },
        to: Point {
            lane: b,
            row: a.1 + 1,
        },
        change_at_start,
        uncommitted,
    }
}

fn end_of(cmd: &PathCmd) -> (f32, f32) {
    match *cmd {
        PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => (x, y),
        PathCmd::CubicTo { to, .. } => to,
    }
}

#[test]
fn point_xy_is_cell_centre() {
    assert_eq!(point_xy(Point { lane: 0, row: 0 }, &M), (10.0, 12.0));
    assert_eq!(point_xy(Point { lane: 2, row: 3 }, &M), (42.0, 84.0));
}

#[test]
fn straight_segment() {
    let s = seg((1, 2), 1, false, false);
    for style in [EdgeStyle::Rounded, EdgeStyle::Angular] {
        assert_eq!(
            segment_path(&s, style, &M),
            vec![PathCmd::MoveTo(26.0, 60.0), PathCmd::LineTo(26.0, 84.0)]
        );
    }
}

#[test]
fn rounded_is_cubic_with_vertical_tangents() {
    let s = seg((0, 0), 2, true, false);
    let p = segment_path(&s, EdgeStyle::Rounded, &M);
    let d = 0.8 * 24.0;
    assert_eq!(
        p,
        vec![
            PathCmd::MoveTo(10.0, 12.0),
            PathCmd::CubicTo {
                c1: (10.0, 12.0 + d),
                c2: (42.0, 36.0 - d),
                to: (42.0, 36.0)
            },
        ]
    );
}

#[test]
fn angular_bends_at_start_or_end() {
    // Branching out to the right: diagonal first, then straight down.
    let out = segment_path(&seg((0, 0), 1, true, false), EdgeStyle::Angular, &M);
    assert_eq!(out.len(), 3);
    let (x1, y1) = end_of(&out[1]);
    assert_eq!(x1, 26.0);
    assert!(y1 > 12.0 && y1 < 36.0);
    assert_eq!(end_of(&out[2]), (26.0, 36.0));
    // Merging in to the left: straight down first, then the diagonal.
    let inn = segment_path(&seg((1, 0), 0, false, false), EdgeStyle::Angular, &M);
    let (x1, y1) = end_of(&inn[1]);
    assert_eq!(x1, 26.0);
    assert!(y1 > 12.0 && y1 < 36.0);
    assert_eq!(end_of(&inn[2]), (10.0, 36.0));
}

#[test]
fn edge_paths_merge_verticals_and_split_on_uncommitted() {
    let edge = Edge {
        color: 0,
        segments: vec![
            seg((0, 0), 0, false, true),
            seg((0, 1), 0, false, true),
            seg((0, 2), 0, false, false),
            seg((0, 3), 0, false, false),
            seg((0, 4), 1, true, false),
            seg((1, 5), 1, false, false),
        ],
        open_ended: false,
    };
    let paths = edge_paths(&edge, 0..10, EdgeStyle::Rounded, &M);
    assert_eq!(paths.len(), 2);
    assert!(paths[0].uncommitted && !paths[1].uncommitted);
    assert_eq!(
        paths[0].cmds,
        vec![PathCmd::MoveTo(10.0, 12.0), PathCmd::LineTo(10.0, 60.0)]
    );
    assert_eq!(paths[1].cmds.len(), 4); // move, merged vertical, curve, vertical
    assert_eq!(paths[1].cmds[1], PathCmd::LineTo(10.0, 108.0));
    assert_eq!(end_of(paths[1].cmds.last().unwrap()), (26.0, 156.0));

    // Visible slice only: rows 3..4 touch segments 2..=3 (from rows 2 and 3).
    let part = edge_paths(&edge, 3..4, EdgeStyle::Rounded, &M);
    assert_eq!(part.len(), 1);
    assert_eq!(
        part[0].cmds,
        vec![PathCmd::MoveTo(10.0, 60.0), PathCmd::LineTo(10.0, 108.0)]
    );
    assert!(edge_paths(&edge, 20..30, EdgeStyle::Rounded, &M).is_empty());
}

#[test]
fn edge_paths_are_continuous_on_real_layouts() {
    let (l, _) = common::render_with(
        &["U *: m", "m: c f", "f: e", "c: b", "e: x", "b: a", "a"],
        &LayoutOptions {
            head: Some("m".into()),
            ..Default::default()
        },
    );
    for e in &l.edges {
        for style in [EdgeStyle::Rounded, EdgeStyle::Angular] {
            let paths = edge_paths(e, 0..100, style, &M);
            assert!(!paths.is_empty());
            assert_eq!(
                paths[0].cmds[0],
                PathCmd::MoveTo(
                    point_xy(e.segments[0].from, &M).0,
                    point_xy(e.segments[0].from, &M).1
                )
            );
            for w in paths.windows(2) {
                // A new stroke starts where the previous one ended.
                assert_eq!(end_of(w[0].cmds.last().unwrap()), end_of(&w[1].cmds[0]));
            }
            let last = paths.last().unwrap().cmds.last().unwrap();
            assert_eq!(end_of(last), point_xy(e.segments.last().unwrap().to, &M));
        }
    }
}
