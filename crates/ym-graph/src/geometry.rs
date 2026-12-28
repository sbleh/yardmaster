//! Turning lane/row segments into pixel path commands.
//!
//! Coordinates are relative to the top-left of row 0 of the graph column; a
//! node sits at the centre of its cell (see [`point_xy`]).
//!
//! * Same-lane segments are straight vertical lines.
//! * [`EdgeStyle::Rounded`]: a cubic Bézier whose control points sit
//!   vertically below the start and above the end, `0.8 × row_height` away,
//!   giving a smooth S-bend.
//! * [`EdgeStyle::Angular`]: one diagonal plus one vertical piece. When the
//!   lane change happens at the start (branching out) the diagonal comes
//!   first and the line then drops straight into the end point; otherwise the
//!   line first drops straight and bends just above the end (merging in).

use crate::{Edge, EdgeStyle, Metrics, PathCmd, Point, Segment};

/// Rounded style: distance of the Bézier control points from the end points,
/// as a fraction of the row height.
const CURVE_FACTOR: f32 = 0.8;
/// Angular style: vertical extent of the diagonal, as a fraction of the row height.
const DIAGONAL_FACTOR: f32 = 0.6;

/// Centre of a lane/row cell, relative to the top of row 0.
pub fn point_xy(p: Point, m: &Metrics) -> (f32, f32) {
    (
        m.offset_x + p.lane as f32 * m.lane_width,
        (p.row as f32 + 0.5) * m.row_height,
    )
}

/// Append the drawing commands of `seg` (without the initial `MoveTo`).
fn push_segment(out: &mut Vec<PathCmd>, seg: &Segment, style: EdgeStyle, m: &Metrics) {
    let (x1, y1) = point_xy(seg.from, m);
    let (x2, y2) = point_xy(seg.to, m);
    if seg.from.lane == seg.to.lane {
        out.push(PathCmd::LineTo(x2, y2));
        return;
    }
    match style {
        EdgeStyle::Rounded => {
            let d = CURVE_FACTOR * m.row_height;
            out.push(PathCmd::CubicTo {
                c1: (x1, y1 + d),
                c2: (x2, y2 - d),
                to: (x2, y2),
            });
        }
        EdgeStyle::Angular => {
            let d = DIAGONAL_FACTOR * m.row_height;
            if seg.change_at_start {
                // Diagonal right below the start, then straight down.
                out.push(PathCmd::LineTo(x2, y1 + d));
            } else {
                // Straight down, then the diagonal right above the end.
                out.push(PathCmd::LineTo(x1, y2 - d));
            }
            out.push(PathCmd::LineTo(x2, y2));
        }
    }
}

/// Path commands for one segment (starting with `MoveTo`).
pub fn segment_path(seg: &Segment, style: EdgeStyle, m: &Metrics) -> Vec<PathCmd> {
    let (x1, y1) = point_xy(seg.from, m);
    let mut out = vec![PathCmd::MoveTo(x1, y1)];
    push_segment(&mut out, seg, style, m);
    out
}

/// One continuous stroke of an edge.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgePath {
    /// All segments of this stroke come from the uncommitted row.
    pub uncommitted: bool,
    /// Starts with `MoveTo`.
    pub cmds: Vec<PathCmd>,
}

/// The part of `edge` touching `rows`, as few strokes as possible:
/// consecutive vertical segments in the same lane are merged into one line,
/// and a new stroke starts only where the `uncommitted` flag flips.
pub fn edge_paths(
    edge: &Edge,
    rows: std::ops::Range<u32>,
    style: EdgeStyle,
    m: &Metrics,
) -> Vec<EdgePath> {
    let Some(first) = edge.segments.first() else {
        return Vec::new();
    };
    // Segments are consecutive rows: index arithmetic instead of a scan.
    let base = first.from.row;
    let len = edge.segments.len();
    let lo = (rows.start.saturating_sub(1).saturating_sub(base) as usize).min(len);
    let hi = (rows.end.saturating_sub(base) as usize).min(len);

    let mut out: Vec<EdgePath> = Vec::new();
    let mut last_vertical = false;
    for seg in &edge.segments[lo..hi.max(lo)] {
        if !(seg.to.row >= rows.start && seg.from.row < rows.end) {
            continue;
        }
        let vertical = seg.from.lane == seg.to.lane;
        let need_new = out.last().is_none_or(|p| p.uncommitted != seg.uncommitted);
        if need_new {
            let (x, y) = point_xy(seg.from, m);
            out.push(EdgePath {
                uncommitted: seg.uncommitted,
                cmds: vec![PathCmd::MoveTo(x, y)],
            });
            last_vertical = false;
        }
        let cmds = &mut out.last_mut().expect("pushed above").cmds;
        if vertical && last_vertical {
            // Extend the previous vertical line instead of adding a new one.
            let (x, y) = point_xy(seg.to, m);
            *cmds.last_mut().expect("non-empty") = PathCmd::LineTo(x, y);
        } else {
            push_segment(cmds, seg, style, m);
        }
        last_vertical = vertical;
    }
    out
}
