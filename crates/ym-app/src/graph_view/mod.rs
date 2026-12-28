//! Commit table + graph (owned by the graph view work stream).
//!
//! * [`rows`]    — snapshot → display rows + graph layout (background).
//! * [`painter`] — graph painting for the visible rows.
//! * [`table`]   — header, rows, footer and loading/empty/error states.
//! * [`refs`]    — ref pills and glyphs.
//! * [`find`]    — find bar matching.
//! * [`context_menu`] — right-click menu extension point.
//! * [`pins`]    — pinned branch lane lists (per-repo dialog, pin / unpin).
//!
//! Keyboard: default bindings live in `settings::keymap` (context
//! `GraphView && !Input`, so typing in the find bar never triggers them).
//! Focus lives on the commit table (`GraphTable`, nested in `GraphView`).
//! Arrows/j/k move, PageUp/Down, Home/End, Cmd/Ctrl+Down = first parent,
//! Cmd/Ctrl+Up = child on the same lane, Enter = details, Esc = close find /
//! details, Alt+Up/Down = previous/next file, Cmd/Ctrl+click = compare.

pub mod context_menu;
pub mod find;
pub mod format;
pub mod painter;
pub mod pins;
pub mod refs;
pub mod rows;
mod table;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::*;
use ym_core::{DiffTarget, RepoSnapshot};

use crate::actions::*;
use crate::details::{DetailsEvent, DetailsPanel, DetailsRequest};
use crate::git_actions::{self as ga, After, GitCtx, RepoInfo};
use crate::repo_model::{LoadState, RepoEvent, RepoModel};
use crate::settings::Settings;
use context_menu::ContextTarget;
use find::Matcher;
use rows::{BuildOptions, GraphModel, RefBadge, RowKey, RowKind};

#[derive(Clone, Debug, PartialEq)]
pub enum GraphViewEvent {
    /// User asked to open a submodule (absolute path) as its own repo.
    OpenRepository(std::path::PathBuf),
}

pub(crate) struct FindState {
    pub input: Entity<InputState>,
    pub matcher: Option<Matcher>,
    pub matches: Vec<usize>,
    /// Index into `matches`.
    pub current: Option<usize>,
    pub error: Option<String>,
    _sub: Subscription,
}

/// Column widths (px); graph `None` = automatic.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Columns {
    pub graph: Option<f32>,
    pub date: f32,
    pub author: f32,
    pub commit: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColumnId {
    Graph,
    Date,
    Author,
    Commit,
}

