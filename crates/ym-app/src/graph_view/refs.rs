//! Reference "pills" (branches, remotes, tags, stashes, submodule updates)
//! and the small vector glyphs used in them.
//!
//! Glyphs are painted with paths instead of SVG assets so the view does not
//! depend on which icon set the app registers.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::rows::RefBadge;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Branch,
    Tag,
    Stash,
    Submodule,
    Check,
}

/// A 12×12 vector glyph in `color`.
pub fn glyph(kind: Glyph, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let o = b.origin;
            let p = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
            let stroke = |w: f32| PathBuilder::stroke(px(w));
            match kind {
                Glyph::Branch => {
                    let mut s = stroke(1.4);
                    s.move_to(p(3.5, 1.5));
                    s.line_to(p(3.5, 10.5));
                    s.move_to(p(9., 4.5));
                    s.cubic_bezier_to(p(3.5, 9.), p(9., 7.5), p(3.5, 7.5));
                    if let Ok(path) = s.build() {
                        window.paint_path(path, color);
                    }
                    dot(window, p(9., 3.), 1.9, color);
                    dot(window, p(3.5, 10.), 1.9, color);
                }
                Glyph::Tag => {
                    let mut s = stroke(1.3);
                    s.add_polygon(
                        &[
                            p(1.5, 1.5),
                            p(6.5, 1.5),
                            p(11., 6.),
                            p(6., 11.),
                            p(1.5, 6.5),
                        ],
                        true,
                    );
                    if let Ok(path) = s.build() {
                        window.paint_path(path, color);
                    }
                    dot(window, p(4.3, 4.3), 1.1, color);
                }
                Glyph::Stash => {
                    let mut s = stroke(1.3);
                    s.add_polygon(&[p(1.5, 2.), p(10.5, 2.), p(10.5, 4.5), p(1.5, 4.5)], true);
                    s.add_polygon(
                        &[p(2.5, 4.5), p(2.5, 10.5), p(9.5, 10.5), p(9.5, 4.5)],
                        false,
                    );
                    s.move_to(p(4.5, 7.));
                    s.line_to(p(7.5, 7.));
                    if let Ok(path) = s.build() {
                        window.paint_path(path, color);
                    }
                }
                Glyph::Submodule => {
                    let mut s = stroke(1.3);
                    s.add_polygon(
                        &[
                            p(6., 1.),
                            p(11., 3.5),
                            p(11., 8.5),
                            p(6., 11.),
                            p(1., 8.5),
                            p(1., 3.5),
                        ],
                        true,
                    );
                    s.move_to(p(1., 3.5));
                    s.line_to(p(6., 6.));
                    s.line_to(p(11., 3.5));
                    s.move_to(p(6., 6.));
                    s.line_to(p(6., 11.));
                    if let Ok(path) = s.build() {
                        window.paint_path(path, color);
                    }
                }
                Glyph::Check => {
                    let mut s = stroke(1.6);
                    s.move_to(p(2., 6.5));
                    s.line_to(p(5., 9.5));
                    s.line_to(p(10.5, 3.));
                    if let Ok(path) = s.build() {
                        window.paint_path(path, color);
                    }
                }
            }
        },
    )
    .size(px(12.))
    .flex_none()
}

fn dot(window: &mut Window, c: Point<Pixels>, r: f32, color: Hsla) {
    window.paint_quad(quad(
        Bounds::new(
            point(c.x - px(r), c.y - px(r)),
            size(px(2. * r), px(2. * r)),
        ),
        px(r),
        color,
        px(0.),
        color,
        BorderStyle::Solid,
    ));
}

/// The base of every pill.
fn pill(color: Hsla, strong: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let bg = if strong {
        color.opacity(0.32)
    } else {
        color.opacity(0.14)
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(18.))
        .gap(px(4.))
        .px(px(5.))
        .rounded(px(5.))
        .border_1()
        .border_color(color.opacity(if strong { 0.95 } else { 0.5 }))
        .bg(bg)
        .text_size(px(11.5))
        .line_height(px(16.))
        .text_color(theme.foreground)
        .overflow_hidden()
        .whitespace_nowrap()
}

/// Visual for one badge. `color` is the row's lane colour.
pub fn badge(badge: &RefBadge, color: Hsla, cx: &App) -> Div {
    let theme = cx.theme();
    match badge {
        RefBadge::Local {
            name,
            is_head,
            remotes,
        } => {
            let mut el = pill(color, *is_head, cx)
                .child(glyph(
                    if *is_head {
                        Glyph::Check
                    } else {
                        Glyph::Branch
                    },
                    if *is_head { theme.foreground } else { color },
                ))
                .child(
                    div()
                        .when(*is_head, |d| d.font_weight(FontWeight::BOLD))
                        .child(name.clone()),
                );
            for r in remotes {
                el = el
                    .child(div().w(px(1.)).h(px(11.)).bg(color.opacity(0.6)))
                    .child(
                        div()
                            .italic()
                            .text_color(theme.muted_foreground)
                            .child(r.clone()),
                    );
            }
            el
        }
        RefBadge::Remote { name, .. } => pill(color, false, cx)
            .child(glyph(Glyph::Branch, color))
            .child(
                div()
                    .italic()
                    .text_color(theme.foreground.opacity(0.85))
                    .child(name.clone()),
            ),
        RefBadge::Tag { name, .. } => pill(color, false, cx)
            .rounded(px(9.))
            .child(glyph(Glyph::Tag, color))
            .child(name.clone()),
        RefBadge::Stash { selector, .. } => pill(color, false, cx)
            .child(glyph(Glyph::Stash, color))
            .child(selector.clone()),
    }
}

/// Badge for a commit that moves a submodule pointer.
pub fn submodule_badge(path: &SharedString, cx: &App) -> Div {
    let theme = cx.theme();
    let color = theme.info;
    pill(color, false, cx)
        .border_dashed()
        .child(glyph(Glyph::Submodule, color))
        .child(path.clone())
}

/// Tooltip text for a badge.
pub fn badge_tooltip(badge: &RefBadge) -> String {
    match badge {
        RefBadge::Local {
            name,
            is_head,
            remotes,
        } => {
            let mut s = format!("Branch {name}");
            if *is_head {
                s.push_str(" (checked out)");
            }
            if !remotes.is_empty() {
                let r: Vec<String> = remotes.iter().map(|r| format!("{r}/{name}")).collect();
                s.push_str(&format!("\nSame commit as {}", r.join(", ")));
            }
            s
        }
        RefBadge::Remote { name, .. } => format!("Remote branch {name}"),
        RefBadge::Tag { name, annotated } => format!(
            "{} tag {name}",
            if *annotated {
                "Annotated"
            } else {
                "Lightweight"
            }
        ),
        RefBadge::Stash { selector, .. } => format!("Stash {selector}"),
    }
}
