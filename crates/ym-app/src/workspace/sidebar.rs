//! Left sidebar: repositories (Cmd/Ctrl+N order) with their submodule trees.

use std::path::{Path, PathBuf};

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ym_core::{RepoSnapshot, SubmoduleInfo, short_oid};

use super::util::{Lucide, dot, icon, spinner, time_ago};
use super::{DraggedRepo, TabState, Workspace};
use crate::actions::*;
use crate::repo_model::{FetchState, LoadState, RepoModel};
use crate::settings::keymap;

/// Branch label + tracking info for HEAD.
pub struct HeadInfo {
    pub label: String,
    pub detached: bool,
    pub ahead: u32,
    pub behind: u32,
    pub gone: bool,
    pub upstream: Option<String>,
}

pub fn head_info(s: &RepoSnapshot) -> HeadInfo {
    match &s.head {
        ym_core::HeadState::Branch { name, .. } => {
            let up = s
                .refs
                .iter()
                .find(|r| r.kind == ym_core::RefKind::LocalBranch && &r.name == name)
                .and_then(|r| r.upstream.clone());
            HeadInfo {
                label: name.clone(),
                detached: false,
                ahead: up.as_ref().map_or(0, |u| u.ahead),
                behind: up.as_ref().map_or(0, |u| u.behind),
                gone: up.as_ref().is_some_and(|u| u.gone),
                upstream: up.map(|u| u.name),
            }
        }
        ym_core::HeadState::Detached { target } => HeadInfo {
            label: short_oid(target, 7).to_string(),
            detached: true,
            ahead: 0,
            behind: 0,
            gone: false,
            upstream: None,
        },
        ym_core::HeadState::Unborn { name } => HeadInfo {
            label: name.clone(),
            detached: false,
            ahead: 0,
            behind: 0,
            gone: false,
            upstream: None,
        },
    }
}

/// "↑2 ↓1" chips.
pub fn ahead_behind(ahead: u32, behind: u32, cx: &App) -> Option<Div> {
    if ahead == 0 && behind == 0 {
        return None;
    }
    let t = cx.theme();
    Some(
        div()
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .when(ahead > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .text_color(t.success)
                        .child(icon(Lucide::ArrowUp).size(px(11.)))
                        .child(ahead.to_string()),
                )
            })
            .when(behind > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .text_color(t.warning)
                        .child(icon(Lucide::ArrowDown).size(px(11.)))
                        .child(behind.to_string()),
                )
            }),
    )
}

fn fetch_tooltip(m: &RepoModel) -> String {
    match &m.fetch {
        FetchState::Fetching(Some(p)) => match p.fraction {
            Some(f) => format!("Fetching {} — {} {:.0}%", p.remote, p.phase, f * 100.),
            None => format!("Fetching {} — {}", p.remote, p.phase),
        },
        FetchState::Fetching(None) => "Fetching…".into(),
        FetchState::Failed(msg) => format!("Fetch failed: {}", msg.trim()),
        FetchState::Idle => match m.last_fetched {
            Some(t) => format!("Fetched {}", time_ago(t)),
            None => "Not fetched yet".into(),
        },
    }
}

/// Fetch status indicator (spinner / error) for a repo row.
fn fetch_indicator(m: &RepoModel, cx: &App) -> Option<AnyElement> {
    let t = cx.theme();
    match &m.fetch {
        FetchState::Fetching(p) => {
            let frac = p.as_ref().and_then(|p| p.fraction);
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(spinner())
                    .children(frac.map(|f| format!("{:.0}%", f * 100.)))
                    .into_any_element(),
            )
        }
        FetchState::Failed(_) => Some(
            icon(Lucide::CloudAlert)
                .size(px(14.))
                .text_color(t.danger)
                .into_any_element(),
        ),
        FetchState::Idle => None,
    }
}