pub struct GraphView {
    pub model: Entity<RepoModel>,
    pub(crate) focus: FocusHandle,
    pub(crate) graph: Option<Arc<GraphModel>>,
    pub(crate) muted: Arc<Vec<bool>>,
    /// The snapshot `graph` was built from.
    built_from: Option<Arc<RepoSnapshot>>,
    /// The pinned branch names `graph` was built with.
    built_opts: Option<BuildOptions>,
    pub(crate) building: bool,
    build_task: Option<Task<()>>,
    pub(crate) selected: Option<usize>,
    selected_key: Option<RowKey>,
    pub(crate) compare: Option<usize>,
    compare_key: Option<RowKey>,
    pub(crate) hovered: Option<usize>,
    pub(crate) scroll: UniformListScrollHandle,
    pub(crate) find: Option<FindState>,
    pub(crate) details: Entity<DetailsPanel>,
    pub(crate) details_open: bool,
    pub(crate) columns: Columns,
    /// Width of the table, measured during paint (for the auto graph width).
    pub(crate) table_width: Rc<Cell<Pixels>>,
    /// Graph column width used in the last render (px).
    pub(crate) last_graph_width: Cell<f32>,
    pub(crate) load_more_requested: bool,
    /// Select this once a refresh shows it (after a git action), with the
    /// number of rebuilds left to wait for it.
    pending_select: Option<(After, u8, std::time::Instant)>,
    /// Context menu opened from the keyboard, at this window position.
    pub(crate) keyboard_menu: Option<(Entity<PopupMenu>, Point<Pixels>, Subscription)>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<GraphViewEvent> for GraphView {}

impl GraphView {
    pub fn new(model: Entity<RepoModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let details = cx.new(|cx| DetailsPanel::new(model.clone(), window, cx));
        let subs = vec![
            cx.subscribe(&model, |this, _, event: &RepoEvent, cx| match event {
                RepoEvent::SnapshotChanged => this.rebuild(cx),
                RepoEvent::LoadStateChanged => {
                    if this.model.read(cx).load != LoadState::Loading {
                        this.load_more_requested = false;
                    }
                    cx.notify()
                }
                _ => {}
            }),
            cx.subscribe(&details, |this, _, event: &DetailsEvent, cx| match event {
                DetailsEvent::Close => this.close_details(cx),
                DetailsEvent::SelectCommit(id) => {
                    if let Some(row) = this.graph.as_ref().and_then(|g| g.row_by_prefix(id)) {
                        this.compare = None;
                        this.compare_key = None;
                        this.select(row, ScrollStrategy::Center, cx);
                    }
                }
                DetailsEvent::OpenRepository(path) => {
                    cx.emit(GraphViewEvent::OpenRepository(path.clone()))
                }
            }),
            cx.observe_global::<Settings>(|this, cx| {
                let g = &Settings::get(cx).graph;
                this.columns.date = g.date_column_width;
                this.columns.author = g.author_column_width;
                this.columns.commit = g.commit_column_width;
                this.columns.graph = g.graph_column_width;
                // Ref combining / date source / mute flags affect rows.
                this.rebuild(cx);
            }),
        ];
        let g = &Settings::get(cx).graph;
        let columns = Columns {
            graph: g.graph_column_width,
            date: g.date_column_width,
            author: g.author_column_width,
            commit: g.commit_column_width,
        };
        let mut this = Self {
            model,
            focus: cx.focus_handle(),
            graph: None,
            muted: Arc::default(),
            built_from: None,
            built_opts: None,
            building: false,
            build_task: None,
            selected: None,
            selected_key: None,
            compare: None,
            compare_key: None,
            hovered: None,
            scroll: UniformListScrollHandle::new(),
            find: None,
            details,
            details_open: false,
            columns,
            table_width: Rc::new(Cell::new(px(1200.))),
            last_graph_width: Cell::new(120.),
            load_more_requested: false,
            pending_select: None,
            keyboard_menu: None,
            _subs: subs,
        };
        this.rebuild(cx);
        this
    }

    // ---------------------------------------------------------------------
    // Data
    // ---------------------------------------------------------------------

