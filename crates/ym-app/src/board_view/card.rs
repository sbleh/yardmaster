//! Card rendering of the branch board.

use gpui_kit::component::ActiveTheme;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ym_git::board::BoardData;
use ym_git::github::{Checks, PrState, Review};

use super::classify::{self, Column, Placed};
use crate::graph_view::format::{parse_color, relative};
use crate::settings::Settings;
use crate::workspace::util::{Lucide, icon};

/// Stable colour of a person (from the graph's lane palette).
fn person_color(name: &str, cx: &App) -> Hsla {
    let colors = &Settings::get(cx).graph.colors;
    if colors.is_empty() {
        return cx.theme().primary;
    }
    let h = name
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    parse_color(&colors[h as usize % colors.len()])
}

fn avatar(name: &str, cx: &App) -> Div {
    let c = person_color(name, cx);
    div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(18.))
        .flex_shrink_0()
        .rounded_full()
        .bg(c.opacity(0.22))
        .text_color(c)
        .text_size(px(9.))
        .font_weight(FontWeight::BOLD)
        .child(classify::initials(name))
}

/// Small rounded label.
fn chip(text: impl Into<SharedString>, fg: Hsla, bg: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .px_1p5()
        .py(px(1.))
        .rounded(px(4.))
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .whitespace_nowrap()
        .child(text.into())
}

pub fn column_dot(col: Column, cx: &App) -> Div {
    let t = cx.theme();
    let c = match col {
        Column::Active => t.success,
        Column::Review => t.info,
        Column::Stale => t.warning,
        Column::Merged => t.muted_foreground,
    };
    div().size(px(8.)).rounded_full().bg(c)
}

/// "↑3 ↓12" against the base, with the behind count highlighted when large.
fn ahead_behind(p: &Placed, base: &str, cx: &App) -> Option<Div> {
    let t = cx.theme();
    let (a, b) = (p.card.ahead?, p.card.behind?);
    let behind_color = if b >= 100 {
        t.danger
    } else if b >= 20 {
        t.warning
    } else {
        t.muted_foreground
    };
    Some(
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(chip(format!("↑{a}"), t.foreground, t.muted.opacity(0.8)))
            .child(chip(
                format!("↓{b} {base}"),
                behind_color,
                t.muted.opacity(0.8),
            )),
    )
}

/// Where the branch lives and whether the local copy is in sync.
fn location(p: &Placed, cx: &App) -> Option<Div> {
    let t = cx.theme();
    let c = p.card;
    let muted = t.muted_foreground;
    let bg = t.transparent;
    let (ic, text, color) = match (&c.local, &c.remote, c.sync) {
        (Some(_), None, _) => (Lucide::Laptop, "local only".to_string(), t.warning),
        (None, Some(_), _) => (Lucide::Cloud, "remote".to_string(), muted),
        (Some(_), Some(_), Some(s)) if s.gone => {
            (Lucide::Laptop, "upstream gone".into(), t.warning)
        }
        (Some(_), Some(_), Some(s)) if s.ahead > 0 && s.behind > 0 => (
            Lucide::Laptop,
            format!("local ↑{} ↓{} diverged", s.ahead, s.behind),
            t.danger,
        ),
        (Some(_), Some(_), Some(s)) if s.ahead > 0 => {
            (Lucide::Laptop, format!("{} unpushed", s.ahead), t.warning)
        }
        (Some(_), Some(_), Some(s)) if s.behind > 0 => {
            (Lucide::Laptop, format!("local {} behind", s.behind), t.info)
        }
        (Some(_), Some(_), _) => (Lucide::Laptop, "local in sync".into(), muted),
        (None, None, _) => return None,
    };
    Some(
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .bg(bg)
            .text_xs()
            .whitespace_nowrap()
            .text_color(color)
            .child(icon(ic).size(px(11.)).text_color(color))
            .child(text),
    )
}

fn pr_row(p: &Placed, cx: &App) -> Option<Div> {
    let t = cx.theme();
    let pr = p.pr?;
    let (ic, color, state) = match pr.state {
        PrState::Open => (Lucide::GitPullRequest, t.success, "Open"),
        PrState::Draft => (Lucide::GitPullRequestDraft, t.muted_foreground, "Draft"),
        PrState::Merged => (Lucide::GitMerge, t.primary, "Merged"),
        PrState::Closed => (Lucide::GitPullRequestClosed, t.danger, "Closed"),
    };
    let checks = match pr.checks {
        Checks::None => None,
        Checks::Passing => Some((Lucide::CircleCheck, t.success, "Checks passing")),
        Checks::Failing => Some((Lucide::CircleX, t.danger, "Checks failing")),
        Checks::Pending => Some((Lucide::CircleDot, t.warning, "Checks running")),
    };
    let review = match pr.review {
        Review::None => None,
        Review::Requested => Some(("Review requested", t.info)),
        Review::Approved => Some(("Approved", t.success)),
        Review::ChangesRequested => Some(("Changes requested", t.danger)),
    };
    Some(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .pt_1()
            .border_t_1()
            .border_color(t.border.opacity(0.6))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .child(icon(ic).size(px(13.)).text_color(color))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(format!("#{} {state}", pr.number)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .line_clamp(2)
                            .text_ellipsis()
                            .min_w_0()
                            .child(pr.title.clone()),
                    ),
            )
            .when(checks.is_some() || review.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .children(checks.map(|(ic, c, label)| {
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(c)
                                .child(icon(ic).size(px(12.)).text_color(c))
                                .child(label)
                        }))
                        .children(review.map(|(label, c)| chip(label, c, c.opacity(0.12)))),
                )
            }),
    )
}