pub fn render(ws: &mut Workspace, _window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let t = cx.theme().clone();
    let width = ws.sidebar_width;
    let mut list = div()
        .id("sidebar-list")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px_2()
        .pb_2()
        .gap(px(2.));

    for ix in 0..ws.slots.len() {
        list = list.child(render_slot(ws, ix, cx));
    }

    let add_tip = keymap::with_shortcut("Add repository", &AddRepository, cx);
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(36.))
        .pl_4()
        .pr_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.muted_foreground)
                .child("REPOSITORIES"),
        )
        .child(
            div()
                .flex()
                .gap_1()
                .child(
                    Button::new("sidebar-fetch-all")
                        .ghost()
                        .xsmall()
                        .icon(icon(Lucide::CloudDownload))
                        .tooltip(keymap::with_shortcut(
                            "Fetch all repositories",
                            &FetchAll,
                            cx,
                        ))
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(FetchAll), cx)),
                )
                .child(
                    Button::new("sidebar-pull-all")
                        .ghost()
                        .xsmall()
                        .icon(icon(Lucide::ArrowDown))
                        .tooltip(keymap::with_shortcut(
                            "Pull all repositories (incl. submodules)",
                            &PullAll,
                            cx,
                        ))
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(PullAll), cx)),
                )
                .child(
                    Button::new("sidebar-add")
                        .ghost()
                        .xsmall()
                        .icon(icon(Lucide::Plus))
                        .tooltip(add_tip)
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(AddRepository), cx)),
                )
                .child(
                    Button::new("sidebar-hide")
                        .ghost()
                        .xsmall()
                        .icon(icon(Lucide::PanelLeftClose))
                        .tooltip(keymap::with_shortcut("Hide sidebar", &ToggleSidebar, cx))
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(ToggleSidebar), cx)),
                ),
        );

    let handle = div()
        .id("sidebar-resize")
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(-3.))
        .w(px(6.))
        .cursor_col_resize()
        .hover(|s| s.bg(t.drag_border.opacity(0.5)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.start_sidebar_resize(cx);
            }),
        );

    div()
        .relative()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(width))
        .h_full()
        .bg(t.sidebar)
        .border_r_1()
        .border_color(t.sidebar_border)
        .text_color(t.sidebar_foreground)
        .child(header)
        .child(list)
        .child(handle)
        .into_any_element()
}

