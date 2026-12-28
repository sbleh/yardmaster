//! Graph painting: a `uniform_list` decoration that strokes the edges and
//! nodes of the visible rows only, on top of the row backgrounds.

use std::ops::Range;
use std::sync::Arc;

use gpui_kit::*;
use ym_graph::{EdgeStyle, Metrics, NodeStyle, PathCmd};

use super::rows::GraphModel;

/// Visual parameters, resolved from settings + theme once per render.
#[derive(Clone)]
pub struct GraphStyle {
    pub colors: Arc<Vec<Hsla>>,
    pub edge_style: EdgeStyle,
    pub lane_width: f32,
    pub row_height: f32,
    /// Background used for the "shadow" under lines and node rings.
    pub background: Hsla,
    pub uncommitted: Hsla,
    /// Width of the graph column (content is clipped/faded beyond it).
    pub column_width: Pixels,
    /// Muted rows get dimmed nodes.
    pub muted_alpha: f32,
    /// Number of pinned lanes: colours `0..pinned_lanes` belong to them.
    pub pinned_lanes: u16,
}

impl GraphStyle {
    pub fn metrics(&self) -> Metrics {
        Metrics {
            lane_width: self.lane_width,
            row_height: self.row_height,
            offset_x: self.lane_width * 0.5 + 8.0,
        }
    }

    pub fn color(&self, index: u16) -> Hsla {
        if self.colors.is_empty() {
            return gpui_kit::blue();
        }
        self.colors[palette_index(index, self.pinned_lanes, self.colors.len())]
    }

    /// Natural width of the graph for `lanes` lanes.
    pub fn content_width(&self, lanes: u16) -> f32 {
        let m = self.metrics();
        m.offset_x * 2.0 + (lanes.max(1) - 1) as f32 * m.lane_width
    }

    /// x of a lane's centre relative to the graph column.
    pub fn lane_x(&self, lane: u16) -> f32 {
        let m = self.metrics();
        m.offset_x + lane as f32 * m.lane_width
    }
}

/// Palette slot for layout colour `index`. Pinned lanes own colours
/// `0..pinned` (pin order); the other paths rotate through the rest of the
/// palette so they don't repeat a pinned colour, unless the palette has no
/// colour left over.
pub fn palette_index(index: u16, pinned: u16, len: usize) -> usize {
    let (index, pinned) = (index as usize, pinned as usize);
    if index < pinned || pinned >= len {
        index % len
    } else {
        pinned + (index - pinned) % (len - pinned)
    }
}

pub struct GraphDecoration {
    pub model: Arc<GraphModel>,
    pub style: GraphStyle,
    pub hovered: Option<usize>,
    pub selected: Option<usize>,
    /// Per-row mute flags (merge / not-in-HEAD), same length as rows.
    pub muted: Arc<Vec<bool>>,
}

impl UniformListDecoration for GraphDecoration {
    fn compute(
        &self,
        visible_range: Range<usize>,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        _item_height: Pixels,
        _item_count: usize,
        _window: &mut Window,
        _cx: &mut App,
    ) -> AnyElement {
        let model = self.model.clone();
        let style = self.style.clone();
        let hovered = self.hovered;
        let selected = self.selected;
        let muted = self.muted.clone();
        // Viewport in window coordinates (bounds.origin is the top of row 0).
        let viewport = Bounds::new(
            bounds.origin - scroll_offset,
            size(style.column_width, bounds.size.height),
        );
        let hints = pinned_hints(&model, &style, visible_range.start, -scroll_offset.y);
        let canvas = canvas(
            |_, _, _| (),
            move |cbounds, _, window, _cx| {
                let origin = cbounds.origin;
                window.with_content_mask(Some(ContentMask { bounds: viewport }), |window| {
                    paint_rows(
                        &model,
                        &style,
                        origin,
                        visible_range.clone(),
                        hovered,
                        selected,
                        &muted,
                        window,
                    );
                });
                // Fade out the overflow at the right edge of the column.
                let content = px(style.content_width(model.layout.max_width));
                if content > style.column_width {
                    let fade = px(18.);
                    let fade_bounds = Bounds::new(
                        point(viewport.right() - fade, viewport.top()),
                        size(fade, viewport.size.height),
                    );
                    let mut transparent = style.background;
                    transparent.a = 0.;
                    window.paint_quad(fill(
                        fade_bounds,
                        linear_gradient(
                            90.,
                            linear_color_stop(transparent, 0.),
                            linear_color_stop(style.background, 1.),
                        ),
                    ));
                }
            },
        )
        .size_full();
        if hints.is_empty() {
            return canvas.into_any_element();
        }
        div()
            .size_full()
            .relative()
            .child(canvas)
            .children(hints)
            .into_any_element()
    }
}

