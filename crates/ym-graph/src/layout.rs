//! Lane assignment.
//!
//! # Vocabulary
//!
//! * A **row** is one line of the table (a commit, a stash pseudo-row or the
//!   uncommitted-changes pseudo-row). Rows are given newest first; a parent
//!   is expected below its children.
//! * A **lane** is a column of the graph. Lanes exist *per row*: every row has
//!   its own counter of how many lanes are taken so far ("next free lane").
//!   Lanes are handed out left to right in the order paths reach the row and
//!   are never given back within that row. Because the counter is per row, a
//!   path that sits in lane 3 on one row may sit in lane 1 a few rows further
//!   down where fewer paths are active — paths drift left as room frees up.
//! * A **path** is a run of lines in one colour. It starts at some row and
//!   walks downwards along *first parents* until it arrives at a row that
//!   already belongs to a path (or runs off the bottom).
//!
//! # The walk
//!
//! Rows are visited top to bottom. For each row:
//!
//! 1. If no path has reached the row yet, a new path starts here: the row
//!    takes the next free lane of its own row and the path walks to its first
//!    parent, then to that commit's first parent, and so on. On every row it
//!    crosses it takes that row's next free lane (or, when it arrives at a
//!    commit that already has a lane, it ends at that lane).
//! 2. Every parent of the row that has not been connected yet (the second and
//!    later parents of merges) is connected now:
//!    * if the parent already sits on a path, a connector is drawn in *that
//!      path's colour*: it walks down taking free lanes and joins the parent's
//!      path at the first row where that path is already on its way to the
//!      same parent (at the latest, at the parent itself);
//!    * otherwise a new path (new colour) starts at the merge row and walks
//!      down to the parent and onward along first parents, exactly as in 1.
//!    * a parent that is not loaded gets a new path that runs off the bottom
//!      (`open_ended`).
//!
//! To find join points cheaply, every stretch of a line that heads for a
//! given commit is recorded as a *run* (first row, last row, path, where its
//! lanes are stored) in a list kept per target commit. A merge connector
//! looks at the runs of its parent that belong to the parent's path and joins
//! at the earliest row one of them covers.
//!
//! Colours: each path gets the lowest colour index whose previous user ended
//! strictly above the row where the new path starts. Merge connectors reuse
//! the colour of the path they join.
//!
//! Lane changes inside a segment are marked `change_at_start` when the line
//! moves right (branching out below the child) and at the end when it moves
//! left (merging in above the parent); merge connectors bend at the start.
//!
//! # Pinned lanes
//!
//! [`LayoutOptions::pinned`] lists branch tips that get fixed lanes at the
//! left, in order. Before the walk, each tip claims its first-parent chain
//! (stopping at a commit an earlier pin already claimed, or at the bottom).
//! Pin `i` that claimed at least one row becomes lane `i` (counting only such
//! pins) with colour `i`; its chain rows sit in that lane and one line runs
//! from the tip down the lane, ending at the commit where the chain stops
//! (curving into the earlier pin's lane right above it) or running off the
//! bottom. The pinned lanes are reserved on *every* row: each row's "next
//! free lane" counter starts at the number of pinned lanes, so the walk
//! never places anything else there, and colours `0..k` are never handed
//! out to other paths. Lines of other paths reach a pinned lane only where
//! they start or end at a pinned commit, or where a merge connector into a
//! pinned branch joins the pin at or above its tip: it steps into the pinned
//! lane (empty above the tip) on the row below the merge and follows it
//! down, instead of detouring through free lanes on the right. With no
//! pins the layout is exactly the plain walk.
//!
//! Cost is proportional to the number of segments produced, i.e.
//! `rows × average width`, plus a hash lookup per parent id.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::{
    Edge, GraphLayout, GraphRow, LayoutOptions, NodeStyle, PinnedLane, Point, RowKind, RowLayout,
    Segment,
};

const NONE: u32 = u32::MAX;

/// Rows per bucket of the edge index used by `segments_in` / `edges_in`.
pub(crate) const BLOCK: u32 = 32;

/// A stretch of one line heading for a target row.
#[derive(Clone, Copy)]
struct Run {
    path: u32,
    /// Index into `Builder::edges` of the edge the stretch belongs to.
    edge: u32,
    /// First and last row covered (both before the target row).
    first: u32,
    last: u32,
    /// Index of the segment whose `to.row == first`.
    seg: u32,
    /// Next run with the same target (`NONE` ends the list).
    next: u32,
}