fn frame(id: SharedString, selected: bool, focused: bool, cx: &App) -> Stateful<Div> {
    let t = cx.theme();
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded(t.radius_lg)
        .bg(t.background)
        .border_1()
        .border_color(if selected {
            if focused {
                t.primary
            } else {
                t.primary.opacity(0.5)
            }
        } else {
            t.border
        })
        .when(selected, |d| d.shadow_sm())
        .hover(|s| s.border_color(t.primary.opacity(0.6)))
        .cursor_pointer()
}

/// A card of a column.
pub fn branch(
    p: &Placed,
    data: &BoardData,
    now: i64,
    stale_days: u32,
    selected: bool,
    focused: bool,
    cx: &App,
) -> Stateful<Div> {
    let t = cx.theme();
    let c = p.card;
    let owner = classify::owner(c, p.pr);
    let age = now - c.time;
    let stale = p.column == Column::Stale && age > i64::from(stale_days) * 86_400;
    let full_time = crate::graph_view::format::long_date(c.time);
    frame(
        SharedString::from(format!("card-{}", c.name)),
        selected,
        focused,
        cx,
    )
    .when(p.column == Column::Merged, |d| d.opacity(0.75))
    .child(
        div()
            .flex()
            .items_start()
            .gap_1()
            .min_w_0()
            .child(
                icon(Lucide::GitBranch)
                    .size(px(13.))
                    .text_color(t.muted_foreground),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .min_w_0()
                    .flex_1()
                    .child(c.name.clone()),
            )
            .when(c.is_head, |d| {
                d.child(chip("✓ HEAD", t.success, t.success.opacity(0.14)))
            }),
    )
    .child(
        div()
            .text_xs()
            .text_color(t.muted_foreground)
            .line_clamp(2)
            .text_ellipsis()
            .child(c.subject.clone()),
    )
    .child(
        div()
            .id(SharedString::from(format!("card-owner-{}", c.name)))
            .flex()
            .items_center()
            .gap_1p5()
            .min_w_0()
            .child(avatar(&owner, cx))
            .child(div().text_xs().truncate().min_w_0().child(owner.clone()))
            .child(div().text_xs().text_color(t.muted_foreground).child("·"))
            .child(
                div()
                    .text_xs()
                    .whitespace_nowrap()
                    .text_color(if stale { t.warning } else { t.muted_foreground })
                    .child(relative(age)),
            )
            .tooltip(move |w, cx| {
                Tooltip::new(format!("Last commit by {owner}: {full_time}")).build(w, cx)
            }),
    )
    .child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(ahead_behind(p, &data.base, cx))
            .children(location(p, cx)),
    )
    .children(pr_row(p, cx))
}

/// A compact card of the long-lived strip (base and pinned branches).
pub fn long_lived(
    p: &Placed,
    data: &BoardData,
    now: i64,
    selected: bool,
    focused: bool,
    cx: &App,
) -> Stateful<Div> {
    let t = cx.theme();
    let c = p.card;
    let is_base = c.name == data.base;
    frame(
        SharedString::from(format!("strip-{}", c.name)),
        selected,
        focused,
        cx,
    )
    .flex_shrink_0()
    .w(px(230.))
    .child(
        div()
            .flex()
            .items_start()
            .gap_1()
            .child(
                icon(if is_base {
                    Lucide::Locate
                } else {
                    Lucide::GitBranch
                })
                .size(px(13.))
                .text_color(if is_base {
                    t.primary
                } else {
                    t.muted_foreground
                }),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .flex_1()
                    .child(c.name.clone()),
            )
            .when(is_base, |d| {
                d.child(chip("base", t.primary, t.primary.opacity(0.12)))
            })
            .when(c.is_head, |d| {
                d.child(chip("✓ HEAD", t.success, t.success.opacity(0.14)))
            }),
    )
    .child(
        div()
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .text_color(t.muted_foreground)
            .child(avatar(&c.author, cx))
            .child(div().truncate().child(c.author.clone()))
            .child("·")
            .child(div().whitespace_nowrap().child(relative(now - c.time))),
    )
    .child(
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .when(!is_base, |d| d.children(ahead_behind(p, &data.base, cx)))
            .children(location(p, cx)),
    )
}
