//! Rendering of the graph view: header with resizable columns, the
//! virtualised commit list, find bar, footer and loading/empty/error states.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Escape as InputEscape, Input};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _, h_flex, h_resizable, resizable_panel, v_flex,
    v_resizable,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::context_menu::{self, ContextTarget};
use super::format::{long_date, parse_color, short_date};
use super::painter::{GraphDecoration, GraphStyle};
use super::refs::{badge, badge_tooltip, submodule_badge};
use super::rows::{DisplayRow, GraphModel, RefBadge, RowKind};
use super::{ColumnId, GraphView, GraphViewEvent, ROW_HEIGHT};
use crate::repo_model::LoadState;
use crate::settings::Settings;
use crate::settings::graph::{DetailsPosition, EdgeStyle};

const HEADER_HEIGHT: f32 = 30.;
const SCROLLBAR_PAD: f32 = 12.;
const MIN_GRAPH: f32 = 64.;

/// Dragged when resizing a column.
#[derive(Clone)]
pub(crate) struct ColumnDrag(ColumnId);

struct DragGhost;
impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Resolved per-render layout values.
#[derive(Clone)]
struct Layout {
    graph_w: Pixels,
    date_w: Option<Pixels>,
    author_w: Option<Pixels>,
    commit_w: Option<Pixels>,
    row_h: Pixels,
}

impl GraphView {
    fn graph_style(&self, graph: &GraphModel, cx: &App) -> GraphStyle {
        let g = &Settings::get(cx).graph;
        let theme = cx.theme();
        let mut style = GraphStyle {
            colors: Arc::new(g.colors.iter().map(|c| parse_color(c)).collect()),
            edge_style: match g.edge_style {
                EdgeStyle::Rounded => ym_graph::EdgeStyle::Rounded,
                EdgeStyle::Angular => ym_graph::EdgeStyle::Angular,
            },
            lane_width: g.lane_width,
            row_height: g.row_height,
            background: theme.background,
            uncommitted: theme.muted_foreground,
            column_width: px(0.),
            muted_alpha: 0.5,
            pinned_lanes: graph.layout.pinned_lanes(),
        };
        let content = style.content_width(graph.auto_lanes);
        let cap = (self.table_width.get() / 3.).max(px(MIN_GRAPH));
        style.column_width = match self.columns.graph {
            Some(w) => px(w.max(MIN_GRAPH)),
            None => px(content.max(MIN_GRAPH)).min(cap),
        };
        self.last_graph_width.set(f32::from(style.column_width));
        style
    }

    fn layout(&self, graph_w: Pixels, cx: &App) -> Layout {
        let g = &Settings::get(cx).graph;
        Layout {
            graph_w,
            date_w: g.show_date_column.then_some(px(self.columns.date)),
            author_w: g.show_author_column.then_some(px(self.columns.author)),
            commit_w: g.show_commit_column.then_some(px(self.columns.commit)),
            row_h: px(g.row_height),
        }
    }

