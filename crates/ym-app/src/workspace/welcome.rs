//! Empty / placeholder states of the main area.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::*;

use super::util::{Lucide, icon};
use crate::actions::{AddRepository, Refresh};
use crate::settings::keymap;

fn centered() -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .p_8()
}

/// No repositories yet.
pub fn render(cx: &App) -> impl IntoElement {
    let t = cx.theme();
    let shortcut = keymap::kbd_for(&AddRepository, cx);
    centered()
        .child(
            div()
                .size(px(72.))
                .rounded(px(18.))
                .bg(t.primary.opacity(0.12))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Lucide::GitFork).size(px(34.)).text_color(t.primary)),
        )
        .child(
            div()
                .mt_2()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Welcome to Yardmaster"),
        )
        .child(
            div()
                .text_color(t.muted_foreground)
                .max_w(px(420.))
                .text_center()
                .child("Add a repository to see its commit graph, branches and submodules."),
        )
        .child(
            div().mt_3().child(
                Button::new("welcome-add")
                    .primary()
                    .icon(icon(Lucide::FolderPlus))
                    .label("Add Repository…")
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(AddRepository), cx)),
            ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .text_color(t.muted_foreground)
                .children(shortcut.map(|k| {
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(k)
                        .child("to add")
                        .child(div().mx_1().child("·"))
                }))
                .child(icon(Lucide::MousePointerClick).size(px(14.)))
                .child("or drop a folder anywhere on this window"),
        )
}

/// The active repository is still opening.
pub fn render_opening(cx: &App) -> impl IntoElement {
    let t = cx.theme();
    div()
        .size_full()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .children((0..14).map(|i| {
            let w = [0.62, 0.48, 0.71, 0.55, 0.4, 0.66][i % 6];
            div()
                .flex()
                .items_center()
                .gap_3()
                .h(px(20.))
                .child(Skeleton::new().size(px(12.)).rounded_full())
                .child(Skeleton::new().h(px(10.)).w(relative(w)))
                .child(div().flex_1())
                .child(Skeleton::new().h(px(10.)).w(px(90.)))
                .child(Skeleton::new().h(px(10.)).w(px(60.)))
        }))
        .text_color(t.muted_foreground)
}

/// The active repository could not be opened.
pub fn render_error(message: String, cx: &App) -> impl IntoElement {
    let t = cx.theme();
    centered()
        .child(icon(Lucide::FolderX).size(px(40.)).text_color(t.danger))
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child("This repository can’t be opened"),
        )
        .child(
            div()
                .max_w(px(520.))
                .text_center()
                .text_sm()
                .text_color(t.muted_foreground)
                .child(message),
        )
        .child(
            Button::new("retry-open")
                .small()
                .outline()
                .icon(icon(Lucide::RotateCw))
                .label("Retry")
                .on_click(|_, window, cx| window.dispatch_action(Box::new(Refresh), cx)),
        )
}