fn render_slot(ws: &Workspace, ix: usize, cx: &mut Context<Workspace>) -> AnyElement {
    let t = cx.theme().clone();
    let slot = &ws.slots[ix];
    let path = slot.path.clone();
    let name = slot.display_name(cx);
    let is_active = ws.active == ix && ws.active_sub.is_none();
    let is_parent_of_active = ws.active == ix;
    let renaming = ws
        .rename
        .as_ref()
        .filter(|(p, _)| *p == path)
        .map(|(_, input)| input.clone());

    let model = slot.state.tab().map(|t| t.model.clone());
    let snapshot = model.as_ref().and_then(|m| m.read(cx).snapshot.clone());
    let submodules: Vec<SubmoduleInfo> = snapshot
        .as_ref()
        .map(|s| s.submodules.clone())
        .unwrap_or_default();
    let has_subs = !submodules.is_empty();
    let collapsed = slot.collapsed;

    // Leading icon.
    let lead: AnyElement = match &slot.state {
        TabState::Error(_) => icon(Lucide::FolderX)
            .size(px(16.))
            .text_color(t.danger)
            .into_any_element(),
        _ => icon(Lucide::FolderGit2)
            .size(px(16.))
            .text_color(if is_active {
                t.primary
            } else {
                t.muted_foreground
            })
            .into_any_element(),
    };

    // Second line: branch / state.
    let mut detail = div()
        .flex()
        .items_center()
        .gap_1p5()
        .text_xs()
        .text_color(t.muted_foreground)
        .min_w_0();
    let mut trailing: Option<AnyElement> = None;
    let mut tooltip_text = path.display().to_string();
    match &slot.state {
        TabState::Opening => {
            detail = detail.child(spinner()).child("Opening…");
        }
        TabState::Error(err) => {
            detail = detail.text_color(t.danger).child(
                div()
                    .truncate()
                    .child(err.lines().next().unwrap_or("").to_string()),
            );
            tooltip_text = format!("{tooltip_text}\n{err}");
        }
        TabState::Open(tab) => {
            let m = tab.model.read(cx);
            tooltip_text = format!("{tooltip_text}\n{}", fetch_tooltip(m));
            if let Some(line) = ws.default_branch_line(&m.root()) {
                tooltip_text = format!("{tooltip_text}\n{line}");
            }
            trailing = fetch_indicator(m, cx);
            match (&m.snapshot, &m.load) {
                (None, LoadState::Failed(err)) => {
                    detail = detail.text_color(t.danger).child(
                        div()
                            .truncate()
                            .child(err.lines().next().unwrap_or("").to_string()),
                    );
                }
                (None, _) => {
                    detail = detail.child(spinner()).child("Loading…");
                }
                (Some(s), load) => {
                    let h = head_info(s);
                    let dirty = s.status.as_ref().is_some_and(|st| !st.is_clean());
                    detail = detail
                        .child(
                            icon(if h.detached {
                                Lucide::GitCommitHorizontal
                            } else {
                                Lucide::GitBranch
                            })
                            .size(px(12.)),
                        )
                        .child(div().truncate().child(h.label))
                        .children(ahead_behind(h.ahead, h.behind, cx))
                        .when(dirty, |d| d.child(dot(t.warning)))
                        .when(*load == LoadState::Loading, |d| d.child(spinner()));
                    if dirty {
                        tooltip_text.push_str("\nUncommitted changes");
                    }
                }
            }
        }
    }

    let chevron = has_subs.then(|| {
        div()
            .id(SharedString::from(format!("repo-chevron-{ix}")))
            .flex()
            .items_center()
            .justify_center()
            .size(px(16.))
            .rounded(px(4.))
            .hover(|s| s.bg(t.sidebar_accent))
            .child(
                icon(if collapsed {
                    Lucide::ChevronRight
                } else {
                    Lucide::ChevronDown
                })
                .size(px(12.)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Some(s) = this.slots.get_mut(ix) {
                    s.collapsed = !s.collapsed;
                }
                cx.notify();
            }))
    });

    let index_hint = (ix < 9).then(|| {
        keymap::kbd_for(&SwitchToRepo { index: ix }, cx)
            .map(|k| k.outline().into_any_element())
            .unwrap_or_else(|| div().into_any_element())
    });

    let name_el: AnyElement = match renaming {
        Some(input) => div()
            .flex_1()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Input::new(&input).xsmall())
            .into_any_element(),
        None => div()
            .flex_1()
            .min_w_0()
            .truncate()
            .font_weight(if is_active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .child(name.clone())
            .into_any_element(),
    };

    let row_path = path.clone();
    let tooltip_text: SharedString = tooltip_text.into();
    let drag_name = name.clone();
    let row = div()
        .id(SharedString::from(format!("repo-row-{ix}")))
        .group("repo-row")
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1p5()
        .rounded(t.radius)
        .cursor_pointer()
        .when(is_active, |d| {
            d.bg(t.sidebar_accent)
                .text_color(t.sidebar_accent_foreground)
        })
        .when(!is_active, |d| {
            d.hover(|s| s.bg(t.sidebar_accent.opacity(0.6)))
        })
        .child(lead)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(1.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(name_el)
                        .children(trailing)
                        .child(
                            div()
                                .invisible()
                                .group_hover("repo-row", |s| s.visible())
                                .children(index_hint),
                        ),
                )
                .child(detail),
        )
        .children(chevron)
        .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
            if e.click_count() >= 2 {
                this.start_rename(ix, window, cx);
            } else {
                this.switch_to(ix, window, cx);
            }
        }))
        .on_drag(
            DraggedRepo {
                index: ix,
                name: drag_name,
            },
            |d, _, _, cx| cx.new(|_| d.clone()),
        )
        .drag_over::<DraggedRepo>(move |s, _, _, cx| {
            s.border_t_2().border_color(cx.theme().drag_border)
        })
        .on_drop(cx.listener(move |this, d: &DraggedRepo, _, cx| {
            this.move_repository(d.index, ix, cx);
        }));

    let entity = cx.entity().downgrade();
    let len = ws.slots.len();
    let row = row.context_menu(move |menu, _, _| {
        let e = entity.clone();
        let item =
            |label: &str,
             ic: Lucide,
             f: fn(&mut Workspace, usize, &mut Window, &mut Context<Workspace>)| {
                let e = e.clone();
                PopupMenuItem::new(label.to_string())
                    .icon(icon(ic))
                    .on_click(move |_, window, cx| {
                        e.update(cx, |this, cx| f(this, ix, window, cx)).ok();
                    })
            };
        menu.item(item("Open", Lucide::FolderOpen, |this, ix, w, cx| {
            this.switch_to(ix, w, cx)
        }))
        .item(item("Fetch", Lucide::CloudDownload, |this, ix, _, cx| {
            if let Some(tab) = this.slots.get(ix).and_then(|s| s.state.tab()) {
                tab.model.update(cx, |m, cx| m.fetch(cx));
            }
        }))
        .item(item("Refresh", Lucide::RefreshCw, |this, ix, w, cx| {
            this.refresh_slot(ix, w, cx)
        }))
        .item(item("Pull", Lucide::ArrowDown, |this, ix, w, cx| {
            if let Some(tab) = this.slots.get(ix).and_then(|s| s.state.tab()) {
                let ctx =
                    crate::git_actions::GitCtx::new(tab.model.clone(), Some(tab.view.downgrade()));
                crate::git_actions::pull_current(&ctx, w, cx);
            }
        }))
        .item(item(
            "Pull incl. Submodules",
            Lucide::Package,
            |this, ix, w, cx| {
                if let Some(tab) = this.slots.get(ix).and_then(|s| s.state.tab()) {
                    let ctx = crate::git_actions::GitCtx::new(
                        tab.model.clone(),
                        Some(tab.view.downgrade()),
                    );
                    crate::git_actions::multi::pull_with_submodules(&ctx, w, cx);
                }
            },
        ))
        .item(item("Push…", Lucide::ArrowUp, |this, ix, w, cx| {
            if let Some(tab) = this.slots.get(ix).and_then(|s| s.state.tab()) {
                let ctx =
                    crate::git_actions::GitCtx::new(tab.model.clone(), Some(tab.view.downgrade()));
                crate::git_actions::push_current(&ctx, w, cx);
            }
        }))
        .separator()
        .item(item(
            "Check Out Default Branches…",
            Lucide::GitBranch,
            |this, ix, w, cx| {
                if let Some(tab) = this.slots.get(ix).and_then(|s| s.state.tab()) {
                    let ctx = crate::git_actions::GitCtx::new(
                        tab.model.clone(),
                        Some(tab.view.downgrade()),
                    );
                    crate::git_actions::multi::checkout_defaults(&ctx, false, w, cx);
                }
            },
        ))
        .item(item(
            "Check Out Default Branches in All Repositories…",
            Lucide::GitBranch,
            |this, ix, w, cx| {
                if let Some(tab) = this.slots.get(ix).and_then(|s| s.state.tab()) {
                    let ctx = crate::git_actions::GitCtx::new(
                        tab.model.clone(),
                        Some(tab.view.downgrade()),
                    );
                    crate::git_actions::multi::checkout_defaults(&ctx, true, w, cx);
                }
            },
        ))
        .item(item(
            "Set Default Branch…",
            Lucide::GitFork,
            |this, ix, w, cx| {
                if let Some(slot) = this.slots.get(ix) {
                    let path = slot
                        .state
                        .tab()
                        .map(|t| t.model.read(cx).root())
                        .unwrap_or_else(|| slot.path.clone());
                    let name = slot.display_name(cx).to_string();
                    crate::git_actions::multi::set_default_branch_dialog(path, name, w, cx);
                }
            },
        ))
        .item(item("Branch Order…", Lucide::Pin, |this, ix, w, cx| {
            if let Some(slot) = this.slots.get(ix) {
                let path = slot
                    .state
                    .tab()
                    .map(|t| t.model.read(cx).root())
                    .unwrap_or_else(|| slot.path.clone());
                let name = slot.display_name(cx).to_string();
                crate::graph_view::pins::pinned_branches_dialog(path, name, w, cx);
            }
        }))
        .separator()
        .item(item("Rename…", Lucide::Pencil, |this, ix, w, cx| {
            this.start_rename(ix, w, cx)
        }))
        .item(
            item("Move Up", Lucide::ArrowUp, |this, ix, _, cx| {
                this.move_repository(ix, ix.saturating_sub(1), cx)
            })
            .disabled(ix == 0),
        )
        .item(
            item("Move Down", Lucide::ArrowDown, |this, ix, _, cx| {
                this.move_repository(ix, ix + 1, cx)
            })
            .disabled(ix + 1 >= len),
        )
        .item(item("Copy Path", Lucide::Copy, |this, ix, _, cx| {
            if let Some(s) = this.slots.get(ix) {
                cx.write_to_clipboard(ClipboardItem::new_string(s.path.display().to_string()));
            }
        }))
        .separator()
        .item(
            item("Remove from List", Lucide::Trash, |this, ix, _, cx| {
                this.remove_repository(ix, cx)
            })
            .danger(),
        )
    });

    let mut col = div().flex().flex_col().child(row);
    if has_subs && !collapsed {
        col = col.child(render_sub_list(
            ws,
            ix,
            &row_path,
            &submodules,
            1,
            is_parent_of_active,
            cx,
        ));
    }
    col.into_any_element()
}