    pub(crate) fn render_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let position = Settings::get(cx).graph.details_position;
        let details_size = Settings::get(cx).graph.details_size;
        let table = self.render_table(window, cx);
        let body: AnyElement = if self.details_open {
            let details = div().size_full().child(self.details.clone());
            match position {
                DetailsPosition::Bottom => v_resizable("graph-details-split")
                    .on_resize(persist_details_size)
                    .child(resizable_panel().child(table))
                    .child(
                        resizable_panel()
                            .size(px(details_size))
                            .size_range(px(140.)..px(4000.))
                            .child(details),
                    )
                    .into_any_element(),
                DetailsPosition::Right => h_resizable("graph-details-split")
                    .on_resize(persist_details_size)
                    .child(resizable_panel().child(table))
                    .child(
                        resizable_panel()
                            .size(px(details_size.max(420.)))
                            .size_range(px(280.)..px(4000.))
                            .child(details),
                    )
                    .into_any_element(),
            }
        } else {
            table.into_any_element()
        };
        let keyboard_menu = self.keyboard_menu.as_ref().map(|(menu, pos, _)| {
            deferred(
                anchored()
                    .position(*pos)
                    .snap_to_window_with_margin(px(8.))
                    .child(menu.clone()),
            )
            .with_priority(1)
        });
        div()
            .key_context("GraphView")
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(body)
            .children(keyboard_menu)
    }

    fn render_table(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let width_cell = self.table_width.clone();
        let model = self.model.read(cx);
        let load = model.load.clone();
        let loading = load == LoadState::Loading || self.building;

        let mut root = div()
            .id("graph-table")
            .key_context("GraphTable")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                canvas(move |b, _, _| width_cell.set(b.size.width), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            );

        let graph = self.graph.clone();
        let Some(graph) = graph else {
            // No data yet.
            return match load {
                LoadState::Failed(msg) => root.child(self.render_error(msg, cx)),
                _ => root
                    .child(self.render_header(px(120.), cx))
                    .child(self.render_skeleton(cx)),
            };
        };

        let style = self.graph_style(&graph, cx);
        let layout = self.layout(style.column_width, cx);
        ROW_HEIGHT.with(|h| h.set(f32::from(layout.row_h)));

        root = root.child(self.render_header(layout.graph_w, cx));
        let progress = loading.then(|| {
            div()
                .absolute()
                .top(px(HEADER_HEIGHT - 1.))
                .left_0()
                .right_0()
                .child(progress_bar(theme.primary))
        });
        if let LoadState::Failed(msg) = &load {
            root = root.child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .bg(theme.danger.opacity(0.15))
                    .text_size(px(12.))
                    .child(format!("Refresh failed: {msg}"))
                    .child(
                        Button::new("retry-inline")
                            .label("Retry")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model.update(cx, |m, cx| m.refresh(cx))
                            })),
                    ),
            );
        }

        if graph.rows.is_empty() {
            return root.child(self.render_empty(&graph, cx));
        }

        let count = graph.rows.len() + usize::from(graph.more_available);
        let decoration = GraphDecoration {
            model: graph.clone(),
            style: style.clone(),
            hovered: self.hovered,
            selected: self.selected,
            muted: self.muted.clone(),
        };
        let list = uniform_list(
            "commit-rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                this.render_rows(range, &style, window, cx)
            }),
        )
        .with_decoration(decoration)
        .track_scroll(&self.scroll)
        .flex_1()
        .size_full();

        root = root.child(
            div().relative().flex_1().min_h_0().child(list).child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .w(Scrollbar::width())
                    .child(Scrollbar::vertical(&self.scroll)),
            ),
        );
        root = root.children(progress);
        if self.find.is_some() {
            root = root.child(self.render_find_bar(window, cx));
        }
        root
    }

    // ---------------------------------------------------------------------
    // Header
    // ---------------------------------------------------------------------

    fn render_header(&mut self, graph_w: Pixels, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let layout = self.layout(graph_w, cx);
        let handle = |id: ColumnId, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!("resize-{id:?}")))
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(7.))
                .cursor_col_resize()
                .flex()
                .justify_center()
                .child(div().w(px(1.)).h_full().bg(cx.theme().border.opacity(0.7)))
                .hover(|s| s.bg(cx.theme().primary.opacity(0.25)))
                .on_drag(ColumnDrag(id), |_, _, _, cx| cx.new(|_| DragGhost))
        };
        let label = |text: &'static str| {
            div()
                .px_2()
                .truncate()
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let fixed =
            |w: Option<Pixels>, text: &'static str, id: ColumnId, cx: &mut Context<Self>| {
                w.map(|w| {
                    div()
                        .relative()
                        .w(w)
                        .flex_none()
                        .h_full()
                        .flex()
                        .items_center()
                        .child(label(text))
                        .child(handle(id, cx).left(px(-3.)))
                })
            };
        let date = fixed(layout.date_w, "Date", ColumnId::Date, cx);
        let author = fixed(layout.author_w, "Author", ColumnId::Author, cx);
        let commit = fixed(layout.commit_w, "Commit", ColumnId::Commit, cx);
        h_flex()
            .id("graph-header")
            .flex_none()
            .h(px(HEADER_HEIGHT))
            .w_full()
            .pr(px(SCROLLBAR_PAD))
            .bg(theme.table_head)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .relative()
                    .w(layout.graph_w)
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(label("Graph"))
                    .child(handle(ColumnId::Graph, cx).right(px(-3.))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(label("Description")),
            )
            .children(date)
            .children(author)
            .children(commit)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ColumnDrag>, _, cx| {
                let id = e.drag(cx).0;
                let b = e.bounds;
                let x = e.event.position.x;
                let right = b.right() - px(SCROLLBAR_PAD);
                let c = &mut this.columns;
                let g = &Settings::get(cx).graph;
                let commit = if g.show_commit_column { c.commit } else { 0. };
                let author = if g.show_author_column { c.author } else { 0. };
                let clamp = |v: Pixels, min: f32| f32::from(v).clamp(min, 600.);
                match id {
                    ColumnId::Graph => c.graph = Some(clamp(x - b.left(), MIN_GRAPH)),
                    ColumnId::Commit => c.commit = clamp(right - x, 50.),
                    ColumnId::Author => c.author = clamp(right - px(commit) - x, 50.),
                    ColumnId::Date => c.date = clamp(right - px(commit + author) - x, 50.),
                }
                cx.notify();
            }))
            .on_drop(cx.listener(|this, _: &ColumnDrag, _, cx| this.persist_columns(cx)))
    }

    // ---------------------------------------------------------------------
    // Rows
    // ---------------------------------------------------------------------

    fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        style: &GraphStyle,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(graph) = self.graph.clone() else {
            return Vec::new();
        };
        let layout = self.layout(style.column_width, cx);
        let auto_more = Settings::get(cx).graph.auto_load_more;
        let n = graph.rows.len();
        if auto_more && graph.more_available && range.end + 40 >= n && !self.load_more_requested {
            let view = cx.entity().downgrade();
            cx.defer(move |cx| {
                view.update(cx, |v, cx| v.request_load_more(cx)).ok();
            });
        }
        let mut out = Vec::with_capacity(range.len());
        for ix in range {
            if ix >= n {
                out.push(self.render_footer(&layout, cx).into_any_element());
            } else {
                out.push(
                    self.render_row(ix, &graph, style, &layout, cx)
                        .into_any_element(),
                );
            }
        }
        out
    }

    fn render_footer(&self, layout: &Layout, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let loading = self.load_more_requested || self.model.read(cx).load == LoadState::Loading;
        h_flex()
            .id("load-more")
            .h(layout.row_h)
            .w_full()
            .justify_center()
            .gap_2()
            .text_size(px(12.))
            .text_color(theme.muted_foreground)
            .when(loading, |d| {
                d.child(Spinner::new().xsmall())
                    .child("Loading more commits…")
            })
            .when(!loading, |d| {
                d.child(
                    Button::new("load-more-btn")
                        .label("Load more commits")
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| this.request_load_more(cx))),
                )
            })
    }

    fn render_row(
        &self,
        ix: usize,
        graph: &Arc<GraphModel>,
        style: &GraphStyle,
        layout: &Layout,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let settings = &Settings::get(cx).graph;
        let date_format = settings.date_format;
        let row = &graph.rows[ix];
        let row_layout = graph.layout.rows.get(ix).copied();
        let lane_color = row_layout.map_or(theme.muted_foreground, |l| style.color(l.color));
        let muted = self.muted.get(ix).copied().unwrap_or(false);
        let is_head = graph.head_row == Some(ix);
        let selected = self.selected == Some(ix);
        let compared = self.compare == Some(ix);
        let find = self.find.as_ref();
        let is_match = find.is_some_and(|f| f.matches.binary_search(&ix).is_ok());
        let is_current_match =
            find.is_some_and(|f| f.current.and_then(|c| f.matches.get(c)) == Some(&ix));

        let bg = if selected {
            theme.primary.opacity(0.24)
        } else if compared {
            theme.primary.opacity(0.14)
        } else if is_current_match {
            theme.warning.opacity(0.22)
        } else if is_match {
            theme.warning.opacity(0.08)
        } else {
            transparent_black()
        };
        let text_color = if muted {
            theme.muted_foreground
        } else {
            theme.foreground
        };

        // --- description ---------------------------------------------------
        let mut desc = h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(5.))
            .pl(px(4.))
            .pr_2()
            .overflow_hidden();
        for (bi, b) in row.refs.iter().enumerate() {
            desc = desc.child(self.render_badge(ix, bi, row, b, lane_color, cx));
        }
        for (si, path) in row.submodules.iter().enumerate() {
            let abs = graph.submodule_paths.get(path.as_ref()).cloned();
            desc = desc.child(
                submodule_badge(path, cx)
                    .id(("submodule", ix * 64 + si))
                    .cursor_pointer()
                    .tooltip({
                        let text: SharedString =
                            format!("Submodule {path} updated in this commit — click to open")
                                .into();
                        move |window, cx| Tooltip::new(text.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if let Some(abs) = &abs {
                            cx.emit(GraphViewEvent::OpenRepository(abs.clone()));
                        }
                        cx.stop_propagation();
                    })),
            );
        }
        let bold = row.kind == RowKind::Uncommitted || is_head;
        let subject: SharedString = row.subject.clone();
        let highlights = match find.and_then(|f| f.matcher.as_ref()) {
            Some(m) if is_match => m
                .ranges(&subject)
                .into_iter()
                .map(|r| {
                    (
                        r,
                        HighlightStyle {
                            background_color: Some(theme.warning.opacity(0.45)),
                            color: Some(theme.foreground),
                            ..Default::default()
                        },
                    )
                })
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        desc = desc.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(text_color)
                .when(bold, |d| d.font_weight(FontWeight::BOLD))
                .when(row.kind == RowKind::Stash, |d| d.italic())
                .child(StyledText::new(subject).with_highlights(highlights)),
        );

        // --- other columns ---------------------------------------------------
        let now = chrono::Utc::now().timestamp();
        let date_text: SharedString = short_date(row.time, date_format, now).into();
        let cell = |w: Pixels| {
            div()
                .w(w)
                .flex_none()
                .px_2()
                .truncate()
                .text_color(theme.muted_foreground)
        };
        let date = layout.date_w.map(|w| cell(w).child(date_text));
        let author = layout.author_w.map(|w| cell(w).child(row.author.clone()));
        let hash_match = find
            .and_then(|f| f.matcher.as_ref())
            .is_some_and(|m| m.hash_matches(&row.id));
        let commit = layout.commit_w.map(|w| {
            cell(w)
                .font_family(theme.mono_font_family.clone())
                .text_size(px(12.))
                .when(hash_match, |d| d.text_color(theme.warning))
                .child(row.short_id.clone())
        });

        // --- graph cell with node tooltip -----------------------------------
        let node_x = row_layout.map_or(0., |l| style.lane_x(l.lane));
        let tooltip = node_tooltip(graph, ix);
        let graph_cell = div()
            .w(layout.graph_w)
            .flex_none()
            .h_full()
            .relative()
            .when(f32::from(layout.graph_w) > node_x, |d| {
                d.child(
                    div()
                        .id(("node", ix))
                        .absolute()
                        .left(px(node_x - 8.))
                        .top(layout.row_h / 2. - px(8.))
                        .size(px(16.))
                        .rounded_full()
                        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx)),
                )
            });

        let target = ContextTarget {
            row_index: ix,
            row: row.clone(),
            badge: None,
            view: cx.entity().downgrade(),
            focus: self.focus.clone(),
            select_on_open: true,
        };
        let repo = self.model.clone();
        h_flex()
            .id(("row", ix))
            .h(layout.row_h)
            .w_full()
            .pr(px(SCROLLBAR_PAD))
            .text_size(px(13.))
            .bg(bg)
            .relative()
            .when(selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(theme.primary),
                )
            })
            .when(!selected, |d| {
                d.hover(|s| s.bg(theme.foreground.opacity(0.05)))
            })
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                this.click_row(ix, e, window, cx)
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let new = if *hovered {
                    Some(ix)
                } else if this.hovered == Some(ix) {
                    None
                } else {
                    this.hovered
                };
                if new != this.hovered {
                    this.hovered = new;
                    cx.notify();
                }
            }))
            .child(graph_cell)
            .child(desc)
            .children(date)
            .children(author)
            .children(commit)
            .context_menu(move |menu, window, cx| {
                context_menu::build(menu, &target, &repo, window, cx)
            })
    }

    fn render_badge(
        &self,
        ix: usize,
        bi: usize,
        row: &DisplayRow,
        b: &RefBadge,
        color: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let target = ContextTarget {
            row_index: ix,
            row: row.clone(),
            badge: Some(b.clone()),
            view: cx.entity().downgrade(),
            focus: self.focus.clone(),
            select_on_open: true,
        };
        let repo = self.model.clone();
        let text: SharedString = badge_tooltip(b).into();
        badge(b, color, cx)
            .id(("badge", ix * 64 + bi))
            .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
            .context_menu(move |menu, window, cx| {
                context_menu::build(menu, &target, &repo, window, cx)
            })
    }

    // ---------------------------------------------------------------------
    // Find bar
    // ---------------------------------------------------------------------

    fn render_find_bar(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let g = &Settings::get(cx).graph;
        let (case, regex) = (g.find_case_sensitive, g.find_regex);
        let find = self.find.as_ref().expect("find open");
        let status: SharedString = if let Some(err) = &find.error {
            err.clone().into()
        } else if find.matcher.is_none() {
            "".into()
        } else if find.matches.is_empty() {
            "No results".into()
        } else {
            format!(
                "{} of {}",
                find.current.map_or(0, |c| c + 1),
                find.matches.len()
            )
            .into()
        };
        let has_error = find.error.is_some();
        h_flex()
            .key_context("FindBar")
            .absolute()
            .top(px(HEADER_HEIGHT + 6.))
            .right(px(SCROLLBAR_PAD + 12.))
            .w(px(460.))
            .h(px(34.))
            .px_1()
            .gap_1()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(if has_error {
                theme.danger
            } else {
                theme.border
            })
            .bg(theme.background)
            .shadow_lg()
            .occlude()
            .on_action(cx.listener(|this, _: &InputEscape, window, cx| this.close_find(window, cx)))
            .child(
                div().flex_1().child(
                    Input::new(&find.input)
                        .small()
                        .appearance(false)
                        .cleanable(false),
                ),
            )
            .child(
                div()
                    .min_w(px(64.))
                    .text_size(px(11.5))
                    .text_color(if has_error {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
                    .truncate()
                    .child(status),
            )
            .child(
                Button::new("find-case")
                    .icon(IconName::CaseSensitive)
                    .xsmall()
                    .ghost()
                    .toggled(case)
                    .tooltip("Match case")
                    .on_click(cx.listener(|this, _, _, cx| {
                        Settings::update(cx, |s| {
                            s.graph.find_case_sensitive = !s.graph.find_case_sensitive
                        });
                        this.update_find(cx);
                    })),
            )
            .child(
                Button::new("find-regex")
                    .label(".*")
                    .xsmall()
                    .ghost()
                    .toggled(regex)
                    .tooltip("Use regular expression")
                    .on_click(cx.listener(|this, _, _, cx| {
                        Settings::update(cx, |s| s.graph.find_regex = !s.graph.find_regex);
                        this.update_find(cx);
                    })),
            )
            .child(
                Button::new("find-prev")
                    .icon(IconName::ChevronUp)
                    .xsmall()
                    .ghost()
                    .tooltip("Previous match (Shift+Enter)")
                    .on_click(cx.listener(|this, _, w, cx| this.step_find(-1, w, cx))),
            )
            .child(
                Button::new("find-next")
                    .icon(IconName::ChevronDown)
                    .xsmall()
                    .ghost()
                    .tooltip("Next match (Enter)")
                    .on_click(cx.listener(|this, _, w, cx| this.step_find(1, w, cx))),
            )
            .child(
                Button::new("find-close")
                    .icon(IconName::Close)
                    .xsmall()
                    .ghost()
                    .tooltip("Close (Esc)")
                    .on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx))),
            )
    }

    // ---------------------------------------------------------------------
    // States
    // ---------------------------------------------------------------------

    fn render_skeleton(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let row_h = px(Settings::get(cx).graph.row_height);
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .overflow_hidden()
            .children((0..18).map(|i| {
                let w = [62., 48., 71., 39., 55., 66., 44.][i % 7];
                h_flex()
                    .h(row_h)
                    .px_3()
                    .gap_3()
                    .child(
                        div()
                            .w(px(88.))
                            .flex()
                            .pl(px(8. + (i % 3) as f32 * 16.))
                            .child(div().size(px(9.)).rounded_full().bg(theme.skeleton)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Skeleton::new().h(px(10.)).w(relative(w / 100.))),
                    )
                    .child(Skeleton::new().h(px(10.)).w(px(96.)))
                    .child(Skeleton::new().h(px(10.)).w(px(96.)))
                    .child(Skeleton::new().h(px(10.)).w(px(56.)))
            }))
    }

    fn render_error(&self, msg: String, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Unable to load repository"),
            )
            .child(
                div()
                    .max_w(px(640.))
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .font_family(theme.mono_font_family.clone())
                    .child(msg),
            )
            .child(
                Button::new("retry")
                    .label("Retry")
                    .small()
                    .primary()
                    .on_click(
                        cx.listener(|this, _, _, cx| this.model.update(cx, |m, cx| m.refresh(cx))),
                    ),
            )
    }

    fn render_empty(&self, graph: &GraphModel, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let branch = graph
            .head_branch
            .clone()
            .unwrap_or_else(|| "the current branch".into());
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("No commits yet"),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "Create the first commit on {branch} to see the graph."
                    )),
            )
    }
}

