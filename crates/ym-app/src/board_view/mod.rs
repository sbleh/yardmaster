//! Branch board: the simplified "where does every branch stand" view, an
//! alternative to the commit graph (toggled in the toolbar).
//!
//! Built for working through AI agents: the commits themselves matter less
//! than the state of each branch. Long-lived branches (the base and the
//! pinned ones) sit in a strip on top; every other branch is a card in one
//! of four columns (Active, In review, Stale, Merged) showing its owner,
//! age, how far it is ahead of / behind the base, whether the local copy is
//! in sync, and its pull request with checks and review state (through the
//! GitHub CLI). Actions are deliberately few: check out, open the PR, show
//! in the graph. Fetching stays in the toolbar.

pub mod card;
pub mod classify;

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::Disableable as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ym_git::board::BoardData;
use ym_git::github::{PrError, PullRequest};

use crate::actions::*;
use crate::git_actions::{self as ga, After, GitCtx};
use crate::repo_model::{FetchState, RepoEvent, RepoModel};
use crate::settings::{Settings, keymap};
use crate::workspace::util::{Lucide, icon, spinner};
use classify::{Column, Filters, Layout, Me, Placed};

/// Reload pull requests at most this often while the board is in use.
const PR_REFRESH: Duration = Duration::from_secs(180);

pub enum BoardEvent {
    /// Switch to the graph and select this ref (`dev` or `origin/x`).
    ShowInGraph(String),
}

impl EventEmitter<BoardEvent> for BoardView {}

pub enum PrStatus {
    /// Not loaded (yet), or turned off.
    Idle,
    Loading,
    Ready {
        prs: Arc<Vec<PullRequest>>,
        at: Instant,
    },
    Failed {
        error: PrError,
        at: Instant,
    },
}

pub struct BoardView {
    model: Entity<RepoModel>,
    focus: FocusHandle,
    data: Option<Arc<BoardData>>,
    loading: bool,
    /// Refs changed since the last load.
    dirty: bool,
    error: Option<String>,
    prs: PrStatus,
    /// PRs of the previous successful load, shown while reloading.
    last_prs: Arc<Vec<PullRequest>>,
    me: Me,
    /// Selected branch (card) name.
    selected: Option<String>,
    scroll: Vec<ScrollHandle>,
    strip_scroll: ScrollHandle,
    /// Last time the board was drawn: periodic PR reloads only while in use.
    rendered_at: Option<Instant>,
    was_fetching: bool,
    _subs: Vec<Subscription>,
    _timer: Task<()>,
}

impl BoardView {
    pub fn new(model: Entity<RepoModel>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subs = vec![
            cx.subscribe(&model, |this, model, e: &RepoEvent, cx| match e {
                RepoEvent::SnapshotChanged => {
                    this.dirty = true;
                    cx.notify();
                }
                RepoEvent::FetchStateChanged => {
                    let fetching = matches!(model.read(cx).fetch, FetchState::Fetching(_));
                    if this.was_fetching && !fetching {
                        // New remote state: new PRs / checks too.
                        this.load_prs(cx);
                    }
                    this.was_fetching = fetching;
                    cx.notify();
                }
                _ => {}
            }),
            cx.observe_global::<Settings>(|this, cx| {
                // Default-branch overrides, pinned lists or board options may
                // have changed; reloading the refs is cheap.
                this.dirty = true;
                if !Settings::get(cx).board.pull_requests {
                    this.prs = PrStatus::Idle;
                }
                cx.notify();
            }),
        ];
        let timer = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                let ok = this.update(cx, |this, cx| {
                    let in_use = this
                        .rendered_at
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(120));
                    let due = match &this.prs {
                        PrStatus::Ready { at, .. } | PrStatus::Failed { at, .. } => {
                            at.elapsed() >= PR_REFRESH
                        }
                        PrStatus::Idle => true,
                        PrStatus::Loading => false,
                    };
                    if in_use && due {
                        this.load_prs(cx);
                    }
                    // Relative times on the cards.
                    if in_use {
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        });
        Self {
            model,
            focus: cx.focus_handle(),
            data: None,
            loading: false,
            dirty: true,
            error: None,
            prs: PrStatus::Idle,
            last_prs: Arc::new(Vec::new()),
            me: Me::default(),
            selected: None,
            scroll: Column::ALL.iter().map(|_| ScrollHandle::new()).collect(),
            strip_scroll: ScrollHandle::new(),
            rendered_at: None,
            was_fetching: false,
            _subs: subs,
            _timer: timer,
        }
    }