    /// Rebuild rows + layout in the background from the model's snapshot.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let Some(snapshot) = self.model.read(cx).snapshot.clone() else {
            return;
        };
        let settings = Settings::get(cx);
        let pinned_branches = settings.pinned_branches_for(&snapshot.root);
        let branch_patterns = settings.ref_patterns_for(&snapshot.root);
        let g = &settings.graph;
        let opts = BuildOptions {
            use_author_date: g.use_author_date,
            show_submodule_updates: g.show_submodule_updates,
            combine_refs: g.combine_local_and_remote_refs,
            first_parent_only: g.first_parent_only,
            pinned_branches,
            branch_patterns,
        };
        let (mute_merges, mute_non_head) = (g.mute_merge_commits, g.mute_non_head_ancestors);
        if self
            .built_from
            .as_ref()
            .is_some_and(|b| Arc::ptr_eq(b, &snapshot))
            && self.built_opts.as_ref() == Some(&opts)
            && self.graph.is_some()
            && !self.building
        {
            // Same snapshot: only cheap derived state can have changed.
            if let Some(graph) = self.graph.clone() {
                self.muted = Arc::new(compute_muted(&graph, mute_merges, mute_non_head));
            }
            cx.notify();
            return;
        }
        self.building = true;
        cx.notify();
        let snap = snapshot.clone();
        let built_opts = opts.clone();
        self.build_task = Some(cx.spawn(async move |this, cx| {
            let (graph, muted) = cx
                .background_spawn(async move {
                    let start = std::time::Instant::now();
                    let graph = rows::build(&snap, &opts);
                    log::info!(
                        "graph rows + layout: {} rows in {:?}",
                        graph.rows.len(),
                        start.elapsed()
                    );
                    let muted = compute_muted(&graph, mute_merges, mute_non_head);
                    (graph, muted)
                })
                .await;
            this.update(cx, |this, cx| {
                this.building = false;
                this.built_from = Some(snapshot);
                this.built_opts = Some(built_opts);
                this.apply_graph(graph, Arc::new(muted), cx);
            })
            .ok();
        }));
    }

    fn apply_graph(
        &mut self,
        graph: Arc<GraphModel>,
        muted: Arc<Vec<bool>>,
        cx: &mut Context<Self>,
    ) {
        let first_load = self.graph.is_none();
        self.selected = self.selected_key.as_ref().and_then(|k| graph.row_by_key(k));
        self.compare = self.compare_key.as_ref().and_then(|k| graph.row_by_key(k));
        if self.compare.is_none() {
            self.compare_key = None;
        }
        if self.selected.is_none() {
            self.selected_key = None;
        }
        self.graph = Some(graph.clone());
        self.muted = muted;
        if let Some(find) = &mut self.find
            && let Some(m) = &find.matcher
        {
            let cur_row = find.current.and_then(|c| find.matches.get(c).copied());
            find.matches = find::find_rows(&graph, m);
            find.current = cur_row
                .and_then(|r| find.matches.iter().position(|&x| x == r))
                .or(if find.matches.is_empty() {
                    None
                } else {
                    Some(0)
                });
        }
        if first_load {
            // Start at the top with HEAD (or the uncommitted row) selected.
            let initial = graph
                .rows
                .first()
                .filter(|r| r.kind == RowKind::Uncommitted)
                .map(|_| 0)
                .or(graph.head_row);
            if let Some(r) = initial {
                self.selected = Some(r);
                self.selected_key = Some(graph.rows[r].key());
            }
        }
        self.apply_pending_select(cx);
        if self.details_open {
            if self.selected.is_none() {
                self.close_details(cx);
            } else {
                // Uncommitted changes may have changed: re-request (cheap when unchanged).
                self.sync_details(true, cx);
            }
        }
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Selection
    // ---------------------------------------------------------------------

    pub(crate) fn row_count(&self) -> usize {
        self.graph.as_ref().map_or(0, |g| g.rows.len())
    }

    pub(crate) fn select(&mut self, row: usize, strategy: ScrollStrategy, cx: &mut Context<Self>) {
        let Some(graph) = self.graph.clone() else {
            return;
        };
        if row >= graph.rows.len() {
            return;
        }
        self.selected = Some(row);
        self.selected_key = Some(graph.rows[row].key());
        self.scroll.scroll_to_item(row, strategy);
        if self.details_open {
            self.sync_details(false, cx);
        }
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.row_count();
        if n == 0 {
            return;
        }
        let row = match self.selected {
            Some(s) => (s as isize + delta).clamp(0, n as isize - 1) as usize,
            None => 0,
        };
        self.select(row, ScrollStrategy::Nearest, cx);
    }

    fn page_rows(&self) -> isize {
        let h = self.scroll.0.borrow().base_handle.bounds().size.height;
        let row_h = ROW_HEIGHT.with(|h| h.get());
        ((h / px(row_h)).floor() as isize - 1).max(1)
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(1, cx);
    }
    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(-1, cx);
    }
    fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        let p = self.page_rows();
        self.move_selection(p, cx);
    }
    fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        let p = self.page_rows();
        self.move_selection(-p, cx);
    }
    fn select_first(&mut self, _: &SelectFirst, _: &mut Window, cx: &mut Context<Self>) {
        self.select(0, ScrollStrategy::Top, cx);
    }
    fn select_last(&mut self, _: &SelectLast, _: &mut Window, cx: &mut Context<Self>) {
        let n = self.row_count();
        if n > 0 {
            self.select(n - 1, ScrollStrategy::Bottom, cx);
        }
    }
    fn select_parent(&mut self, _: &SelectParent, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(graph), Some(sel)) = (self.graph.clone(), self.selected) else {
            return;
        };
        if let Some(p) = graph.layout.first_parent_row(sel) {
            self.select(p, ScrollStrategy::Nearest, cx);
        }
    }
    fn select_child(&mut self, _: &SelectChild, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(graph), Some(sel)) = (self.graph.clone(), self.selected) else {
            return;
        };
        // Prefer the child that continues the same lane (first-parent child).
        let children = graph.layout.children(sel);
        let lane = graph.layout.rows.get(sel).map(|r| r.lane);
        let pick = children
            .iter()
            .rev()
            .copied()
            .find(|&c| graph.layout.rows.get(c as usize).map(|r| r.lane) == lane)
            .or(children.last().copied());
        if let Some(c) = pick {
            self.select(c as usize, ScrollStrategy::Nearest, cx);
        }
    }
    fn scroll_to_head(&mut self, _: &ScrollToHead, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.graph.as_ref().and_then(|g| g.head_row) {
            self.select(h, ScrollStrategy::Center, cx);
        }
    }

    pub(crate) fn click_row(
        &mut self,
        row: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        if event.modifiers().secondary(cx) {
            self.toggle_compare(row, cx);
            return;
        }
        if self.compare.is_some() {
            self.compare = None;
            self.compare_key = None;
        }
        self.select(row, ScrollStrategy::Nearest, cx);
        if event.click_count() >= 2 {
            self.open_details(cx);
        }
    }

    fn toggle_compare(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(graph) = self.graph.clone() else {
            return;
        };
        if self.selected.is_none() {
            self.select(row, ScrollStrategy::Nearest, cx);
            return;
        }
        if self.compare == Some(row) || self.selected == Some(row) {
            self.compare = None;
            self.compare_key = None;
        } else {
            self.compare = Some(row);
            self.compare_key = Some(graph.rows[row].key());
        }
        self.details_open = true;
        self.sync_details(false, cx);
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Details
    // ---------------------------------------------------------------------

    fn open_details(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            return;
        }
        self.details_open = true;
        self.sync_details(false, cx);
        cx.notify();
    }

    pub(crate) fn close_details(&mut self, cx: &mut Context<Self>) {
        self.details_open = false;
        self.compare = None;
        self.compare_key = None;
        cx.notify();
    }

    /// Point the details panel at the current selection / comparison.
    fn sync_details(&mut self, force: bool, cx: &mut Context<Self>) {
        let (Some(graph), Some(sel)) = (self.graph.clone(), self.selected) else {
            return;
        };
        let row = graph.rows[sel].clone();
        let request = match self.compare.and_then(|c| graph.rows.get(c).cloned()) {
            Some(other) => {
                // Older (lower in the table) is `from`.
                let (older, newer) = if self.compare.unwrap() > sel {
                    (other, row)
                } else {
                    (row, other)
                };
                let target = match (older.kind, newer.kind) {
                    (_, RowKind::Uncommitted) => DiffTarget::CommitToWorkingTree(older.id.clone()),
                    (RowKind::Uncommitted, _) => DiffTarget::CommitToWorkingTree(newer.id.clone()),
                    _ => DiffTarget::Range {
                        from: older.id.clone(),
                        to: newer.id.clone(),
                    },
                };
                DetailsRequest {
                    target,
                    rows: vec![older, newer],
                }
            }
            None => DetailsRequest {
                target: row.diff_target(),
                rows: vec![row],
            },
        };
        self.details.update(cx, |d, cx| d.show(request, force, cx));
    }

    fn on_open_details(&mut self, _: &OpenDetails, _: &mut Window, cx: &mut Context<Self>) {
        self.open_details(cx);
    }

    fn on_close_details(&mut self, _: &CloseDetails, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_some() {
            self.close_find(window, cx);
        } else if self.details_open {
            self.close_details(cx);
            self.focus.focus(window, cx);
        } else {
            cx.propagate();
        }
    }

    // ---------------------------------------------------------------------
    // Git actions
    // ---------------------------------------------------------------------

    fn git_ctx(&self, cx: &mut Context<Self>) -> GitCtx {
        GitCtx::new(self.model.clone(), Some(cx.entity().downgrade()))
    }

    /// After a git action: select `after` once the refreshed graph shows it.
    pub fn select_after_refresh(&mut self, after: After, cx: &mut Context<Self>) {
        // Applied by the next rebuild (the current graph predates the action).
        self.pending_select = Some((after, 3, std::time::Instant::now()));
        let _ = cx;
    }

    /// Select the commit a branch / tag points at (now if the graph shows
    /// it, else after the next rebuild).
    pub fn reveal_ref(&mut self, name: &str, cx: &mut Context<Self>) {
        self.pending_select = Some((
            After::SelectRef(name.to_string()),
            3,
            std::time::Instant::now(),
        ));
        self.apply_pending_select(cx);
        cx.notify();
    }

    fn apply_pending_select(&mut self, cx: &mut Context<Self>) {
        let Some((after, tries, at)) = self.pending_select.take() else {
            return;
        };
        if at.elapsed() > std::time::Duration::from_secs(10) {
            return;
        }
        let Some(graph) = self.graph.clone() else {
            self.pending_select = Some((after, tries, at));
            return;
        };
        let row = match &after {
            After::Nothing => return,
            After::SelectHead => graph.head_row,
            After::SelectCommit(id) => graph.rows.iter().position(|r| r.id == *id),
            After::SelectRef(name) => graph.rows.iter().position(|r| {
                r.refs.iter().any(|b| match b {
                    RefBadge::Local {
                        name: n, remotes, ..
                    } => n == name || remotes.iter().any(|rm| format!("{rm}/{n}") == *name),
                    RefBadge::Remote { name: n, .. } | RefBadge::Tag { name: n, .. } => n == name,
                    RefBadge::Stash { .. } => false,
                })
            }),
        };
        match row {
            Some(r) => self.select(r, ScrollStrategy::Center, cx),
            None if tries > 1 => self.pending_select = Some((after, tries - 1, at)),
            None => {}
        }
    }

    /// Right-click on a row selects it (so shortcuts in the menu apply to it).
    pub(crate) fn select_for_menu(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.selected != Some(row) {
            self.compare = None;
            self.compare_key = None;
            self.select(row, ScrollStrategy::Nearest, cx);
        }
    }

    pub(crate) fn open_details_for(&mut self, row: usize, _: &mut Window, cx: &mut Context<Self>) {
        self.select(row, ScrollStrategy::Nearest, cx);
        self.open_details(cx);
    }

    fn selection_info(&self, cx: &App) -> Option<(rows::DisplayRow, RepoInfo, bool)> {
        let graph = self.graph.as_ref()?;
        let sel = self.selected?;
        let row = graph.rows.get(sel)?.clone();
        let info = RepoInfo::new(self.model.read(cx).snapshot.as_deref());
        Some((row, info, graph.head_row == Some(sel)))
    }

    fn checkout_selected(
        &mut self,
        _: &CheckoutSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row, info, _)) = self.selection_info(cx) else {
            return;
        };
        let ctx = self.git_ctx(cx);
        if let Some(t) = context_menu::checkout_target(&row, &info) {
            context_menu::run_checkout(&ctx, &row, t, window, cx);
        }
    }

    /// Checkout incl. submodules (and, with `everywhere`, in all
    /// repositories) of the selected row's branch, without a dialog.
    fn checkout_selected_multi(
        &mut self,
        everywhere: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row, info, _)) = self.selection_info(cx) else {
            return;
        };
        let ctx = self.git_ctx(cx);
        match context_menu::multi_checkout_target(&row, &info) {
            Some(t) => ga::multi::checkout_direct(&ctx, t, everywhere, window, cx),
            None => window.push_notification(
                gpui_kit::component::notification::Notification::warning(
                    "The selected commit has no branch to check out.",
                ),
                cx,
            ),
        }
    }

    fn create_branch_selected(
        &mut self,
        _: &CreateBranchAtSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row, _, _)) = self.selection_info(cx) else {
            return;
        };
        let ctx = self.git_ctx(cx);
        match row.kind {
            RowKind::Commit => ga::create_branch(
                &ctx,
                &row.id,
                &format!("commit {}", row.short_id),
                window,
                cx,
            ),
            RowKind::Stash => {
                if let Some(s) = &row.stash {
                    ga::stash_branch(&ctx, s.index, window, cx)
                }
            }
            RowKind::Uncommitted => {}
        }
    }

    fn create_tag_selected(
        &mut self,
        _: &CreateTagAtSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row, _, _)) = self.selection_info(cx) else {
            return;
        };
        if row.kind == RowKind::Commit {
            let ctx = self.git_ctx(cx);
            ga::create_tag(
                &ctx,
                &row.id,
                &format!("commit {}", row.short_id),
                window,
                cx,
            );
        }
    }

    fn merge_selected(
        &mut self,
        _: &MergeSelectedIntoCurrent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row, info, is_head)) = self.selection_info(cx) else {
            return;
        };
        let ctx = self.git_ctx(cx);
        if let Some(t) = context_menu::merge_target(&row, &info, is_head) {
            context_menu::run_merge(&ctx, t, window, cx);
        }
    }

    /// Open the selected row's context menu below the row (Shift+F10 / Menu).
    fn open_context_menu(
        &mut self,
        _: &OpenContextMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(graph), Some(sel)) = (self.graph.clone(), self.selected) else {
            return;
        };
        let Some(row) = graph.rows.get(sel).cloned() else {
            return;
        };
        self.scroll.scroll_to_item(sel, ScrollStrategy::Nearest);
        let target = ContextTarget {
            row_index: sel,
            row,
            badge: None,
            view: cx.entity().downgrade(),
            focus: self.focus.clone(),
            select_on_open: false,
        };
        let model = self.model.clone();
        let menu = PopupMenu::build(window, cx, move |m, window, cx| {
            context_menu::build(m, &target, &model, window, cx)
        });
        // Position: just below the row, right of the graph column.
        let (bounds, offset) = {
            let s = self.scroll.0.borrow();
            (s.base_handle.bounds(), s.base_handle.offset())
        };
        let row_h = px(ROW_HEIGHT.with(|h| h.get()));
        let y = (bounds.top() + offset.y + row_h * (sel as f32 + 1.)).clamp(
            bounds.top() + row_h,
            (bounds.bottom() - row_h).max(bounds.top() + row_h),
        );
        let x = bounds.left() + px(self.last_graph_width.get() + 32.);
        menu.focus_handle(cx).focus(window, cx);
        let sub = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.keyboard_menu = None;
            this.focus.focus(window, cx);
            cx.notify();
        });
        self.keyboard_menu = Some((menu, point(x, y), sub));
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Clipboard
    // ---------------------------------------------------------------------

    fn copy_hash(&mut self, _: &CopyCommitHash, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.selected_row()
            && row.kind != RowKind::Uncommitted
        {
            cx.write_to_clipboard(ClipboardItem::new_string(row.id.clone()));
        }
    }
    fn copy_subject(&mut self, _: &CopyCommitSubject, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.selected_row() {
            cx.write_to_clipboard(ClipboardItem::new_string(row.subject.to_string()));
        }
    }

    pub(crate) fn selected_row(&self) -> Option<&rows::DisplayRow> {
        self.graph.as_ref()?.rows.get(self.selected?)
    }

    fn load_more(&mut self, _: &LoadMoreCommits, _: &mut Window, cx: &mut Context<Self>) {
        self.request_load_more(cx);
    }

    pub(crate) fn request_load_more(&mut self, cx: &mut Context<Self>) {
        if self.load_more_requested {
            return;
        }
        if self.graph.as_ref().is_some_and(|g| g.more_available) {
            self.load_more_requested = true;
            self.model.update(cx, |m, cx| m.load_more(cx));
            cx.notify();
        }
    }

    // ---------------------------------------------------------------------
    // Find
    // ---------------------------------------------------------------------

    fn open_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find {
            let input = find.input.clone();
            input.update(cx, |i, cx| {
                i.focus(window, cx);
                i.select_all(window, cx);
            });
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Find commits, hashes, authors, refs…")
        });
        let sub =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.update_find(cx),
                    InputEvent::PressEnter { shift, .. } => {
                        this.step_find(if *shift { -1 } else { 1 }, window, cx)
                    }
                    _ => {}
                },
            );
        input.update(cx, |i, cx| i.focus(window, cx));
        self.find = Some(FindState {
            input,
            matcher: None,
            matches: Vec::new(),
            current: None,
            error: None,
            _sub: sub,
        });
        cx.notify();
    }

    pub(crate) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn update_find(&mut self, cx: &mut Context<Self>) {
        let g = &Settings::get(cx).graph;
        let (case, regex) = (g.find_case_sensitive, g.find_regex);
        let Some(find) = &mut self.find else { return };
        let query = find.input.read(cx).value().to_string();
        match Matcher::new(&query, case, regex) {
            Ok(m) => {
                find.error = None;
                find.matcher = m;
            }
            Err(e) => {
                find.error = Some(e);
                find.matcher = None;
            }
        }
        find.matches = match (&find.matcher, &self.graph) {
            (Some(m), Some(g)) => find::find_rows(g, m),
            _ => Vec::new(),
        };
        // Jump to the first match at/after the selection.
        let sel = self.selected.unwrap_or(0);
        find.current = if find.matches.is_empty() {
            None
        } else {
            Some(find.matches.iter().position(|&r| r >= sel).unwrap_or(0))
        };
        if let Some(row) = find.current.map(|c| find.matches[c]) {
            self.select(row, ScrollStrategy::Center, cx);
        }
        cx.notify();
    }

    pub(crate) fn step_find(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            // FindNext without an open bar opens it.
            self.open_find(&Find, window, cx);
            return;
        };
        if find.matches.is_empty() {
            return;
        }
        let n = find.matches.len() as isize;
        let cur = find
            .current
            .map_or(0, |c| (c as isize + delta).rem_euclid(n)) as usize;
        find.current = Some(cur);
        let row = find.matches[cur];
        self.select(row, ScrollStrategy::Center, cx);
    }

    fn find_next(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step_find(1, window, cx);
    }
    fn find_previous(&mut self, _: &FindPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step_find(-1, window, cx);
    }

    // ---------------------------------------------------------------------
    // Columns
    // ---------------------------------------------------------------------

    pub(crate) fn persist_columns(&self, cx: &mut Context<Self>) {
        let c = self.columns;
        Settings::update(cx, |s| {
            s.graph.graph_column_width = c.graph;
            s.graph.date_column_width = c.date;
            s.graph.author_column_width = c.author;
            s.graph.commit_column_width = c.commit;
        });
    }

    fn forward_to_details<A: Action + Clone>(
        &mut self,
        action: &A,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = action;
        let a: Box<dyn Action> = Box::new(action.clone());
        self.details
            .update(cx, |d, cx| d.handle_action(a.as_ref(), window, cx));
    }
}

