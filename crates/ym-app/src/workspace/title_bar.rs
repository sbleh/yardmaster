//! Contents of the custom title bar: sidebar toggle, the active repository
//! (+ submodule) and branch as a clickable "breadcrumb" that opens the command
//! palette, and a settings button.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::*;

use super::sidebar::head_info;
use super::util::{Lucide, icon};
use super::{Page, Workspace};
use crate::actions::*;
use crate::settings::keymap;

pub fn render(ws: &mut Workspace, _window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let t = cx.theme().clone();

    let mut crumb = div()
        .id("title-crumb")
        .flex()
        .items_center()
        .gap_1p5()
        .px_3()
        .h(px(24.))
        .min_w(px(260.))
        .max_w(px(560.))
        .rounded(t.radius)
        .border_1()
        .border_color(t.border)
        .bg(t.background.opacity(0.6))
        .text_sm()
        .text_color(t.muted_foreground)
        .cursor_pointer()
        .hover(|s| s.bg(t.secondary_hover))
        .on_click(|_, w, cx| w.dispatch_action(Box::new(OpenCommandPalette), cx));

    if ws.page == Page::Settings {
        crumb = crumb
            .child(icon(Lucide::Settings).size(px(13.)))
            .child(div().text_color(t.foreground).child("Settings"));
    } else if let Some(slot) = ws.slots.get(ws.active) {
        crumb = crumb.child(icon(Lucide::FolderGit2).size(px(13.))).child(
            div()
                .text_color(t.foreground)
                .font_weight(FontWeight::MEDIUM)
                .truncate()
                .child(slot.display_name(cx)),
        );
        if let Some(sub) = &ws.active_sub {
            let rel = sub
                .strip_prefix(&slot.path)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| sub.display().to_string());
            crumb = crumb
                .child(icon(Lucide::ChevronRight).size(px(12.)))
                .child(icon(Lucide::Package).size(px(13.)))
                .child(div().text_color(t.foreground).truncate().child(rel));
        }
        if let Some(snapshot) = ws.active_model().and_then(|m| m.read(cx).snapshot.clone()) {
            let h = head_info(&snapshot);
            crumb = crumb
                .child(div().mx_1().w(px(1.)).h(px(12.)).bg(t.border))
                .child(
                    icon(if h.detached {
                        Lucide::GitCommitHorizontal
                    } else {
                        Lucide::GitBranch
                    })
                    .size(px(13.)),
                )
                .child(div().truncate().child(h.label));
        }
    } else {
        crumb = crumb.child("Yardmaster");
    }
    crumb = crumb
        .child(div().flex_1())
        .children(keymap::kbd_for(&OpenCommandPalette, cx).map(|k| k.outline().into_any_element()));

    // Flush left: the title bar itself keeps room for the macOS traffic
    // lights (and drops it in full screen, see `Workspace::render`).
    let left = div().flex().items_center().child(
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(img(logo()).size(px(16.)).flex_shrink_0())
            .child("Yardmaster"),
    );

    let right = div().flex().items_center().gap_1().pr_2().child(
        Button::new("title-settings")
            .ghost()
            .xsmall()
            .icon(icon(Lucide::Settings))
            .tooltip(keymap::with_shortcut("Settings", &OpenSettings, cx))
            .on_click(|_, w, cx| w.dispatch_action(Box::new(OpenSettings), cx)),
    );

    div()
        .flex()
        .items_center()
        .justify_between()
        .w_full()
        .h_full()
        .child(div().flex_1().child(left))
        .child(crumb)
        .child(div().flex_1().flex().justify_end().child(right))
        .into_any_element()
}

/// The app icon, embedded (256 px, for sharp HiDPI rendering in the title bar and on the welcome page).
pub(super) fn logo() -> std::sync::Arc<Image> {
    static LOGO: std::sync::OnceLock<std::sync::Arc<Image>> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| {
        std::sync::Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../assets/icon/logo-256.png").to_vec(),
        ))
    })
    .clone()
}