/// Fast hasher for object ids (hex strings): mixes 8-byte words.
#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        // Final avalanche so that both the low (bucket) and high (tag) bits
        // depend on every input byte.
        let mut h = self.0;
        h ^= h >> 33;
        h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        h ^= h >> 33;
        h = h.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
        h ^ (h >> 33)
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        let (chunks, rest) = bytes.as_chunks::<8>();
        for c in chunks {
            let w = u64::from_le_bytes(*c);
            h = (h.rotate_left(5) ^ w).wrapping_mul(0x51_7C_C1_B7_27_22_0A_95);
        }
        for &b in rest {
            h = (h.rotate_left(5) ^ b as u64).wrapping_mul(0x51_7C_C1_B7_27_22_0A_95);
        }
        self.0 = h;
    }
}

struct Builder<'a> {
    rows: &'a [GraphRow],
    n: usize,
    /// Parents per row (CSR); `NONE` = not loaded. Deduped, filtered.
    par_start: Vec<u32>,
    par: Vec<u32>,
    /// How many parents of a row are already connected.
    routed: Vec<u32>,
    lane: Vec<u32>,
    /// Path a row's node belongs to (`NONE`: not reached yet).
    path_of: Vec<u32>,
    next_free: Vec<u32>,
    run_head: Vec<u32>,
    runs: Vec<Run>,
    path_color: Vec<u16>,
    /// Per colour: last row used by the most recent path with that colour.
    color_end: Vec<u32>,
    edges: Vec<Edge>,
    scratch: Vec<Segment>,
    /// Tip row of each pinned lane (pinned path `i` sits in lane `i`).
    pin_tips: Vec<u32>,
}

#[inline]
fn lane16(l: u32) -> u16 {
    l.min(u16::MAX as u32) as u16
}