/// Muted rows: merges and/or rows that are not HEAD ancestors.
fn compute_muted(graph: &GraphModel, merges: bool, non_head: bool) -> Vec<bool> {
    graph
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            (merges && r.is_merge)
                || (non_head
                    && graph.head_row.is_some()
                    && r.kind == RowKind::Commit
                    && !graph.head_ancestors.get(i).copied().unwrap_or(true))
        })
        .collect()
}

thread_local! {
    /// Last row height used for rendering (UI thread only).
    pub(crate) static ROW_HEIGHT: Cell<f32> = const { Cell::new(28.0) };
}

impl Focusable for GraphView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for GraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_view(window, cx)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::select_parent))
            .on_action(cx.listener(Self::select_child))
            .on_action(cx.listener(Self::scroll_to_head))
            .on_action(cx.listener(Self::on_open_details))
            .on_action(cx.listener(Self::on_close_details))
            .on_action(cx.listener(Self::copy_hash))
            .on_action(cx.listener(Self::copy_subject))
            .on_action(cx.listener(Self::load_more))
            .on_action(cx.listener(Self::open_find))
            .on_action(cx.listener(Self::find_next))
            .on_action(cx.listener(Self::find_previous))
            .on_action(cx.listener(Self::checkout_selected))
            .on_action(cx.listener(|this, _: &CheckoutWithSubmodules, w, cx| {
                this.checkout_selected_multi(false, w, cx)
            }))
            .on_action(cx.listener(|this, _: &CheckoutEverywhere, w, cx| {
                this.checkout_selected_multi(true, w, cx)
            }))
            .on_action(cx.listener(Self::create_branch_selected))
            .on_action(cx.listener(Self::create_tag_selected))
            .on_action(cx.listener(Self::merge_selected))
            .on_action(cx.listener(Self::open_context_menu))
            .on_action(cx.listener(|this, a: &NextFile, w, cx| this.forward_to_details(a, w, cx)))
            .on_action(
                cx.listener(|this, a: &PreviousFile, w, cx| this.forward_to_details(a, w, cx)),
            )
            .on_action(
                cx.listener(|this, a: &ToggleDiffLayout, w, cx| this.forward_to_details(a, w, cx)),
            )
    }
}