    // ---------------------------------------------------------------------
    // Data
    // ---------------------------------------------------------------------

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.dirty = false;
        let repo = self.model.read(cx).repo.clone();
        let root = self.model.read(cx).root();
        let over = crate::git_actions::multi::default_override(&root, cx);
        let first = self.data.is_none();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let base = repo
                        .default_branch(over.as_deref())
                        .map(|d| d.name)
                        .unwrap_or_else(|| "main".to_string());
                    let me = ym_git::board::user_identity(&repo);
                    repo.load_board(&base).map(|b| (b, me))
                })
                .await;
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok((data, (name, email))) => {
                        this.me.name = name;
                        this.me.email = email;
                        this.data = Some(Arc::new(data));
                        this.error = None;
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                if first {
                    this.load_prs(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn load_prs(&mut self, cx: &mut Context<Self>) {
        if matches!(self.prs, PrStatus::Loading) || !Settings::get(cx).board.pull_requests {
            return;
        }
        self.prs = PrStatus::Loading;
        let repo = self.model.read(cx).repo.clone();
        let need_login = self.me.login.is_none();
        cx.spawn(async move |this, cx| {
            let (result, login) = cx
                .background_spawn(async move {
                    let r = ym_git::github::load_pull_requests(&repo);
                    let login = if need_login && r.is_ok() {
                        ym_git::github::current_login(&repo)
                    } else {
                        None
                    };
                    (r, login)
                })
                .await;
            this.update(cx, |this, cx| {
                if login.is_some() {
                    this.me.login = login;
                }
                this.prs = match result {
                    Ok((_, prs)) => {
                        let prs = Arc::new(prs);
                        this.last_prs = prs.clone();
                        PrStatus::Ready {
                            prs,
                            at: Instant::now(),
                        }
                    }
                    Err(error) => PrStatus::Failed {
                        error,
                        at: Instant::now(),
                    },
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn prs(&self) -> Arc<Vec<PullRequest>> {
        match &self.prs {
            PrStatus::Ready { prs, .. } => prs.clone(),
            _ => self.last_prs.clone(),
        }
    }

    // ---------------------------------------------------------------------
    // Selection & navigation
    // ---------------------------------------------------------------------

    /// Card names per navigable section: the long-lived strip first, then
    /// each column.
    fn sections(layout: &Layout) -> Vec<Vec<String>> {
        let mut v = vec![
            layout
                .long_lived
                .iter()
                .map(|p| p.card.name.clone())
                .collect::<Vec<_>>(),
        ];
        v.extend(
            layout
                .columns
                .iter()
                .map(|(_, l)| l.iter().map(|p| p.card.name.clone()).collect()),
        );
        v
    }

    fn position(sections: &[Vec<String>], name: Option<&str>) -> Option<(usize, usize)> {
        let name = name?;
        sections
            .iter()
            .enumerate()
            .find_map(|(s, l)| l.iter().position(|n| n == name).map(|i| (s, i)))
    }

    /// Move the selection: `dx` across sections (columns), `dy` within one.
    /// The strip (section 0) is horizontal: there left/right move along it,
    /// down enters the first column.
    fn step(&mut self, dx: isize, dy: isize, cx: &mut Context<Self>) {
        let Some(sections) = self.with_layout(cx, Self::sections) else {
            return;
        };
        let first_card = || {
            sections
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, l)| !l.is_empty())
                .or_else(|| sections.first().filter(|l| !l.is_empty()).map(|l| (0, l)))
                .map(|(s, _)| (s, 0))
        };
        let pos = Self::position(&sections, self.selected.as_deref());
        let next = match pos {
            None => first_card(),
            Some((0, i)) => {
                if dy > 0 {
                    // Down from the strip: the first non-empty column.
                    (1..sections.len())
                        .find(|s| !sections[*s].is_empty())
                        .map(|s| (s, 0))
                } else if dx != 0 {
                    let n = sections[0].len() as isize;
                    Some((0, (i as isize + dx).clamp(0, n - 1) as usize))
                } else {
                    None
                }
            }
            Some((s, i)) => {
                if dx != 0 {
                    // Nearest non-empty column in that direction, same row if possible.
                    let mut t = s as isize + dx;
                    while t >= 1 && (t as usize) < sections.len() && sections[t as usize].is_empty()
                    {
                        t += dx;
                    }
                    (t >= 1 && (t as usize) < sections.len())
                        .then(|| (t as usize, i.min(sections[t as usize].len() - 1)))
                } else if dy < 0 && i == 0 {
                    (!sections[0].is_empty()).then_some((0, 0))
                } else {
                    let n = sections[s].len() as isize;
                    Some((s, (i as isize + dy).clamp(0, n - 1) as usize))
                }
            }
        };
        if let Some((s, i)) = next {
            self.selected = Some(sections[s][i].clone());
            if s == 0 {
                self.strip_scroll.scroll_to_item(i);
            } else if let Some(h) = self.scroll.get(s - 1) {
                h.scroll_to_item(i);
            }
            cx.notify();
        }
    }

    /// Run `f` on the current layout (filters from the settings).
    fn with_layout<R>(&self, cx: &App, f: impl FnOnce(&Layout) -> R) -> Option<R> {
        let data = self.data.clone()?;
        let prs = self.prs();
        let s = Settings::get(cx);
        let root = self.model.read(cx).root();
        let long_lived = s.pinned_branches_for(&root);
        let patterns = s.ref_patterns_for(&root);
        let mine = s.board.only_mine && self.me.is_known();
        let filters = Filters {
            long_lived: &long_lived,
            patterns: patterns.as_ref(),
            only_mine: mine.then_some(&self.me),
            show_merged: s.board.show_merged,
            stale_days: s.board.stale_days.max(1),
            now: chrono::Utc::now().timestamp(),
        };
        let layout = classify::layout(&data, &prs, &filters);
        Some(f(&layout))
    }

    fn selected_card(&self, cx: &App) -> Option<(ym_git::board::BranchCard, Option<PullRequest>)> {
        let name = self.selected.clone()?;
        let data = self.data.clone()?;
        let prs = self.prs();
        let card = data.cards.iter().find(|c| c.name == name)?.clone();
        let pr = classify::pr_for(&name, &prs).cloned();
        let _ = cx;
        Some((card, pr))
    }

    // ---------------------------------------------------------------------
    // Actions
    // ---------------------------------------------------------------------

    fn checkout(&mut self, with_submodules: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((card, _)) = self.selected_card(cx) else {
            return;
        };
        let ctx = GitCtx::new(self.model.clone(), None);
        let remote = self.data.as_ref().and_then(|d| d.remote.clone());
        let remote_full = card
            .remote
            .as_ref()
            .and(remote.as_ref())
            .map(|r| format!("{r}/{}", card.name));
        if with_submodules {
            let target = match (&card.local, &remote_full) {
                (Some(_), _) => ga::multi::CheckoutTarget::Local(card.name.clone()),
                (None, Some(full)) => ga::multi::CheckoutTarget::Remote(full.clone()),
                (None, None) => return,
            };
            ga::multi::checkout_direct(&ctx, target, false, window, cx);
            return;
        }
        let mut actions = Vec::new();
        if card.local.is_some() {
            if !card.is_head {
                actions.push(ym_git::GitAction::CheckoutBranch {
                    name: card.name.clone(),
                });
            }
            // Bring the local copy up to date when that is a fast-forward.
            let sync = card.sync.unwrap_or_default();
            if let Some(r) = &remote
                && card.remote.is_some()
                && sync.behind > 0
                && sync.ahead == 0
            {
                actions.push(ym_git::GitAction::Pull {
                    remote: r.clone(),
                    branch: card.name.clone(),
                    no_fast_forward: false,
                    squash: false,
                });
            }
        } else if let Some(full) = remote_full {
            actions.push(ym_git::GitAction::CheckoutRemoteBranch {
                remote_branch: full,
                local: card.name.clone(),
            });
        }
        if actions.is_empty() {
            window.push_notification(
                gpui_kit::component::notification::Notification::info(format!(
                    "{} is checked out and up to date",
                    card.name
                )),
                cx,
            );
            return;
        }
        ga::run(&ctx, actions, After::Nothing, window, cx);
    }

    /// The long-lived branch `name` is promoted into: the pinned branch
    /// before it in the pinned order, among those this repository has
    /// (`dev` → `staging` → `nightly` → `master` → `main` by default).
    fn promotion_target(&self, name: &str, cx: &App) -> Option<String> {
        let data = self.data.as_ref()?;
        let root = self.model.read(cx).root();
        let existing: Vec<String> = Settings::get(cx)
            .pinned_branches_for(&root)
            .into_iter()
            .filter(|p| data.cards.iter().any(|c| c.name == *p))
            .collect();
        let i = existing.iter().position(|p| p == name)?;
        i.checked_sub(1).map(|j| existing[j].clone())
    }

    fn merge_into(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((card, _)) = self.selected_card(cx) else {
            return;
        };
        let Some(target) = self.promotion_target(&card.name, cx) else {
            return;
        };
        let Some(data) = self.data.clone() else {
            return;
        };
        let Some(dst) = data.cards.iter().find(|c| c.name == target) else {
            return;
        };
        let remote = data.remote.clone().unwrap_or_else(|| "origin".into());
        let source_ref = if card.remote.is_some() {
            format!("{remote}/{}", card.name)
        } else {
            card.name.clone()
        };
        let head = data
            .cards
            .iter()
            .find(|c| c.is_head)
            .map(|c| c.name.clone());
        let t = ga::multi::PromoteTarget {
            source: card.name.clone(),
            source_ref,
            target: target.clone(),
            target_has_local: dst.local.is_some(),
            target_has_remote: dst.remote.is_some(),
            remote,
            head,
            source_unpushed: if card.remote.is_some() {
                card.sync.map_or(0, |s| s.ahead)
            } else {
                0
            },
        };
        let ctx = GitCtx::new(self.model.clone(), None);
        ga::multi::promote_dialog(&ctx, t, window, cx);
    }

    /// Delete dialog for the selected branch (local / remote / submodules).
    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((card, pr)) = self.selected_card(cx) else {
            return;
        };
        let Some(data) = self.data.clone() else {
            return;
        };
        let root = self.model.read(cx).root();
        if card.name == data.base
            || Settings::get(cx)
                .pinned_branches_for(&root)
                .contains(&card.name)
        {
            return; // never offer to delete the base or a pinned branch
        }
        let merged =
            card.ahead == Some(0) || pr.is_some_and(|p| p.state == ym_git::github::PrState::Merged);
        let target = ga::multi::DeleteTarget {
            name: card.name.clone(),
            has_local: card.local.is_some(),
            has_remote: card.remote.is_some(),
            is_head: card.is_head,
            ahead: card.ahead,
            base: data.base.clone(),
            merged,
            remote: data.remote.clone().unwrap_or_else(|| "origin".into()),
        };
        let ctx = GitCtx::new(self.model.clone(), None);
        ga::multi::delete_branch_dialog(&ctx, target, window, cx);
    }

    fn open_pr(&mut self, cx: &mut Context<Self>) {
        if let Some((_, Some(pr))) = self.selected_card(cx)
            && !pr.url.is_empty()
        {
            cx.open_url(&pr.url);
        }
    }

    fn show_in_graph(&mut self, cx: &mut Context<Self>) {
        let Some((card, _)) = self.selected_card(cx) else {
            return;
        };
        let name = if card.local.is_some() {
            card.name.clone()
        } else {
            match self.data.as_ref().and_then(|d| d.remote.clone()) {
                Some(r) => format!("{r}/{}", card.name),
                None => card.name.clone(),
            }
        };
        cx.emit(BoardEvent::ShowInGraph(name));
    }

    fn select(&mut self, name: &str, cx: &mut Context<Self>) {
        self.selected = Some(name.to_string());
        cx.notify();
    }
}

impl Focusable for BoardView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rendered_at = Some(Instant::now());
        if self.dirty && !self.loading {
            self.load(cx);
        }
        let t = cx.theme().clone();
        let s = Settings::get(cx).clone();
        let stale_days = s.board.stale_days.max(1);

        let body: AnyElement = match (&self.data, &self.error) {
            (None, Some(err)) => div()
                .p_6()
                .text_color(t.danger)
                .child(format!("Could not load the branches: {err}"))
                .into_any_element(),
            (None, None) => div()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .size_full()
                .text_color(t.muted_foreground)
                .child(spinner())
                .child("Loading branches…")
                .into_any_element(),
            (Some(data), _) => {
                let data = data.clone();
                let prs = self.prs();
                let root = self.model.read(cx).root();
                let long_lived = s.pinned_branches_for(&root);
                let patterns = s.ref_patterns_for(&root);
                let mine = s.board.only_mine && self.me.is_known();
                let filters = Filters {
                    long_lived: &long_lived,
                    patterns: patterns.as_ref(),
                    only_mine: mine.then_some(&self.me),
                    show_merged: s.board.show_merged,
                    stale_days,
                    now: chrono::Utc::now().timestamp(),
                };
                let layout = classify::layout(&data, &prs, &filters);
                // Keep a selection that still exists; else the HEAD card.
                let names = Self::sections(&layout);
                if Self::position(&names, self.selected.as_deref()).is_none() {
                    self.selected = data
                        .cards
                        .iter()
                        .find(|c| c.is_head)
                        .map(|c| c.name.clone())
                        .filter(|n| Self::position(&names, Some(n)).is_some())
                        .or_else(|| names.iter().skip(1).flatten().next().cloned());
                }
                self.render_board(&data, &layout, filters.now, stale_days, window, cx)
                    .into_any_element()
            }
        };

        div()
            .id("board")
            .key_context("BoardView")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(t.background)
            .on_action(cx.listener(|this, _: &BoardUp, _, cx| this.step(0, -1, cx)))
            .on_action(cx.listener(|this, _: &BoardDown, _, cx| this.step(0, 1, cx)))
            .on_action(cx.listener(|this, _: &BoardLeft, _, cx| this.step(-1, 0, cx)))
            .on_action(cx.listener(|this, _: &BoardRight, _, cx| this.step(1, 0, cx)))
            .on_action(cx.listener(|this, _: &BoardCheckout, w, cx| this.checkout(false, w, cx)))
            .on_action(cx.listener(|this, _: &BoardCheckoutWithSubmodules, w, cx| {
                this.checkout(true, w, cx)
            }))
            .on_action(cx.listener(|this, _: &BoardOpenPullRequest, _, cx| this.open_pr(cx)))
            .on_action(cx.listener(|this, _: &BoardShowInGraph, _, cx| this.show_in_graph(cx)))
            .on_action(cx.listener(|this, _: &BoardDeleteBranch, w, cx| this.delete(w, cx)))
            .on_action(cx.listener(|this, _: &BoardMergeInto, w, cx| this.merge_into(w, cx)))
            .on_action(cx.listener(|_, _: &BoardToggleMine, _, cx| {
                Settings::update(cx, |s| s.board.only_mine = !s.board.only_mine)
            }))
            .on_action(cx.listener(|this, _: &BoardRefreshPullRequests, _, cx| this.load_prs(cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| {
                    this.focus.focus(w, cx);
                }),
            )
            .child(body)
    }
}

impl BoardView {
    fn render_board(
        &mut self,
        data: &BoardData,
        layout: &Layout,
        now: i64,
        stale_days: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = cx.theme().clone();
        let base_label = data.base_ref.clone().unwrap_or_else(|| data.base.clone());
        let header = self.render_header(data, layout, &base_label, cx);
        let sel = self.selected.clone();
        let focused = self.focus.contains_focused(window, cx);

        let strip = div()
            .id("board-strip")
            .flex()
            .gap_2()
            .px_4()
            .py_2()
            .overflow_x_scroll()
            .track_scroll(&self.strip_scroll)
            .border_b_1()
            .border_color(t.border)
            .children(layout.long_lived.iter().map(|p| {
                let name = p.card.name.clone();
                let selected = sel.as_deref() == Some(&name);
                card::long_lived(p, data, now, selected, focused, cx)
                    .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                        this.select(&name, cx);
                        if e.click_count() >= 2 {
                            this.checkout(false, w, cx);
                        }
                    }))
                    .when(selected, |d| d.child(self.render_actions(p, cx)))
            }));

        let columns = div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            .px_4()
            .py_3()
            .children(layout.columns.iter().enumerate().map(|(ci, (col, list))| {
                let scroll = self.scroll[ci.min(self.scroll.len() - 1)].clone();
                let hint = col.hint(&data.base, stale_days);
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(220.))
                    .min_h_0()
                    .rounded(t.radius_lg)
                    .bg(t.muted.opacity(0.35))
                    .border_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .id(SharedString::from(format!("col-head-{ci}")))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .child(card::column_dot(*col, cx))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(col.title()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .px_1p5()
                                    .rounded_full()
                                    .bg(t.muted)
                                    .text_color(t.muted_foreground)
                                    .child(list.len().to_string()),
                            )
                            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("col-{ci}")))
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .gap_2()
                            .px_2()
                            .pb_2()
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .when(list.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py_4()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .child("No branches"),
                                )
                            })
                            .children(list.iter().map(|p| {
                                let name = p.card.name.clone();
                                let selected = sel.as_deref() == Some(&name);
                                card::branch(p, data, now, stale_days, selected, focused, cx)
                                    .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                                        this.select(&name, cx);
                                        if e.click_count() >= 2 {
                                            this.checkout(false, w, cx);
                                        }
                                    }))
                                    .when(selected, |d| d.child(self.render_actions(p, cx)))
                            })),
                    )
            }));

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .child(header)
            .child(strip)
            .child(columns)
    }

    fn render_header(
        &self,
        data: &BoardData,
        layout: &Layout,
        base_label: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = cx.theme().clone();
        let s = Settings::get(cx);
        let only_mine = s.board.only_mine;
        let total: usize = layout.columns.iter().map(|(_, l)| l.len()).sum();
        let mine_tip = keymap::with_shortcut("Only branches by you", &BoardToggleMine, cx);
        let pr_tip = keymap::with_shortcut("Reload pull requests", &BoardRefreshPullRequests, cx);
        let pr_status: AnyElement = if !s.board.pull_requests {
            div()
                .text_xs()
                .text_color(t.muted_foreground)
                .child("Pull requests off")
                .into_any_element()
        } else {
            match &self.prs {
                PrStatus::Loading => div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(spinner())
                    .child("Loading pull requests…")
                    .into_any_element(),
                PrStatus::Ready { prs, at } => {
                    let open = prs
                        .iter()
                        .filter(|p| {
                            matches!(
                                p.state,
                                ym_git::github::PrState::Open | ym_git::github::PrState::Draft
                            )
                        })
                        .count();
                    div()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child(format!(
                            "{open} open pull request{} · updated {}",
                            if open == 1 { "" } else { "s" },
                            crate::workspace::util::time_ago(*at)
                        ))
                        .into_any_element()
                }
                PrStatus::Failed { error, .. } => {
                    let hint = match error {
                        PrError::GhMissing => {
                            "Install the GitHub CLI and run `gh auth login` to see pull requests"
                                .to_string()
                        }
                        PrError::NotGithub => "No GitHub remote: no pull requests".to_string(),
                        PrError::Failed(m) => format!("Pull requests unavailable: {m}"),
                    };
                    div()
                        .text_xs()
                        .text_color(if matches!(error, PrError::NotGithub) {
                            t.muted_foreground
                        } else {
                            t.warning
                        })
                        .max_w(px(460.))
                        .truncate()
                        .child(hint)
                        .into_any_element()
                }
                PrStatus::Idle => div().into_any_element(),
            }
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_sm()
                    .child(div().text_color(t.muted_foreground).child("Compared with"))
                    .child(
                        div()
                            .font_family(t.mono_font_family.clone())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(base_label.to_string()),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(format!(
                        "{total} branch{}{}",
                        if total == 1 { "" } else { "es" },
                        if layout.hidden > 0 {
                            format!(" · {} hidden by filters", layout.hidden)
                        } else {
                            String::new()
                        }
                    )),
            )
            .when(self.loading, |d| d.child(spinner()))
            .child(div().flex_1())
            .child(pr_status)
            .when(s.board.pull_requests, |d| {
                d.child(
                    Button::new("board-reload-prs")
                        .ghost()
                        .xsmall()
                        .icon(icon(Lucide::GitPullRequest))
                        .tooltip(pr_tip)
                        .on_click(cx.listener(|this, _, _, cx| this.load_prs(cx))),
                )
            })
            .child(
                Button::new("board-mine")
                    .xsmall()
                    .icon(icon(Lucide::User))
                    .label("Mine")
                    .map(|b| if only_mine { b.primary() } else { b.outline() })
                    .disabled(!self.me.is_known() && !only_mine)
                    .tooltip(mine_tip)
                    .on_click(|_, _, cx| {
                        Settings::update(cx, |s| s.board.only_mine = !s.board.only_mine)
                    }),
            )
            .when(data.base_ref.is_none(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(t.warning)
                        .child(format!("Base branch {} not found", data.base)),
                )
            })
    }

    /// Buttons under the selected card.
    fn render_actions(&self, p: &Placed, cx: &mut Context<Self>) -> Div {
        let has_pr = p.pr.is_some_and(|pr| !pr.url.is_empty());
        let is_base = self.data.as_ref().is_some_and(|d| d.base == p.card.name);
        let in_strip = is_base
            || Settings::get(cx)
                .pinned_branches_for(&self.model.read(cx).root())
                .contains(&p.card.name);
        let promote = in_strip
            .then(|| self.promotion_target(&p.card.name, cx))
            .flatten();
        // Checked out: the button fast-forwards it when that is possible.
        let sync = p.card.sync.unwrap_or_default();
        let can_pull = p.card.remote.is_some() && sync.behind > 0 && sync.ahead == 0;
        let (checkout_label, enabled) = match (p.card.is_head, can_pull) {
            (false, _) => ("Check out", true),
            (true, true) => ("Pull", true),
            (true, false) if sync.ahead > 0 && sync.behind > 0 => ("Diverged", false),
            (true, false) => ("Up to date", false),
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .pt_1()
            // Nothing to do on the checked-out, in-sync branch: no button.
            .when(enabled, |d| {
                d.child(
                    Button::new("card-checkout")
                        .xsmall()
                        .primary()
                        .label(checkout_label)
                        .tooltip(keymap::with_shortcut(
                            "Check out (fast-forwards the local copy when behind)",
                            &BoardCheckout,
                            cx,
                        ))
                        .on_click(cx.listener(|this, _, w, cx| this.checkout(false, w, cx))),
                )
            })
            .when(!enabled && checkout_label == "Diverged", |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child("Diverged from the remote"),
                )
            })
            .when(has_pr, |d| {
                d.child(
                    Button::new("card-pr")
                        .xsmall()
                        .outline()
                        .icon(icon(Lucide::ExternalLink))
                        .tooltip(keymap::with_shortcut(
                            "Open the pull request",
                            &BoardOpenPullRequest,
                            cx,
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.open_pr(cx))),
                )
            })
            .when_some(promote, |d, target| {
                d.child(
                    Button::new("card-merge-into")
                        .xsmall()
                        .outline()
                        .icon(icon(Lucide::GitMerge))
                        .label(format!("Merge into {target}"))
                        .tooltip(keymap::with_shortcut(
                            "Merge into the next branch of the pinned order (check out, update, merge, push)…",
                            &BoardMergeInto,
                            cx,
                        ))
                        .on_click(cx.listener(|this, _, w, cx| this.merge_into(w, cx))),
                )
            })
            // Long-lived branches (top row) are not offered for deletion.
            .when(!in_strip, |d| {
                d.child(
                    Button::new("card-delete")
                        .xsmall()
                        .ghost()
                        .icon(icon(Lucide::Trash))
                        .tooltip(keymap::with_shortcut(
                            "Delete the branch (local, remote, submodules)…",
                            &BoardDeleteBranch,
                            cx,
                        ))
                        .on_click(cx.listener(|this, _, w, cx| this.delete(w, cx))),
                )
            })
            .child(
                Button::new("card-graph")
                    .xsmall()
                    .ghost()
                    .icon(icon(Lucide::GitGraph))
                    .tooltip(keymap::with_shortcut(
                        "Show in the graph",
                        &BoardShowInGraph,
                        cx,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.show_in_graph(cx))),
            )
    }
}