/// Small lane-coloured name labels at the top of the graph column for
/// pinned lanes whose tip is scrolled out of view while their line still
/// runs through the top of the viewport. Stacked in lane order, each
/// starting at its lane, so they read as a staircase.
fn pinned_hints(model: &GraphModel, style: &GraphStyle, first: usize, top: Pixels) -> Vec<Div> {
    let layout = &model.layout;
    let row_h = style.row_height;
    // First row whose upper half is visible.
    let first = (first as f32).max((f32::from(top) / row_h + 0.5).floor()) as u32;
    let mut out = Vec::new();
    for (lane, info) in model.pinned.iter().enumerate() {
        let lane = lane as u16;
        let Some(p) = layout.pinned.get(lane as usize) else {
            break;
        };
        if p.tip >= first || !layout.pinned_line_at(lane, first) {
            continue;
        }
        let x = style.lane_x(lane) - 4.0;
        if px(x) >= style.column_width {
            continue;
        }
        let color = style.color(lane);
        let y = top + px(3.0 + out.len() as f32 * 15.0);
        out.push(
            div()
                .absolute()
                .left(px(x))
                .top(y)
                .max_w((style.column_width - px(x) - px(2.)).max(px(0.)))
                .h(px(13.))
                .px(px(4.))
                .rounded(px(3.))
                .border_1()
                .border_color(color.opacity(0.55))
                .bg(style.background.opacity(0.88))
                .text_color(color)
                .text_size(px(9.5))
                .line_height(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(info.name.clone()),
        );
    }
    out
}

fn to_point(origin: Point<Pixels>, x: f32, y: f32) -> Point<Pixels> {
    point(origin.x + px(x), origin.y + px(y))
}

fn build_path(cmds: &[PathCmd], origin: Point<Pixels>, builder: &mut PathBuilder) {
    for cmd in cmds {
        match *cmd {
            PathCmd::MoveTo(x, y) => builder.move_to(to_point(origin, x, y)),
            PathCmd::LineTo(x, y) => builder.line_to(to_point(origin, x, y)),
            PathCmd::CubicTo { c1, c2, to } => builder.cubic_bezier_to(
                to_point(origin, to.0, to.1),
                to_point(origin, c1.0, c1.1),
                to_point(origin, c2.0, c2.1),
            ),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_rows(
    model: &GraphModel,
    style: &GraphStyle,
    origin: Point<Pixels>,
    range: Range<usize>,
    hovered: Option<usize>,
    selected: Option<usize>,
    muted: &[bool],
    window: &mut Window,
) {
    let layout = &model.layout;
    if layout.rows.is_empty() || range.is_empty() {
        return;
    }
    let m = style.metrics();
    let rows = range.start as u32..range.end as u32;

    // Collect strokes first so all shadows go below all lines.
    let mut strokes: Vec<(Hsla, bool, Vec<PathCmd>)> = Vec::new();
    for e in layout.edges_in(rows.clone()) {
        let edge = &layout.edges[e];
        let color = style.color(edge.color);
        for path in ym_graph::edge_paths(edge, rows.clone(), style.edge_style, &m) {
            strokes.push((
                if path.uncommitted {
                    style.uncommitted
                } else {
                    color
                },
                path.uncommitted,
                path.cmds,
            ));
        }
    }

    let mut shadow = style.background;
    shadow.a = 0.85;
    for (_, _, cmds) in &strokes {
        let mut b = PathBuilder::stroke(px(5.));
        build_path(cmds, origin, &mut b);
        if let Ok(p) = b.build() {
            window.paint_path(p, shadow);
        }
    }
    for (color, dashed, cmds) in &strokes {
        let mut b = PathBuilder::stroke(px(2.));
        if *dashed {
            b = b.dash_array(&[px(3.), px(3.)]);
        }
        build_path(cmds, origin, &mut b);
        if let Ok(p) = b.build() {
            window.paint_path(p, *color);
        }
    }

    // Nodes.
    for r in range {
        let Some(row) = layout.rows.get(r) else { break };
        let (x, y) = ym_graph::point_xy(
            ym_graph::Point {
                lane: row.lane,
                row: r as u32,
            },
            &m,
        );
        let center = to_point(origin, x, y);
        let mut color = style.color(row.color);
        if muted.get(r).copied().unwrap_or(false) {
            color = color.opacity(style.muted_alpha.max(0.55));
        }
        let emphasis = if hovered == Some(r) || selected == Some(r) {
            1.0
        } else {
            0.0
        };
        paint_node(window, center, row.node, color, style, emphasis);
    }
}

fn circle(center: Point<Pixels>, r: f32) -> Bounds<Pixels> {
    Bounds::new(
        point(center.x - px(r), center.y - px(r)),
        size(px(r * 2.), px(r * 2.)),
    )
}

fn paint_node(
    window: &mut Window,
    center: Point<Pixels>,
    node: NodeStyle,
    color: Hsla,
    style: &GraphStyle,
    emphasis: f32,
) {
    let bg = style.background;
    let r = 4.0 + emphasis;
    match node {
        NodeStyle::Normal | NodeStyle::Merge => {
            let r = if node == NodeStyle::Merge { r - 0.5 } else { r };
            // Background ring separates the dot from crossing lines.
            window.paint_quad(quad(
                circle(center, r + 1.5),
                px(r + 1.5),
                bg,
                px(0.),
                bg,
                BorderStyle::Solid,
            ));
            window.paint_quad(quad(
                circle(center, r),
                px(r),
                color,
                px(0.),
                color,
                BorderStyle::Solid,
            ));
        }
        NodeStyle::Current => {
            let r = r + 1.0;
            window.paint_quad(quad(
                circle(center, r + 1.),
                px(r + 1.),
                bg,
                px(0.),
                bg,
                BorderStyle::Solid,
            ));
            window.paint_quad(quad(
                circle(center, r),
                px(r),
                bg,
                px(2.5),
                color,
                BorderStyle::Solid,
            ));
        }
        NodeStyle::Uncommitted => {
            let c = style.uncommitted;
            window.paint_quad(quad(
                circle(center, r + 1.5),
                px(r + 1.5),
                bg,
                px(0.),
                bg,
                BorderStyle::Solid,
            ));
            window.paint_quad(quad(
                circle(center, r + 0.5),
                px(r + 0.5),
                bg,
                px(2.),
                c,
                BorderStyle::Solid,
            ));
        }
        NodeStyle::Stash => {
            let outer = r + 1.0;
            window.paint_quad(quad(
                circle(center, outer + 1.),
                px(outer + 1.),
                bg,
                px(0.),
                bg,
                BorderStyle::Solid,
            ));
            window.paint_quad(quad(
                circle(center, outer),
                px(outer),
                bg,
                px(1.5),
                color,
                BorderStyle::Solid,
            ));
            window.paint_quad(quad(
                circle(center, 2.),
                px(2.),
                color,
                px(0.),
                color,
                BorderStyle::Solid,
            ));
        }
    }
}