fn render_sub_list(
    ws: &Workspace,
    slot_ix: usize,
    parent_path: &Path,
    items: &[SubmoduleInfo],
    depth: usize,
    parent_active: bool,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let mut col = div().flex().flex_col();
    for sub in items {
        col = col.child(render_sub(
            ws,
            slot_ix,
            parent_path,
            sub,
            depth,
            parent_active,
            cx,
        ));
    }
    col.into_any_element()
}

fn render_sub(
    ws: &Workspace,
    slot_ix: usize,
    _parent_path: &Path,
    sub: &SubmoduleInfo,
    depth: usize,
    parent_active: bool,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = cx.theme().clone();
    let abs: PathBuf = sub.abs_path.clone();
    let is_active = parent_active && ws.active_sub.as_ref() == Some(&abs);
    let expanded = ws.expanded_subs.contains(&abs);
    let child_state = ws.children.get(&abs);

    // Prefer the live snapshot of an opened submodule for its own state.
    let live = child_state
        .and_then(|s| s.tab())
        .and_then(|t| t.model.read(cx).snapshot.clone());
    let nested: Option<Vec<SubmoduleInfo>> = match &live {
        Some(s) => Some(s.submodules.clone()),
        None => ws.sub_trees.get(&abs).map(|t| t.items.clone()),
    };
    let nested_loading = live.is_none() && ws.sub_trees.get(&abs).is_some_and(|t| t.loading);

    let mut status = div()
        .flex()
        .items_center()
        .gap_1p5()
        .text_xs()
        .text_color(t.muted_foreground);
    let mut tip = format!("{}\n{}", sub.path, abs.display());
    if !sub.initialized {
        status = status.child(div().italic().child("not initialised"));
        tip.push_str("\nNot initialised — run `git submodule update --init`");
    } else {
        let label = match (&sub.branch, &sub.checked_out) {
            (Some(b), _) => b.clone(),
            (None, Some(id)) => short_oid(id, 7).to_string(),
            _ => "—".into(),
        };
        let mono = sub.branch.is_none();
        status = status.child(
            div()
                .truncate()
                .when(mono, |d| d.font_family(t.mono_font_family.clone()))
                .child(label),
        );
        if sub.out_of_sync {
            status = status.child(
                icon(Lucide::TriangleAlert)
                    .size(px(12.))
                    .text_color(t.warning),
            );
            tip.push_str(&format!(
                "\nOut of sync: checked out {}, parent records {}",
                sub.checked_out.as_deref().map_or("—", |s| short_oid(s, 7)),
                sub.recorded.as_deref().map_or("—", |s| short_oid(s, 7)),
            ));
        }
        if sub.dirty {
            status = status.child(dot(t.warning));
            tip.push_str("\nUncommitted changes");
        }
        if let Some(line) = ws.default_branch_line(&abs) {
            tip.push_str(&format!("\n{line}"));
        }
    }
    if let Some(TabState::Open(tab)) = child_state {
        let m = tab.model.read(cx);
        if m.is_loading() || m.is_fetching() {
            status = status.child(spinner());
        }
    }
    if let Some(TabState::Error(err)) = child_state {
        status = status.child(icon(Lucide::CircleAlert).size(px(12.)).text_color(t.danger));
        tip.push_str(&format!("\n{err}"));
    }

    let can_expand = sub.initialized && nested.as_ref().is_none_or(|n| !n.is_empty());
    let chevron_path = abs.clone();
    let chevron = div()
        .id(SharedString::from(format!("sub-chevron-{}", abs.display())))
        .flex()
        .items_center()
        .justify_center()
        .size(px(14.))
        .flex_shrink_0()
        .rounded(px(3.))
        .when(can_expand, |d| {
            d.hover(|s| s.bg(t.sidebar_accent))
                .child(
                    icon(if expanded {
                        Lucide::ChevronDown
                    } else {
                        Lucide::ChevronRight
                    })
                    .size(px(11.))
                    .text_color(t.muted_foreground),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_sub_expanded(chevron_path.clone(), cx);
                }))
        });

    let open_path = abs.clone();
    let initialized = sub.initialized;
    let tip: SharedString = tip.into();
    let row = div()
        .id(SharedString::from(format!("sub-row-{}", abs.display())))
        .flex()
        .items_center()
        .gap_1p5()
        .pl(px(8. + depth as f32 * 14.))
        .pr_2()
        .py_1()
        .rounded(t.radius)
        .when(!initialized, |d| d.opacity(0.55))
        .when(initialized, |d| d.cursor_pointer())
        .when(is_active, |d| {
            d.bg(t.sidebar_accent)
                .text_color(t.sidebar_accent_foreground)
        })
        .when(!is_active && initialized, |d| {
            d.hover(|s| s.bg(t.sidebar_accent.opacity(0.6)))
        })
        .child(chevron)
        .child(
            icon(Lucide::Package)
                .size(px(13.))
                .text_color(if is_active {
                    t.primary
                } else {
                    t.muted_foreground
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().truncate().text_sm().child(sub.path.clone()))
                .child(status),
        )
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, window, cx| {
            if initialized {
                this.open_submodule(slot_ix, open_path.clone(), window, cx);
            }
        }));
    let (menu_path, menu_label) = (abs.clone(), sub.path.clone());
    let row = row.context_menu(move |menu, _, _| {
        let (p, l) = (menu_path.clone(), menu_label.clone());
        let (p2, l2) = (menu_path.clone(), menu_label.clone());
        menu.item(
            PopupMenuItem::new("Set Default Branch…")
                .icon(icon(Lucide::GitFork))
                .disabled(!initialized)
                .on_click(move |_, window, cx| {
                    crate::git_actions::multi::set_default_branch_dialog(
                        p.clone(),
                        l.clone(),
                        window,
                        cx,
                    )
                }),
        )
        .item(
            PopupMenuItem::new("Branch Order…")
                .icon(icon(Lucide::Pin))
                .disabled(!initialized)
                .on_click(move |_, window, cx| {
                    crate::graph_view::pins::pinned_branches_dialog(
                        p2.clone(),
                        l2.clone(),
                        window,
                        cx,
                    )
                }),
        )
    });

    let mut col = div().flex().flex_col().child(row);
    if expanded && can_expand {
        if nested_loading && nested.as_ref().is_none_or(|n| n.is_empty()) {
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl(px(8. + (depth + 1) as f32 * 14. + 20.))
                    .py_1()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(spinner())
                    .child("Loading submodules…"),
            );
        } else if let Some(nested) = nested.filter(|n| !n.is_empty()) {
            col = col.child(render_sub_list(
                ws,
                slot_ix,
                &abs,
                &nested,
                depth + 1,
                parent_active,
                cx,
            ));
        }
    }
    col.into_any_element()
}

impl Workspace {
    pub(crate) fn refresh_slot(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.slots.get_mut(ix) else {
            return;
        };
        match &slot.state {
            TabState::Open(tab) => tab.model.update(cx, |m, cx| m.refresh(cx)),
            TabState::Error(_) => {
                slot.state = TabState::Opening;
                let path = slot.path.clone();
                self.open_slot(path, window, cx);
            }
            TabState::Opening => {}
        }
        cx.notify();
    }
}