/// Remember the details panel size after the user drags the divider.
fn persist_details_size(
    state: &Entity<gpui_kit::component::ResizableState>,
    _: &mut Window,
    cx: &mut App,
) {
    if let Some(size) = state.read(cx).sizes().last().copied() {
        let size = f32::from(size).round();
        if (Settings::get(cx).graph.details_size - size).abs() >= 1. {
            Settings::update(cx, |s| s.graph.details_size = size);
        }
    }
}

/// Tooltip text for a graph node.
fn node_tooltip(graph: &GraphModel, ix: usize) -> SharedString {
    let row = &graph.rows[ix];
    let mut lines = Vec::new();
    match row.kind {
        RowKind::Uncommitted => {
            lines.push(format!("Uncommitted changes ({} paths)", row.changed_paths));
        }
        RowKind::Stash => lines.push(format!("Stash {}", row.short_id)),
        RowKind::Commit => lines.push(format!("Commit {}", row.short_id)),
    }
    if let Some(lane) = graph.layout.rows.get(ix).map(|r| r.lane)
        && let Some(p) = graph.pinned.get(lane as usize)
    {
        lines.push(format!("Pinned lane: {} ({})", p.name, p.ref_name));
    }
    if row.kind == RowKind::Commit && graph.head_row.is_some() {
        let inc = graph.head_ancestors.get(ix).copied().unwrap_or(false);
        lines.push(if inc {
            "Included in HEAD".to_string()
        } else {
            "Not included in HEAD".to_string()
        });
    }
    let fmt = |v: Vec<String>| {
        if v.len() > 10 {
            format!("{}, … , {}", v[..5].join(", "), v[v.len() - 5..].join(", "))
        } else {
            v.join(", ")
        }
    };
    let mut branches = Vec::new();
    let mut tags = Vec::new();
    for b in &row.refs {
        match b {
            RefBadge::Local { name, remotes, .. } => {
                branches.push(name.to_string());
                branches.extend(remotes.iter().map(|r| format!("{r}/{name}")));
            }
            RefBadge::Remote { name, .. } => branches.push(name.to_string()),
            RefBadge::Tag { name, .. } => tags.push(name.to_string()),
            RefBadge::Stash { .. } => {}
        }
    }
    if !branches.is_empty() {
        lines.push(format!("Branches: {}", fmt(branches)));
    }
    if !tags.is_empty() {
        lines.push(format!("Tags: {}", fmt(tags)));
    }
    if row.kind != RowKind::Uncommitted {
        lines.push(long_date(row.time));
    }
    lines.join("\n").into()
}

/// Thin indeterminate progress bar shown while reloading with data on screen.
fn progress_bar(color: Hsla) -> impl IntoElement {
    div()
        .relative()
        .h(px(2.))
        .w_full()
        .flex_none()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .h_full()
                .w(relative(0.3))
                .bg(color)
                .with_animation(
                    "reload-progress",
                    Animation::new(Duration::from_millis(1100)).repeat(),
                    |el, t| el.left(relative(-0.3 + 1.3 * t)),
                ),
        )
}