impl Builder<'_> {
    #[inline]
    fn parent_count(&self, r: usize) -> u32 {
        self.par_start[r + 1] - self.par_start[r]
    }

    #[inline]
    fn parent(&self, r: usize, k: u32) -> Option<u32> {
        if k < self.parent_count(r) {
            Some(self.par[(self.par_start[r] + k) as usize])
        } else {
            None
        }
    }

    #[inline]
    fn placed(&self, r: usize) -> bool {
        self.path_of[r] != NONE
    }

    /// Take the next free lane at `row`.
    #[inline]
    fn take_lane(&mut self, row: usize) -> u32 {
        let l = self.next_free[row];
        self.next_free[row] = l + 1;
        l
    }

    /// Record that rows `first..=last` of the edge about to be pushed head for `target`.
    fn add_run(&mut self, target: u32, path: u32, first: usize, last: usize, seg: usize) {
        if target == NONE || last < first {
            return;
        }
        let idx = self.runs.len() as u32;
        self.runs.push(Run {
            path,
            edge: self.edges.len() as u32,
            first: first as u32,
            last: last as u32,
            seg: seg as u32,
            next: self.run_head[target as usize],
        });
        self.run_head[target as usize] = idx;
    }

    fn alloc_color(&mut self, start: u32) -> u16 {
        for (c, &end) in self.color_end.iter().enumerate() {
            if start > end {
                return c as u16;
            }
        }
        self.color_end.push(0);
        (self.color_end.len() - 1) as u16
    }

    #[inline]
    fn push_seg(
        &mut self,
        from: (u32, usize),
        to: (u32, usize),
        change_at_start: bool,
        src: usize,
    ) {
        self.scratch.push(Segment {
            from: Point {
                lane: lane16(from.0),
                row: from.1 as u32,
            },
            to: Point {
                lane: lane16(to.0),
                row: to.1 as u32,
            },
            change_at_start,
            uncommitted: self.rows[src].kind == RowKind::Uncommitted,
        });
    }

    fn flush_edge(&mut self, color: u16, open_ended: bool) {
        if !self.scratch.is_empty() {
            // Exact-size copy instead of repeated growth of many small vectors.
            let segments = self.scratch.as_slice().to_vec();
            self.scratch.clear();
            self.edges.push(Edge {
                color,
                segments,
                open_ended,
            });
        }
    }

    /// Claim the first-parent chains of the pinned tips (rows, in lane order)
    /// and draw their lines. Returns the lanes that got at least one row.
    fn place_pins(&mut self, tips: &[(usize, u32)]) -> Vec<PinnedLane> {
        let mut lanes: Vec<PinnedLane> = Vec::new();
        let mut chain: Vec<usize> = Vec::new();
        for &(pin, tip) in tips {
            let lane = lanes.len() as u32;
            let path = self.path_color.len() as u32;
            debug_assert_eq!(lane, path, "pinned paths come first");
            chain.clear();
            let mut r = tip as usize;
            while !self.placed(r) {
                self.lane[r] = lane;
                self.path_of[r] = path;
                chain.push(r);
                match self.parent(r, 0) {
                    Some(p) if p != NONE => r = p as usize,
                    _ => break,
                }
            }
            if chain.is_empty() {
                // Tip already on an earlier pin's chain: no lane.
                continue;
            }
            self.path_color.push(lane as u16);
            // Line along the chain.
            for w in chain.windows(2) {
                let (a, b) = (w[0], w[1]);
                let seg = self.scratch.len();
                for row in a + 1..=b {
                    self.push_seg((lane, row - 1), (lane, row), false, a);
                }
                self.add_run(b as u32, path, a + 1, b - 1, seg);
                self.routed[a] = 1;
            }
            // Where the chain stops: parent not loaded, a commit of an
            // earlier pin, or a root.
            let last = *chain.last().expect("non-empty");
            let mut open_ended = false;
            if let Some(p) = self.parent(last, 0) {
                if p == NONE {
                    for row in last + 1..=self.n {
                        self.push_seg((lane, row - 1), (lane, row), false, last);
                    }
                    open_ended = true;
                } else {
                    let p = p as usize;
                    for row in last + 1..p {
                        self.push_seg((lane, row - 1), (lane, row), false, last);
                    }
                    self.push_seg((lane, p - 1), (self.lane[p], p), false, last);
                }
                self.routed[last] = 1;
            }
            let edge = (!self.scratch.is_empty()).then_some(self.edges.len() as u32);
            self.flush_edge(lane as u16, open_ended);
            lanes.push(PinnedLane {
                pin,
                tip,
                end: last as u32,
                edge,
            });
        }
        let k = lanes.len() as u32;
        self.pin_tips = lanes.iter().map(|p| p.tip).collect();
        if k > 0 {
            self.next_free.iter_mut().for_each(|f| *f = k);
            // Pinned colours are never handed out to other paths.
            self.color_end = vec![u32::MAX; k as usize];
        }
        lanes
    }

    /// Connect the next unconnected parent of `start` (or place `start` if no
    /// path reached it yet).
    fn route(&mut self, start: usize) {
        let k = self.routed[start];
        let target = self.parent(start, k);

        // Merge connector into an existing path.
        if let Some(t) = target
            && k >= 1
            && t != NONE
            && self.placed(start)
            && self.placed(t as usize)
        {
            self.connect_into(start, t);
            return;
        }

        // New path.
        let path = self.path_color.len() as u32;
        let color = self.alloc_color(start as u32);
        self.path_color.push(color);
        let mut last = if self.placed(start) {
            (self.lane[start], start)
        } else {
            let l = self.take_lane(start);
            self.lane[start] = l;
            self.path_of[start] = path;
            (l, start)
        };

        let mut open_ended = false;
        let mut v = start;
        let mut end_row = start;
        if let Some(mut tgt) = target {
            let mut run_first = start + 1;
            let mut r = start + 1;
            loop {
                if r >= self.n {
                    // Parent not loaded: the line runs off the bottom.
                    self.push_seg(last, (last.0, self.n), false, v);
                    self.routed[v] += 1;
                    open_ended = true;
                    end_row = self.n;
                    break;
                }
                let is_tgt = tgt as usize == r;
                let arrive_placed = is_tgt && self.placed(r);
                let lane = if arrive_placed {
                    self.lane[r]
                } else {
                    self.take_lane(r)
                };
                self.push_seg(last, (lane, r), last.0 < lane, v);
                last = (lane, r);
                if is_tgt {
                    let seg = self.scratch.len() - (r - run_first) - 1;
                    self.add_run(tgt, path, run_first, r - 1, seg);
                    self.routed[v] += 1;
                    if arrive_placed {
                        end_row = r;
                        break;
                    }
                    self.lane[r] = lane;
                    self.path_of[r] = path;
                    v = r;
                    run_first = r + 1;
                    match self.parent(r, 0) {
                        Some(p) => tgt = p,
                        None => {
                            end_row = r;
                            break;
                        }
                    }
                }
                r += 1;
            }
        }
        self.color_end[color as usize] = end_row as u32;
        self.flush_edge(color, open_ended);
    }

    /// Earliest row at or after `from` where a line of `path` heads for
    /// `target` (leftmost lane on ties); at the latest the target itself.
    fn find_join(&self, from: u32, target: u32, path: u32) -> (u32, u32) {
        let mut best = (target, self.lane[target as usize]);
        let mut i = self.run_head[target as usize];
        while i != NONE {
            let run = self.runs[i as usize];
            if run.path == path && run.last >= from {
                let row = run.first.max(from);
                let seg =
                    &self.edges[run.edge as usize].segments[(run.seg + (row - run.first)) as usize];
                let lane = seg.to.lane as u32;
                if (row, lane) < best {
                    best = (row, lane);
                }
            }
            i = run.next;
        }
        best
    }

    /// Draw a merge line from `start` to the already placed `parent`, joining
    /// the parent's path where it first heads to `parent`.
    fn connect_into(&mut self, start: usize, parent: u32) {
        let pb = self.path_of[parent as usize];
        let color = self.path_color[pb as usize];
        let (join_row, join_lane) = self.find_join(start as u32 + 1, parent, pb);
        let join_row = join_row as usize;
        // Into a pinned branch whose tip it reaches before (or at) the join:
        // step into the pin's lane, empty above its tip, and run down it
        // instead of detouring through free lanes on the right. (Below the tip
        // the lane holds the pin's own nodes, which the line must not cross.)
        let pinned_lane = self
            .pin_tips
            .get(pb as usize)
            .filter(|&&tip| join_row as u32 <= tip)
            .map(|_| pb);
        let mut last = (self.lane[start], start);
        for r in start + 1..join_row {
            let lane = match pinned_lane {
                Some(l) => l,
                None => self.take_lane(r),
            };
            self.push_seg(last, (lane, r), last.0 < lane, start);
            last = (lane, r);
        }
        self.push_seg(last, (join_lane, join_row), true, start);
        self.add_run(parent, pb, start + 1, join_row - 1, 0);
        self.routed[start] += 1;
        self.flush_edge(color, false);
    }
}

