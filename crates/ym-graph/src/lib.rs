//! Commit graph layout.
//!
//! Input: rows in display order (newest first) with parent ids.
//! Output: a lane + colour per row and a list of edges made of row-to-row
//! segments, plus pure geometry helpers that turn segments into drawable
//! path commands. Painting itself happens in the app.
//!
//! The crate is split into:
//!
//! * [`mod@layout`] — assigns lanes and colours and produces edges via
//!   [`layout()`]; its module docs describe the algorithm.
//! * [`geometry`] — [`point_xy`], [`segment_path`] and [`edge_paths`] turn the
//!   abstract lane/row grid into pixel path commands.
//! * [`ascii`] — a tiny text renderer used by tests and for debugging.
//!
//! Performance: 100k rows of realistic history lay out in roughly 15–50 ms
//! (release build, depending on how many branches run in parallel). The
//! layout keeps a block index over edges so that [`GraphLayout::segments_in`]
//! and [`GraphLayout::edges_in`] only touch edges near the visible slice.

use ym_core::Oid;

pub mod ascii;
pub mod geometry;
pub mod layout;

pub use geometry::{EdgePath, edge_paths, point_xy, segment_path};
pub use layout::layout;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Commit,
    /// The pseudo row for uncommitted changes (always row 0 when present; parent = HEAD).
    Uncommitted,
    /// A stash shown as its own row above its base commit (parent = base).
    Stash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    pub id: Oid,
    pub parents: Vec<Oid>,
    pub kind: RowKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutOptions {
    pub first_parent_only: bool,
    /// Commit id HEAD points at, if loaded.
    pub head: Option<Oid>,
    /// Pinned branch lanes: tip commit ids in lane order (lane 0 first).
    /// Each tip's first-parent chain is drawn on its own fixed lane at the
    /// left; those lanes are reserved on every row. Tips that are not loaded,
    /// repeated, or whose whole chain was already claimed by an earlier pin
    /// get no lane (no empty gaps). Empty: no pinned lanes.
    pub pinned: Vec<Oid>,
}

