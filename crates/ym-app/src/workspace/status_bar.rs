//! Bottom status bar: branch + tracking, in-progress operation, running
//! action / last error, fetch status, loaded commit count.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, kbd::Kbd};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ym_core::RepoOperation;

use super::Workspace;
use super::sidebar::{ahead_behind, head_info};
use super::util::{Lucide, icon, spinner, time_ago};
use crate::actions::*;
use crate::repo_model::{ActionState, FetchState, LoadState};
use crate::settings::keymap;

fn item() -> Div {
    div().flex().items_center().gap_1().h_full().px_2()
}

fn op_label(op: RepoOperation) -> (&'static str, &'static str, &'static str) {
    match op {
        RepoOperation::Merge => ("MERGING", "git merge --continue", "git merge --abort"),
        RepoOperation::Rebase => ("REBASING", "git rebase --continue", "git rebase --abort"),
        RepoOperation::CherryPick => (
            "CHERRY-PICKING",
            "git cherry-pick --continue",
            "git cherry-pick --abort",
        ),
        RepoOperation::Revert => ("REVERTING", "git revert --continue", "git revert --abort"),
        RepoOperation::Bisect => ("BISECTING", "git bisect good|bad", "git bisect reset"),
    }
}

pub fn render(ws: &mut Workspace, _window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let t = cx.theme().clone();
    let mut left = div()
        .flex()
        .items_center()
        .h_full()
        .min_w_0()
        .overflow_hidden();
    let mut right = div().flex().items_center().h_full().flex_shrink_0();

    if let Some(model) = ws.active_model() {
        let m = model.read(cx);
        if let Some(s) = &m.snapshot {
            let h = head_info(s);
            let upstream_tip: SharedString = match (&h.upstream, h.gone) {
                (Some(u), true) => format!("Upstream {u} is gone").into(),
                (Some(u), false) => {
                    format!("Tracking {u}: {} ahead, {} behind", h.ahead, h.behind).into()
                }
                (None, _) if h.detached => "Detached HEAD".into(),
                (None, _) => "No upstream configured".into(),
            };
            left = left.child(
                item()
                    .id("status-branch")
                    .child(
                        icon(if h.detached {
                            Lucide::GitCommitHorizontal
                        } else {
                            Lucide::GitBranch
                        })
                        .size(px(12.)),
                    )
                    .child(div().text_color(t.foreground).child(h.label.clone()))
                    .children(ahead_behind(h.ahead, h.behind, cx))
                    .when(h.gone, |d| {
                        d.child(icon(Lucide::Unlink).size(px(11.)).text_color(t.warning))
                    })
                    .tooltip(move |w, cx| Tooltip::new(upstream_tip.clone()).build(w, cx)),
            );
            if let Some(st) = &s.status
                && !st.is_clean()
            {
                let tip: SharedString = format!(
                    "{} staged, {} unstaged, {} untracked, {} conflicted",
                    st.staged, st.unstaged, st.untracked, st.conflicted
                )
                .into();
                left = left.child(
                    item()
                        .id("status-dirty")
                        .text_color(if st.conflicted > 0 {
                            t.danger
                        } else {
                            t.warning
                        })
                        .child(icon(Lucide::FilePen).size(px(12.)))
                        .child(format!("{} changed", st.changed_paths()))
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                );
            }
            if let Some(op) = s.operation {
                let (label, cont, abort) = op_label(op);
                let mut el = item().child(
                    div()
                        .px_1p5()
                        .rounded(px(3.))
                        .bg(t.warning)
                        .text_color(t.warning_foreground)
                        .font_weight(FontWeight::BOLD)
                        .text_xs()
                        .child(label),
                );
                let conflicted = s.status.as_ref().map_or(0, |st| st.conflicted);
                match (op, ws.git_ctx(cx)) {
                    (RepoOperation::Merge, Some(ctx)) => {
                        if conflicted > 0 {
                            el = el.child(div().text_color(t.danger).child(format!(
                                "{conflicted} conflict{}",
                                if conflicted == 1 { "" } else { "s" }
                            )));
                        }
                        let c2 = ctx.clone();
                        el = el
                            .child(
                                Button::new("status-merge-continue")
                                    .label("Continue merge")
                                    .xsmall()
                                    .ghost()
                                    .tooltip(if conflicted > 0 {
                                        "Resolve and stage the conflicted files first"
                                    } else {
                                        "Commit the merge"
                                    })
                                    .on_click(move |_, w, cx| {
                                        crate::git_actions::merge_continue(&ctx, w, cx)
                                    }),
                            )
                            .child(
                                Button::new("status-merge-abort")
                                    .label("Abort merge")
                                    .xsmall()
                                    .ghost()
                                    .on_click(move |_, w, cx| {
                                        crate::git_actions::merge_abort(&c2, w, cx)
                                    }),
                            );
                    }
                    _ => {
                        el = el.child(
                            div()
                                .text_color(t.muted_foreground)
                                .child(format!("resolve conflicts, then `{cont}` — or `{abort}`")),
                        );
                    }
                }
                left = left.child(el);
            }
        }
        match &m.action {
            ActionState::Running { title } => {
                left = left.child(item().child(spinner()).child(format!("{title}…")));
            }
            ActionState::Failed { title, message } => {
                let tip: SharedString = message.clone().into();
                left = left.child(
                    item()
                        .id("status-error")
                        .text_color(t.danger)
                        .child(icon(Lucide::CircleAlert).size(px(12.)))
                        .child(div().truncate().child(format!(
                            "{title} failed: {}",
                            message.lines().next().unwrap_or("")
                        )))
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                );
            }
            ActionState::Idle => {}
        }

        // Right side: loading / commit count / fetch.
        match &m.load {
            LoadState::Loading => {
                right = right.child(item().child(spinner()).child("Loading…"));
            }
            LoadState::Failed(err) => {
                let tip: SharedString = err.clone().into();
                right = right.child(
                    item()
                        .id("status-load-error")
                        .text_color(t.danger)
                        .child(icon(Lucide::CircleAlert).size(px(12.)))
                        .child("Load failed")
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                );
            }
            _ => {}
        }
        if let Some(s) = &m.snapshot {
            let more = s.more_available;
            let count = s.commits.len();
            let tip = keymap::with_shortcut("Load more commits", &LoadMoreCommits, cx);
            right = right.child(
                item()
                    .id("status-commits")
                    .child(icon(Lucide::GitCommitVertical).size(px(12.)))
                    .child(format!("{count}{} commits", if more { "+" } else { "" }))
                    .when(more, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.text_color(t.foreground))
                            .on_click(|_, w, cx| w.dispatch_action(Box::new(LoadMoreCommits), cx))
                            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    }),
            );
        }
        let fetch_el = match &m.fetch {
            FetchState::Fetching(p) => {
                let text = match p {
                    Some(p) => match p.fraction {
                        Some(f) => format!("{} {}: {:.0}%", p.remote, p.phase, f * 100.),
                        None => format!("{} {}", p.remote, p.phase),
                    },
                    None => "Fetching…".into(),
                };
                item().child(spinner()).child(text).into_any_element()
            }
            FetchState::Failed(msg) => {
                let tip: SharedString = msg.clone().into();
                item()
                    .id("status-fetch-failed")
                    .text_color(t.danger)
                    .child(icon(Lucide::CloudAlert).size(px(12.)))
                    .child("Fetch failed")
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .into_any_element()
            }
            FetchState::Idle => {
                let label = match m.last_fetched {
                    Some(at) => format!("Fetched {}", time_ago(at)),
                    None => "Not fetched".into(),
                };
                item()
                    .child(icon(Lucide::Cloud).size(px(12.)))
                    .child(label)
                    .into_any_element()
            }
        };
        right = right.child(fetch_el);
    }

    right = right.child(
        item()
            .id("status-palette")
            .cursor_pointer()
            .hover(|s| s.text_color(t.foreground))
            .on_click(|_, w, cx| w.dispatch_action(Box::new(OpenCommandPalette), cx))
            .child(icon(Lucide::Command).size(px(12.)))
            .children(keymap::kbd_for(&OpenCommandPalette, cx).map(|k: Kbd| k.appearance(false))),
    );

    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(24.))
        .flex_shrink_0()
        .px_1()
        .bg(t.status_bar)
        .border_t_1()
        .border_color(t.status_bar_border)
        .text_xs()
        .text_color(t.muted_foreground)
        .child(left)
        .child(right)
        .into_any_element()
}