/// Lay out `rows` (display order, newest first). See the crate docs for an
/// overview and the `layout` module source for the algorithm.
///
/// Never panics on odd input: unknown parents run off the bottom, duplicate
/// parents are ignored, parents listed *above* their child (bad ordering) are
/// treated as not loaded, duplicate row ids resolve to their first row.
pub fn layout(rows: &[GraphRow], options: &LayoutOptions) -> GraphLayout {
    let n = rows.len();
    assert!(n < NONE as usize, "too many rows");

    let mut index: HashMap<&str, u32, BuildHasherDefault<IdHasher>> =
        HashMap::with_capacity_and_hasher(n, Default::default());
    for (i, r) in rows.iter().enumerate() {
        index.entry(r.id.as_str()).or_insert(i as u32);
    }

    // Resolve parents.
    let mut par_start = Vec::with_capacity(n + 1);
    let mut par = Vec::with_capacity(n + n / 4);
    let mut first_parent_loaded = vec![false; n];
    let mut merge = vec![false; n];
    par_start.push(0u32);
    for (i, r) in rows.iter().enumerate() {
        let begin = par.len();
        let mut distinct = 0;
        for (j, pid) in r.parents.iter().enumerate() {
            if r.parents[..j].contains(pid) {
                continue;
            }
            distinct += 1;
            if options.first_parent_only && j > 0 {
                continue;
            }
            let p = match index.get(pid.as_str()) {
                Some(&p) if p as usize > i => p,
                _ => NONE,
            };
            // Several off-screen parents are kept: each gets its own open line.
            if p != NONE && par[begin..].contains(&p) {
                continue;
            }
            if j == 0 && p != NONE {
                first_parent_loaded[i] = true;
            }
            par.push(p);
        }
        merge[i] = distinct > 1;
        par_start.push(par.len() as u32);
    }

    let mut b = Builder {
        rows,
        n,
        par_start,
        par,
        routed: vec![0; n],
        lane: vec![0; n],
        path_of: vec![NONE; n],
        next_free: vec![0; n],
        run_head: vec![NONE; n],
        runs: Vec::with_capacity(n + n / 4),
        path_color: Vec::new(),
        color_end: Vec::new(),
        edges: Vec::new(),
        scratch: Vec::new(),
        pin_tips: Vec::new(),
    };

    // Pinned tips: loaded, in order, each row once.
    let mut tips: Vec<(usize, u32)> = Vec::with_capacity(options.pinned.len());
    for (pin, id) in options.pinned.iter().enumerate() {
        if let Some(&row) = index.get(id.as_str())
            && !tips.iter().any(|&(_, r)| r == row)
        {
            tips.push((pin, row));
        }
    }
    let pinned = if tips.is_empty() {
        Vec::new()
    } else {
        b.place_pins(&tips)
    };

    for i in 0..n {
        if !b.placed(i) {
            b.route(i);
        }
        while b.routed[i] < b.parent_count(i) {
            b.route(i);
        }
    }

    // Rows.
    let head = options.head.as_deref();
    let mut max_width = 0u16;
    let row_layouts: Vec<RowLayout> = (0..n)
        .map(|i| {
            let r = &rows[i];
            let node = match r.kind {
                RowKind::Uncommitted => NodeStyle::Uncommitted,
                RowKind::Stash => NodeStyle::Stash,
                RowKind::Commit if head == Some(r.id.as_str()) => NodeStyle::Current,
                RowKind::Commit if merge[i] => NodeStyle::Merge,
                RowKind::Commit => NodeStyle::Normal,
            };
            let width = lane16(b.next_free[i]);
            max_width = max_width.max(width);
            RowLayout {
                lane: lane16(b.lane[i]),
                color: b.path_color[b.path_of[i] as usize],
                node,
                width,
            }
        })
        .collect();

    // Loaded-parent adjacency (drop off-screen markers).
    let mut parent_start = Vec::with_capacity(n + 1);
    let mut parent_rows = Vec::with_capacity(b.par.len());
    parent_start.push(0u32);
    for i in 0..n {
        for k in b.par_start[i]..b.par_start[i + 1] {
            let p = b.par[k as usize];
            if p != NONE {
                parent_rows.push(p);
            }
        }
        parent_start.push(parent_rows.len() as u32);
    }

    // Children (counting sort keeps them ascending).
    let mut child_start = vec![0u32; n + 1];
    for &p in &parent_rows {
        child_start[p as usize + 1] += 1;
    }
    for i in 0..n {
        child_start[i + 1] += child_start[i];
    }
    let mut fill = child_start.clone();
    let mut child_rows = vec![0u32; parent_rows.len()];
    for c in 0..n {
        for &p in &parent_rows[parent_start[c] as usize..parent_start[c + 1] as usize] {
            child_rows[fill[p as usize] as usize] = c as u32;
            fill[p as usize] += 1;
        }
    }

    // Edge index: for each block of BLOCK rows, the edges having a segment
    // that starts in that block (CSR, edges ascending within a block).
    let blocks = (n as u32).div_ceil(BLOCK) as usize;
    let span = |e: &Edge| {
        let first = e.segments[0].from.row / BLOCK;
        let last = e.segments[e.segments.len() - 1].from.row / BLOCK;
        first as usize..=last as usize
    };
    let mut block_start = vec![0u32; blocks + 1];
    for e in &b.edges {
        for k in span(e) {
            block_start[k + 1] += 1;
        }
    }
    for k in 0..blocks {
        block_start[k + 1] += block_start[k];
    }
    let mut fill = block_start.clone();
    let mut block_edges = vec![0u32; block_start[blocks] as usize];
    for (ei, e) in b.edges.iter().enumerate() {
        for k in span(e) {
            block_edges[fill[k] as usize] = ei as u32;
            fill[k] += 1;
        }
    }

    GraphLayout {
        rows: row_layouts,
        edges: b.edges,
        max_width,
        pinned,
        parent_start,
        parent_rows,
        first_parent_loaded,
        child_start,
        child_rows,
        block_start,
        block_edges,
    }
}