/// A pinned lane in the result (`GraphLayout::pinned[lane]`; the lane's
/// colour index equals the lane index).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinnedLane {
    /// Index into [`LayoutOptions::pinned`] this lane belongs to.
    pub pin: usize,
    /// Row of the tip commit (the lane is empty above it).
    pub tip: u32,
    /// Last row of the claimed first-parent chain.
    pub end: u32,
    /// Index into [`GraphLayout::edges`] of the lane's line (`None` when the
    /// chain is a single root commit without parents).
    pub edge: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeStyle {
    /// Filled dot.
    Normal,
    /// Open circle (HEAD / current).
    Current,
    /// Uncommitted changes row.
    Uncommitted,
    /// Stash ("target" ring).
    Stash,
    /// Merge commit (may be drawn smaller/differently, configurable in the UI).
    Merge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowLayout {
    pub lane: u16,
    /// Index into the colour palette (UI takes it modulo palette length).
    pub color: u16,
    pub node: NodeStyle,
    /// Number of lanes occupied at this row (for graph column sizing).
    pub width: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub lane: u16,
    pub row: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub from: Point,
    /// Always `from.row + 1`.
    pub to: Point,
    /// Lane change happens right below `from` (branching out) rather than
    /// right above `to` (merging in).
    pub change_at_start: bool,
    /// Line from the uncommitted row: drawn grey/dashed.
    pub uncommitted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub color: u16,
    /// Consecutive segments, top to bottom: `segments[k].from.row ==
    /// segments[0].from.row + k` and each segment starts where the previous
    /// one ended. Never empty.
    pub segments: Vec<Segment>,
    /// Edge continues past the last loaded row (parent not loaded). Such an
    /// edge ends with a straight segment from the last loaded row (`n - 1`)
    /// to the virtual row `n` just below the table, so painters that draw the
    /// segments touching the last row get a line that runs off the bottom.
    pub open_ended: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphLayout {
    pub rows: Vec<RowLayout>,
    pub edges: Vec<Edge>,
    /// Max lanes over all rows.
    pub max_width: u16,
    /// Pinned lanes, lane `i` = `pinned[i]`. Lanes `0..pinned.len()` are
    /// reserved for them on every row.
    pub pinned: Vec<PinnedLane>,
    /// Loaded parents per row (CSR: `parent_rows[parent_start[r]..parent_start[r+1]]`),
    /// first parent first, after `first_parent_only` filtering and dedup.
    pub(crate) parent_start: Vec<u32>,
    pub(crate) parent_rows: Vec<u32>,
    /// Whether the row's first git parent is loaded (so `parent_rows` starts with it).
    pub(crate) first_parent_loaded: Vec<bool>,
    /// Children per row (CSR), ascending row order.
    pub(crate) child_start: Vec<u32>,
    pub(crate) child_rows: Vec<u32>,
    /// Edge index: for each block of `layout::BLOCK` rows, the edges with a
    /// segment starting in that block (CSR, ascending edge index).
    pub(crate) block_start: Vec<u32>,
    pub(crate) block_edges: Vec<u32>,
}

impl GraphLayout {
    /// Number of pinned (reserved) lanes.
    pub fn pinned_lanes(&self) -> u16 {
        self.pinned.len() as u16
    }

    /// Whether pinned lane `lane` draws its line through `row` (tip ..= end,
    /// plus the stretch below `end` where the line runs on to its parent).
    pub fn pinned_line_at(&self, lane: u16, row: u32) -> bool {
        let Some(p) = self.pinned.get(lane as usize) else {
            return false;
        };
        if row < p.tip {
            return false;
        }
        match p.edge {
            Some(e) => {
                let e = &self.edges[e as usize];
                let last = e.segments.last().expect("non-empty");
                // Up to the row before the final segment ends (the end may
                // curve into another lane).
                row <= last.from.row || (row == last.to.row && last.to.lane == lane)
            }
            None => row == p.tip,
        }
    }

    /// For each edge touching `rows`: its index and the slice of its segments
    /// that touch `rows`. Each edge is reported once.
    fn edge_slices(&self, rows: std::ops::Range<u32>) -> impl Iterator<Item = (usize, &[Segment])> {
        // A segment touches `rows` iff `rows.start - 1 <= from.row < rows.end`.
        let lo = rows.start.saturating_sub(1);
        let hi = rows.end.min(self.rows.len() as u32);
        let blocks = if lo < hi {
            (lo / layout::BLOCK) as usize..=((hi - 1) / layout::BLOCK) as usize
        } else {
            #[allow(clippy::reversed_empty_ranges)]
            {
                1..=0
            }
        };
        let first_block = *blocks.start();
        blocks.flat_map(move |k| {
            let ids =
                &self.block_edges[self.block_start[k] as usize..self.block_start[k + 1] as usize];
            ids.iter().filter_map(move |&e| {
                let edge = &self.edges[e as usize];
                let base = edge.segments[0].from.row;
                // Report the edge only from the first block of the query it appears in.
                if (base / layout::BLOCK) as usize != k && k != first_block {
                    return None;
                }
                let end = base + edge.segments.len() as u32;
                let a = lo.max(base);
                let b = hi.min(end);
                (a < b).then(|| {
                    (
                        e as usize,
                        &edge.segments[(a - base) as usize..(b - base) as usize],
                    )
                })
            })
        })
    }

    /// Segments that touch any row in `rows` (for painting only the visible slice),
    /// with their edge colour.
    ///
    /// Uses a block index over edges: cost is proportional to the number of
    /// edges near the visible rows, not to the total number of segments.
    pub fn segments_in(&self, rows: std::ops::Range<u32>) -> impl Iterator<Item = (u16, &Segment)> {
        self.edge_slices(rows)
            .flat_map(move |(e, segs)| segs.iter().map(move |s| (self.edges[e].color, s)))
    }

    /// Indices into [`GraphLayout::edges`] of the edges that touch any row in
    /// `rows`, ascending. Pair with [`edge_paths`] to paint merged paths.
    pub fn edges_in(&self, rows: std::ops::Range<u32>) -> Vec<usize> {
        let mut out: Vec<usize> = self.edge_slices(rows).map(|(e, _)| e).collect();
        out.sort_unstable();
        out
    }

    /// Row of the first parent of `row`, if loaded.
    pub fn first_parent_row(&self, row: usize) -> Option<usize> {
        if *self.first_parent_loaded.get(row)? {
            Some(self.parent_rows[self.parent_start[row] as usize] as usize)
        } else {
            None
        }
    }

    /// Rows of all loaded parents of `row` (first parent first, if loaded).
    pub fn parent_rows(&self, row: usize) -> &[u32] {
        if row + 1 >= self.parent_start.len() {
            return &[];
        }
        &self.parent_rows[self.parent_start[row] as usize..self.parent_start[row + 1] as usize]
    }

    /// Rows of the children of `row`, ascending.
    pub fn child_rows(&self, row: usize) -> Vec<usize> {
        self.children(row).iter().map(|&c| c as usize).collect()
    }

    /// Rows of the children of `row`, ascending, without allocating.
    pub fn children(&self, row: usize) -> &[u32] {
        if row + 1 >= self.child_start.len() {
            return &[];
        }
        &self.child_rows[self.child_start[row] as usize..self.child_start[row + 1] as usize]
    }

    /// `result[r]` is true when row `r` is `row` itself or one of its
    /// (loaded) ancestors. Used e.g. to mute commits that are not ancestors of
    /// HEAD. Linear in rows + parent links.
    pub fn ancestors_of(&self, row: usize) -> Vec<bool> {
        let n = self.rows.len();
        let mut mark = vec![false; n];
        if row >= n {
            return mark;
        }
        mark[row] = true;
        // Parents are always below their children, so one downward sweep suffices.
        for r in row..n {
            if mark[r] {
                for &p in self.parent_rows(r) {
                    mark[p as usize] = true;
                }
            }
        }
        mark
    }

    /// `result[r]` is true when row `r` is `row` itself or one of its
    /// (loaded) descendants ("which refs include this commit").
    pub fn descendants_of(&self, row: usize) -> Vec<bool> {
        let n = self.rows.len();
        let mut mark = vec![false; n];
        if row >= n {
            return mark;
        }
        mark[row] = true;
        for r in (0..=row).rev() {
            if mark[r] {
                for &c in self.children(r) {
                    mark[c as usize] = true;
                }
            }
        }
        mark
    }
}

// ---------------------------------------------------------------------------
// Geometry types
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeStyle {
    /// Smooth cubic curves.
    Rounded,
    /// Straight diagonals.
    Angular,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    pub lane_width: f32,
    pub row_height: f32,
    /// x of lane 0's centre.
    pub offset_x: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo {
        c1: (f32, f32),
        c2: (f32, f32),
        to: (f32, f32),
    },
}
